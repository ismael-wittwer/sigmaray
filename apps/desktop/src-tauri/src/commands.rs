//! Tauri commands. Each one is a thin wrapper over the engine, so the app can do nothing the CLI
//! and agent APIs cannot.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sigmaray_ai::{CloudProviders, KeyStore};
use sigmaray_api::graph::{Event, EventSink, Recipe, RunOptions};
use sigmaray_api::{error_json, value_summary};
use sigmaray_core::{Error, MapKind, Wrap, imgproc};
use sigmaray_graph::Overwrite;
use sigmaray_sdk::{CancelToken, ProviderHub, Value};
use tauri::{AppHandle, Emitter, State};

use crate::Shared;
use crate::media::Source;

/// Longest side of the copy used for live previews.
const PREVIEW_SIZE: u32 = 512;
/// Meshes above this are not sent to the viewport (they still bake).
const DISPLAY_TRIANGLES: usize = 3_000_000;

static COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_id(prefix: &str) -> String {
    format!("{prefix}{}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Errors reach the webview as `{code, message, exit_code}`, the same shape as `--json` output.
#[derive(Debug, Serialize)]
pub struct CmdError(Json);

impl From<Error> for CmdError {
    fn from(e: Error) -> Self {
        CmdError(error_json(&e)["error"].clone())
    }
}

type CmdResult<T> = Result<T, CmdError>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> sigmaray_core::Result<T> + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| CmdError::from(Error::other(e.to_string())))?.map_err(CmdError::from)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

#[tauri::command]
pub async fn info(state: State<'_, Shared>) -> CmdResult<Json> {
    let s = state.inner().clone();
    blocking(move || {
        let manifest = s.engine.manifest();
        let presets = sigmaray_api::load_export_presets();
        let packs = sigmaray_api::load_pack_profiles();
        Ok(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "gpu": s.engine.gpu_info(),
            "ops": manifest["ops"],
            "export_presets": presets.presets,
            "export_preset_errors": presets.errors.iter().map(|(file, e)| json!({ "file": file, "error": e })).collect::<Vec<_>>(),
            "export_presets_dir": sigmaray_api::user_presets_dir(),
            "pack_profiles": packs.profiles,
            "pack_profile_errors": packs.errors.iter().map(|(file, e)| json!({ "file": file, "error": e })).collect::<Vec<_>>(),
            "pack_profiles_dir": sigmaray_api::user_pack_profiles_dir(),
            "map_kinds": manifest["map_kinds"],
            "plugin_errors": s.plugin_errors.iter().map(|(id, e)| json!({ "plugin": id, "error": e })).collect::<Vec<_>>(),
            "platform": std::env::consts::OS,
            "preview_size": PREVIEW_SIZE,
            // Files passed on the command line ("Open with", file associations).
            "open": std::env::args_os().skip(1).map(PathBuf::from).filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>(),
        }))
    })
    .await
}

#[tauri::command]
pub async fn open_image(state: State<'_, Shared>, path: String, kind: Option<MapKind>) -> CmdResult<Json> {
    let s = state.inner().clone();
    blocking(move || {
        let p = PathBuf::from(&path);
        let img = sigmaray_io::load_image(&p, Some(kind.unwrap_or(MapKind::BaseColor)))?;
        let (w, h) = img.dims();
        let preview = (w.max(h) > PREVIEW_SIZE).then(|| Value::from(imgproc::fit_within(&img, PREVIEW_SIZE, Wrap::Repeat)));
        let id = next_id("s");
        let summary = json!({
            "id": id,
            "path": path,
            "name": file_name(&p),
            "width": w,
            "height": h,
            "channels": img.channels(),
            "kind": img.kind.as_str(),
            "color_space": img.color_space,
        });
        s.media.add_source(&id, Source { path: p, value: Value::from(img), preview });
        Ok(summary)
    })
    .await
}

