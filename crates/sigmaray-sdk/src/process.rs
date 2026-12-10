//! Subprocess plugin protocol: newline-delimited JSON-RPC 2.0 over stdio.
//!
//! Host -> plugin requests:
//! - `initialize {api_version}` -> `{api_version, generators: [{descriptor, params_schema}]}`
//! - `run {generator, inputs, params, preview, seed, work_dir}` -> `{outputs}`
//! - `shutdown` -> `{}` (the plugin then exits)
//!
//! Notifications: host -> plugin `cancel {request}`; plugin -> host `progress {request, fraction, message}`
//! and `log {level, message}`.
//!
//! Images travel as raw little-endian f32 files (interleaved channels) described by [`WireValue`],
//! meshes as OBJ files. Rust plugins call [`serve_stdio`] from `main` with their generators; any
//! other language just has to speak the same JSON.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sigmaray_core::{ColorSpace, Error, Image, MapKind, Result};

use crate::{CancelToken, Capability, Generator, GeneratorDescriptor, Ports, Registry, RunContext, Value};

/// A port value on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WireValue {
    Image { path: String, width: u32, height: u32, channels: u8, color_space: ColorSpace, kind: MapKind },
    Mesh { path: String },
    Scalar { value: f64 },
    Text { value: String },
    Json { value: Json },
}

/// Generator description returned by `initialize`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireGenerator {
    pub descriptor: GeneratorDescriptor,
    pub params_schema: Json,
}

pub fn write_f32(path: &Path, data: &[f32]) -> Result<()> {
    let mut bytes = Vec::with_capacity(data.len() * 4);
    for v in data {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, bytes).map_err(|e| io_err(path, e))
}