#[tauri::command]
pub async fn open_mesh(state: State<'_, Shared>, path: String) -> CmdResult<Json> {
    let s = state.inner().clone();
    blocking(move || {
        let p = PathBuf::from(&path);
        let mesh = sigmaray_io::load_mesh(&p)?;
        let (lo, hi) = mesh.bounds();
        let id = next_id("m");
        let summary = json!({
            "id": id,
            "path": path,
            "name": file_name(&p),
            "vertices": mesh.positions.len(),
            "triangles": mesh.triangles.len(),
            "has_uvs": mesh.uvs.is_some(),
            "materials": mesh.material_names,
            "bounds": { "min": lo.to_array(), "max": hi.to_array() },
            "displayable": mesh.triangles.len() <= DISPLAY_TRIANGLES,
        });
        s.media.add_source(&id, Source { path: p, value: Value::from(mesh), preview: None });
        Ok(summary)
    })
    .await
}

/// Make a user-chosen file (e.g. an HDRI) readable through `sigmaray://localhost/file/{id}`.
#[tauri::command]
pub fn open_file(state: State<'_, Shared>, path: String) -> CmdResult<String> {
    if !Path::new(&path).is_file() {
        return Err(Error::NotFound(path).into());
    }
    let id = next_id("f");
    state.media.allow_file(&id, PathBuf::from(path));
    Ok(format!("file/{id}"))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct JobOptions {
    /// Preview at this longest side (inputs downscaled, nothing written).
    preview: Option<u32>,
    write: bool,
    output_dir: Option<String>,
    overwrite: bool,
    /// Echoed back in events so the UI can route them (e.g. "preview", "export", "bake").
    tag: String,
}

fn image_view(job: &str, key: &str, v: &Value) -> Json {
    let mut s = value_summary(v);
    if matches!(v, Value::Image(_)) {
        s["path"] = json!(format!("img/{job}/{key}"));
        s["raw"] = json!(format!("raw/{job}/{key}"));
    }
    s
}

#[tauri::command]
pub fn run_job(app: AppHandle, state: State<'_, Shared>, recipe: Json, options: JobOptions) -> CmdResult<String> {
    let recipe: Recipe = serde_json::from_value(recipe).map_err(|e| Error::input(format!("recipe: {e}")))?;
    let s = state.inner().clone();
    let job = next_id("j");
    let cancel = CancelToken::new();
    s.jobs.lock().insert(job.clone(), cancel.clone());

    let preview = options.preview;
    let mut provided = BTreeMap::new();
    let mut base_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    for (name, spec) in &recipe.inputs {
        if let Some(src) = spec.path().and_then(|p| s.media.source_by_path(Path::new(p))) {
            if let Some(dir) = src.path.parent() {
                base_dir = dir.to_path_buf();
            }
            let v = match (&src.preview, preview) {
                (Some(small), Some(_)) => small.clone(),
                _ => src.value.clone(),
            };
            provided.insert(name.clone(), v);
        }
    }
    let opts = RunOptions {
        base_dir,
        output_dir: options.output_dir.map(PathBuf::from),
        overwrite: if options.overwrite { Overwrite::Replace } else { Overwrite::Error },
        preview_size: preview,
        dry_run: false,
        write_outputs: options.write && preview.is_none(),
        provided_inputs: provided,
        job_id: job.clone(),
    };

    let tag = options.tag;
    let job_out = job.clone();
    std::thread::Builder::new()
        .name(format!("job-{job}"))
        .spawn(move || {
            let last_progress = Mutex::new(Instant::now() - Duration::from_secs(1));
            let (app2, job2, tag2) = (app.clone(), job.clone(), tag.clone());
            let sink: EventSink = Arc::new(move |ev: Event| {
                if matches!(ev, Event::NodeProgress { .. }) {
                    let mut last = last_progress.lock();
                    if last.elapsed() < Duration::from_millis(50) {
                        return;
                    }
                    *last = Instant::now();
                }
                let _ = app2.emit("job-event", json!({ "job": job2, "tag": tag2, "event": ev }));
            });
            let res = s.engine.run_recipe(&recipe, &opts, Some(sink), Some(cancel));
            s.jobs.lock().remove(&job);
            let payload = match res {
                Ok(r) => {
                    let values: serde_json::Map<String, Json> = r.values.iter().map(|(k, v)| (k.clone(), image_view(&job, k, v))).collect();
                    let out = json!({
                        "job": job, "tag": tag, "ok": true, "values": values, "written": r.written,
                        "nodes": r.nodes, "duration_ms": r.duration_ms, "preview": preview,
                    });
                    s.media.add_job(&job, r.values.into_iter().collect::<HashMap<_, _>>());
                    out
                }
                Err(e) => json!({ "job": job, "tag": tag, "ok": false, "error": error_json(&e)["error"] }),
            };
            let _ = app.emit("job-done", payload);
        })
        .map_err(|e| Error::other(e.to_string()))?;
    Ok(job_out)
}

#[tauri::command]
pub fn cancel_job(state: State<'_, Shared>, job: String) -> bool {
    match state.jobs.lock().get(&job) {
        Some(c) => {
            c.cancel();
            true
        }
        None => false,
    }
}

/// Keep a result alive for A/B comparison after newer jobs evict it.
#[tauri::command]
pub fn pin_value(state: State<'_, Shared>, job: String, key: String) -> CmdResult<Json> {
    let v = state.media.value(&job, &key).ok_or_else(|| Error::NotFound(format!("{job}/{key}")))?;
    let id = next_id("p");
    let view = image_view("pin", &id, &v);
    state.media.pin(&id, v);
    Ok(view)
}

#[tauri::command]
pub fn recipe_text(recipe: Json, format: String) -> CmdResult<String> {
    let r: Recipe = serde_json::from_value(recipe).map_err(|e| Error::input(format!("recipe: {e}")))?;
    Ok(if format == "json" { r.to_json()? } else { r.to_toml()? })
}

#[tauri::command]
pub fn parse_recipe(text: String, json: bool) -> CmdResult<Json> {
    let r = Recipe::parse(&text, json)?;
    Ok(serde_json::to_value(r).map_err(|e| Error::other(e.to_string()))?)
}

#[tauri::command]
pub fn write_text(path: String, contents: String) -> CmdResult<()> {
    std::fs::write(&path, contents).map_err(|e| Error::other(format!("{path}: {e}")))?;
    Ok(())
}

#[tauri::command]
pub fn read_text(path: String) -> CmdResult<String> {
    Ok(std::fs::read_to_string(&path).map_err(|e| Error::NotFound(format!("{path}: {e}")))?)
}

/// Files directly inside `dir` whose extension is in `extensions` (lower-case, no dot), sorted.
#[tauri::command]
pub fn list_files(dir: String, extensions: Vec<String>) -> CmdResult<Vec<String>> {
    let entries = std::fs::read_dir(&dir).map_err(|e| Error::NotFound(format!("{dir}: {e}")))?;
    let mut files: Vec<String> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| extensions.contains(&x.to_string_lossy().to_ascii_lowercase())))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    files.sort();
    Ok(files)
}