fn io_err(path: &Path, e: std::io::Error) -> Error {
    Error::Io(std::io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

/// Rebuild an [`Error`] from its stable code (as sent by plugins and remote hosts).
pub fn error_from_code(code: &str, message: String) -> Error {
    match code {
        "invalid_input" => Error::InvalidInput(message),
        "invalid_params" => Error::InvalidParams(message),
        "not_found" => Error::NotFound(message),
        "output_exists" => Error::OutputExists(message),
        "cancelled" => Error::Cancelled,
        "unavailable" => Error::Unavailable(message),
        "provider_error" => Error::Provider(message),
        "gpu_error" => Error::Gpu(message),
        _ => Error::Other(message),
    }
}

pub fn read_f32(path: &Path) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path).map_err(|e| io_err(path, e))?;
    if bytes.len() % 4 != 0 {
        return Err(Error::input(format!("{}: size is not a multiple of 4", path.display())));
    }
    Ok(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
}

pub fn encode_value(v: &Value, dir: &Path, stem: &str) -> Result<WireValue> {
    Ok(match v {
        Value::Image(img) => {
            let path = dir.join(format!("{stem}.f32"));
            write_f32(&path, img.data())?;
            WireValue::Image {
                path: path.to_string_lossy().into_owned(),
                width: img.width(),
                height: img.height(),
                channels: img.channels(),
                color_space: img.color_space,
                kind: img.kind,
            }
        }
        Value::Mesh(m) => {
            let path = dir.join(format!("{stem}.obj"));
            sigmaray_io::save_obj(m, &path)?;
            WireValue::Mesh { path: path.to_string_lossy().into_owned() }
        }
        Value::Scalar(s) => WireValue::Scalar { value: *s },
        Value::Text(t) => WireValue::Text { value: t.clone() },
        Value::Json(j) => WireValue::Json { value: j.clone() },
    })
}

/// Decode a wire value. File paths must lie inside `allowed_dir` when given.
pub fn decode_value(w: &WireValue, allowed_dir: Option<&Path>) -> Result<Value> {
    let check = |p: &str| -> Result<PathBuf> {
        let path = PathBuf::from(p);
        if let Some(dir) = allowed_dir {
            let canon = path.canonicalize().map_err(|e| Error::input(format!("{p}: {e}")))?;
            let root = dir.canonicalize().map_err(|e| Error::input(format!("{}: {e}", dir.display())))?;
            if !canon.starts_with(&root) {
                return Err(Error::input(format!("plugin returned a path outside its work dir: {p}")));
            }
        }
        Ok(path)
    };
    Ok(match w {
        WireValue::Image { path, width, height, channels, color_space, kind } => {
            let data = read_f32(&check(path)?)?;
            let mut img = Image::from_vec(*width, *height, *channels, data)?;
            img.color_space = *color_space;
            img.kind = *kind;
            img.into()
        }
        WireValue::Mesh { path } => sigmaray_io::load_mesh(check(path)?)?.into(),
        WireValue::Scalar { value } => Value::Scalar(*value),
        WireValue::Text { value } => Value::Text(value.clone()),
        WireValue::Json { value } => Value::Json(value.clone()),
    })
}

pub fn encode_ports(ports: &Ports, dir: &Path, prefix: &str) -> Result<BTreeMap<String, WireValue>> {
    ports.iter().map(|(k, v)| Ok((k.clone(), encode_value(v, dir, &format!("{prefix}{k}"))?))).collect()
}

pub fn decode_ports(wire: &BTreeMap<String, WireValue>, allowed_dir: Option<&Path>) -> Result<Ports> {
    wire.iter().map(|(k, v)| Ok((k.clone(), decode_value(v, allowed_dir)?))).collect::<Result<Vec<_>>>().map(Ports::from_iter)
}

#[derive(Deserialize)]
struct RunRequest {
    generator: String,
    #[serde(default)]
    inputs: BTreeMap<String, WireValue>,
    #[serde(default)]
    params: Json,
    #[serde(default)]
    preview: bool,
    #[serde(default)]
    seed: u64,
    work_dir: String,
}

type Out = Arc<Mutex<Box<dyn Write + Send>>>;

fn send(out: &Out, v: &Json) {
    let mut w = out.lock();
    let _ = writeln!(w, "{v}");
    let _ = w.flush();
}

/// Serve the given generators over stdin/stdout until `shutdown` or EOF.
pub fn serve_stdio(generators: Vec<Arc<dyn Generator>>) -> std::io::Result<()> {
    serve(generators, std::io::stdin().lock(), Box::new(std::io::stdout()))
}

/// Serve every generator registered with `#[generator]` in this binary.
pub fn serve_inventory() -> std::io::Result<()> {
    serve_stdio(Registry::from_inventory().list())
}

pub fn serve(generators: Vec<Arc<dyn Generator>>, input: impl BufRead, output: Box<dyn Write + Send>) -> std::io::Result<()> {
    let mut registry = Registry::new();
    for g in &generators {
        if let Err(e) = registry.register(g.clone()) {
            eprintln!("warning: {e}");
        }
    }
    let registry = Arc::new(registry);
    let out: Out = Arc::new(Mutex::new(output));
    let running: Arc<Mutex<HashMap<String, CancelToken>>> = Arc::default();

    std::thread::scope(|scope| {
        for line in input.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<Json>(&line) else {
                send(&out, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "parse error" } }));
                continue;
            };
            let id = msg.get("id").cloned();
            let method = msg.get("method").and_then(Json::as_str).unwrap_or("");
            let params = msg.get("params").cloned().unwrap_or(Json::Null);
            match (method, id) {
                ("cancel", None) => {
                    if let Some(t) = params.get("request").and_then(|r| running.lock().get(&r.to_string()).cloned()) {
                        t.cancel();
                    }
                }
                ("initialize", Some(id)) => {
                    let gens: Vec<WireGenerator> = registry.list().iter().map(|g| WireGenerator { descriptor: g.descriptor().clone(), params_schema: g.params_schema() }).collect();
                    send(&out, &json!({ "jsonrpc": "2.0", "id": id, "result": { "api_version": crate::API_VERSION, "generators": gens } }));
                }
                ("shutdown", Some(id)) => {
                    send(&out, &json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
                    break;
                }
                ("run", Some(id)) => {
                    let token = CancelToken::new();
                    running.lock().insert(id.to_string(), token.clone());
                    let (out, registry, running) = (out.clone(), registry.clone(), running.clone());
                    scope.spawn(move || {
                        let reply = match run_request(&registry, &out, &id, params, token) {
                            Ok(outputs) => json!({ "jsonrpc": "2.0", "id": id, "result": { "outputs": outputs } }),
                            Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": e.to_string(), "data": { "code": e.code() } } }),
                        };
                        running.lock().remove(&id.to_string());
                        send(&out, &reply);
                    });
                }
                (m, Some(id)) => send(&out, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("method not found: {m}") } })),
                _ => {}
            }
        }
        Ok(())
    })
}

fn run_request(registry: &Arc<Registry>, out: &Out, id: &Json, params: Json, token: CancelToken) -> Result<BTreeMap<String, WireValue>> {
    let req: RunRequest = serde_json::from_value(params).map_err(|e| Error::params(format!("invalid run request: {e}")))?;
    let g = registry.resolve(&req.generator)?;
    let work = PathBuf::from(&req.work_dir);
    let inputs = decode_ports(&req.inputs, None)?;
    let (out2, id2) = (out.clone(), id.clone());
    let gpu = if g.descriptor().capabilities.contains(&Capability::Gpu) { sigmaray_gpu::GpuContext::global() } else { None };
    let mut ctx = RunContext::new()
        .with_gpu(gpu)
        .with_cancel(token)
        .with_preview(req.preview)
        .with_seed(req.seed)
        .with_registry(registry.clone())
        .with_progress(Arc::new(move |f, m| send(&out2, &json!({ "jsonrpc": "2.0", "method": "progress", "params": { "request": id2, "fraction": f, "message": m } }))));
    let outputs = if req.preview { g.preview(&mut ctx, inputs, req.params)? } else { g.run(&mut ctx, inputs, req.params)? };
    encode_ports(&outputs, &work, "out_")
}