/// Save a custom export profile and return the refreshed list.
#[tauri::command]
pub fn save_export_preset(preset: sigmaray_api::ExportPreset) -> CmdResult<Vec<sigmaray_api::ExportPreset>> {
    sigmaray_api::save_user_preset(&preset)?;
    Ok(sigmaray_api::export_presets())
}

#[tauri::command]
pub fn delete_export_preset(id: String) -> CmdResult<Vec<sigmaray_api::ExportPreset>> {
    sigmaray_api::delete_user_preset(&id)?;
    Ok(sigmaray_api::export_presets())
}

/// Save a custom packing profile and return the refreshed list.
#[tauri::command]
pub fn save_pack_profile(profile: sigmaray_api::PackProfile) -> CmdResult<Vec<sigmaray_api::PackProfile>> {
    sigmaray_api::save_user_pack_profile(&profile)?;
    Ok(sigmaray_api::pack_profiles())
}

#[tauri::command]
pub fn delete_pack_profile(id: String) -> CmdResult<Vec<sigmaray_api::PackProfile>> {
    sigmaray_api::delete_user_pack_profile(&id)?;
    Ok(sigmaray_api::pack_profiles())
}

#[tauri::command]
pub fn models(state: State<'_, Shared>) -> Json {
    let m = state.ai.manager();
    let rows: Vec<Json> = m
        .entries()
        .into_iter()
        .map(|e| {
            let installed = m.installed_path(&e.id);
            let mut v = serde_json::to_value(&e).unwrap_or(Json::Null);
            v["installed"] = json!(installed.is_some());
            v["path"] = json!(installed);
            v["downloadable"] = json!(e.url.is_some());
            v
        })
        .collect();
    json!({ "dir": m.dir(), "models": rows })
}

#[tauri::command]
pub fn install_model(app: AppHandle, state: State<'_, Shared>, id: String) -> CmdResult<()> {
    let manager = state.ai.manager().clone();
    if manager.entry(&id).is_none() {
        return Err(Error::NotFound(format!("unknown model '{id}'")).into());
    }
    std::thread::spawn(move || {
        let last = Mutex::new(Instant::now() - Duration::from_secs(1));
        let progress = |done: u64, total: Option<u64>| {
            let mut l = last.lock();
            if l.elapsed() >= Duration::from_millis(100) {
                *l = Instant::now();
                let _ = app.emit("model-progress", json!({ "id": id, "done": done, "total": total }));
            }
        };
        let res = manager.install(&id, &progress, &|| false);
        let payload = match res {
            Ok(p) => json!({ "id": id, "ok": true, "path": p }),
            Err(e) => json!({ "id": id, "ok": false, "error": error_json(&e)["error"] }),
        };
        let _ = app.emit("model-done", payload);
    });
    Ok(())
}

#[tauri::command]
pub fn remove_model(state: State<'_, Shared>, id: String) -> CmdResult<()> {
    state.ai.manager().remove(&id)?;
    Ok(())
}

fn mask(key: &str) -> String {
    let k = key.trim();
    if k.len() <= 8 {
        return "*".repeat(k.len());
    }
    format!("{}...{}", &k[..4], &k[k.len() - 4..])
}

#[tauri::command]
pub fn providers() -> Json {
    let hub = CloudProviders::from_env();
    let rows: Vec<Json> = hub
        .list_providers()
        .into_iter()
        .map(|p| {
            let key = hub.keys().get(&p.id);
            json!({
                "id": p.id,
                "name": p.name,
                "default_model": p.default_model,
                "env_var": p.env_var,
                "has_key": key.is_some(),
                "source": key.as_ref().map(|(_, s)| *s),
                "key": key.as_ref().map(|(k, _)| mask(k)),
                "estimated_cost_usd": p.estimated_cost_usd,
                "homepage": p.homepage,
            })
        })
        .collect();
    json!({ "providers": rows, "errors": hub.errors })
}

#[tauri::command]
pub fn set_key(provider: String, key: String) -> CmdResult<Json> {
    let hub = CloudProviders::from_env();
    if hub.get(&provider).is_none() {
        return Err(Error::NotFound(format!("unknown provider '{provider}'")).into());
    }
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::params("the API key is empty").into());
    }
    hub.keys().set(&provider, key)?;
    Ok(json!({ "provider": provider, "key": mask(key), "shadowed_by_env": std::env::var_os(KeyStore::env_var(&provider)).is_some() }))
}

#[tauri::command]
pub fn remove_key(provider: String) -> CmdResult<bool> {
    Ok(CloudProviders::from_env().keys().remove(&provider)?)
}
