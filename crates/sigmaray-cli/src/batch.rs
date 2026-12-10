//! `sigmaray batch`: run one recipe over many files. Each file replaces one recipe input and
//! names the outputs (`{name}` is the file stem), so a material recipe exports a set per texture.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::json;
use sigmaray_api::{Engine, error_json, exit_code, summarize};
use sigmaray_core::{Error, Result};
use sigmaray_graph::{InputSpec, Recipe, RunOptions};

use crate::{Global, apply_sets, event_sink, paint, print_json};

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "tga", "tif", "tiff", "exr", "bmp", "webp", "hdr"];
pub const MESH_EXTENSIONS: &[&str] = &["obj", "gltf", "glb", "fbx", "ply"];

pub fn command() -> Command {
    Command::new("batch")
        .about("Run a recipe over many files (folders and wildcards expand; {name} is each file's stem)")
        .arg(Arg::new("recipe").required(true).value_name("RECIPE"))
        .arg(Arg::new("files").required(true).num_args(1..).value_name("FILE|DIR|GLOB"))
        .arg(Arg::new("input").long("input").value_name("NAME").help("Recipe input each file replaces [default: the only input]"))
        .arg(Arg::new("output-dir").short('o').long("output-dir").value_name("DIR").help("Where outputs go [default: next to each file]"))
        .arg(Arg::new("recursive").short('r').long("recursive").action(ArgAction::SetTrue).help("Also search sub-folders"))
        .arg(Arg::new("fail-fast").long("fail-fast").action(ArgAction::SetTrue).help("Stop at the first failure"))
        .arg(Arg::new("set").long("set").value_name("NODE.PARAM=VALUE").action(ArgAction::Append).help("Override a node param"))
        .after_help("Example:\n  sigmaray batch material.sigma.toml textures/ -o out/ --overwrite --json")
}

pub fn run(engine: &Arc<Engine>, g: &Global, m: &ArgMatches) -> Result<()> {
    let recipe_path = PathBuf::from(m.get_one::<String>("recipe").unwrap());
    let mut recipe = Recipe::from_path(&recipe_path)?;
    apply_sets(engine, &mut recipe, m.get_many::<String>("set"))?;
    let input = match m.get_one::<String>("input") {
        Some(name) if recipe.inputs.contains_key(name) => name.clone(),
        Some(name) => return Err(Error::params(format!("recipe has no input '{name}'; inputs: {:?}", recipe.inputs.keys().collect::<Vec<_>>()))),
        None if recipe.inputs.len() == 1 => recipe.inputs.keys().next().unwrap().clone(),
        None => return Err(Error::params(format!("the recipe has several inputs; choose one with --input ({:?})", recipe.inputs.keys().collect::<Vec<_>>()))),
    };
    let current = recipe.inputs[&input].path().map(PathBuf::from);
    let extensions = match current.as_deref().and_then(extension) {
        Some(e) if MESH_EXTENSIONS.contains(&e.as_str()) => MESH_EXTENSIONS,
        _ => IMAGE_EXTENSIONS,
    };
    let cwd = std::env::current_dir()?;
    let files: Vec<PathBuf> = expand(m.get_many::<String>("files").unwrap().map(String::as_str), extensions, m.get_flag("recursive"))?.into_iter().map(|f| cwd.join(f)).collect();
    if files.is_empty() {
        return Err(Error::input(format!("no files with extensions {} found", extensions.join(", "))));
    }

    let base_dir = recipe_path.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let output_dir = m.get_one::<String>("output-dir").map(PathBuf::from);
    let started = Instant::now();
    let mut items = vec![];
    let mut first_error: Option<Error> = None;
    for (i, file) in files.iter().enumerate() {
        let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| format!("item{i}"));
        let mut r = recipe.clone();
        r.name = stem.clone();
        let path = file.to_string_lossy().into_owned();
        let spec = match &r.inputs[&input] {
            InputSpec::Detailed { kind, .. } => InputSpec::Detailed { path: Some(path.clone()), kind: *kind, value: None },
            InputSpec::Path(_) => InputSpec::Path(path.clone()),
        };
        r.inputs.insert(input.clone(), spec);
        if g.events {
            let _ = writeln!(std::io::stderr().lock(), "{}", json!({ "event": "batch_item", "index": i, "total": files.len(), "input": path }));
        } else if !g.json && !g.quiet {
            eprintln!("{} {}", paint(&format!("[{}/{}]", i + 1, files.len()), "36"), file.display());
        }
        let opts = RunOptions {
            base_dir: base_dir.clone(),
            output_dir: Some(output_dir.clone().unwrap_or_else(|| file.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")))),
            overwrite: g.overwrite,
            ..Default::default()
        };
        match engine.run_recipe(&r, &opts, event_sink(g), None) {
            Ok(res) => {
                if !g.json && !g.quiet {
                    for w in res.written.iter().filter(|w| !w.skipped) {
                        println!("  {} {}", paint("wrote", "32"), w.path);
                    }
                }
                items.push(json!({ "input": path, "ok": true, "outputs": summarize("cli", &res)["outputs"].clone(), "duration_ms": res.duration_ms }));
            }
            Err(e) => {
                if !g.json && !g.quiet {
                    eprintln!("  {} {e}", paint("failed:", "31"));
                }
                items.push(json!({ "input": path, "ok": false, "error": error_json(&e)["error"].clone() }));
                let stop = m.get_flag("fail-fast");
                first_error.get_or_insert(e);
                if stop {
                    break;
                }
            }
        }
    }

    let failed = items.iter().filter(|i| i["ok"] == false).count();
    let summary = json!({
        "ok": failed == 0,
        "total": files.len(),
        "succeeded": items.len() - failed,
        "failed": failed,
        "duration_ms": started.elapsed().as_millis() as u64,
        "items": items,
    });
    if g.json {
        print_json(&summary);
    } else if !g.quiet {
        eprintln!("{}", paint(&format!("{} of {} succeeded in {:.1} s", summary["succeeded"], files.len(), started.elapsed().as_secs_f32()), "2"));
    }
    if let Some(e) = first_error {
        if g.json {
            std::process::exit(exit_code(&e) as i32);
        }
        return Err(e);
    }
    Ok(())
}

fn extension(p: &Path) -> Option<String> {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase())
}

/// Files, folders (filtered by extension) and `*`/`?` wildcards in the last path component.
fn expand<'a>(args: impl Iterator<Item = &'a str>, extensions: &[&str], recursive: bool) -> Result<Vec<PathBuf>> {
    let mut out = vec![];
    let wanted = |p: &Path| extension(p).is_some_and(|e| extensions.contains(&e.as_str()));
    for arg in args {
        let p = PathBuf::from(arg);
        if p.is_file() {
            out.push(p);
        } else if p.is_dir() {
            walk(&p, recursive, &mut |f| {
                if wanted(f) {
                    out.push(f.to_path_buf());
                }
            })?;
        } else if arg.contains(['*', '?']) {
            let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
            let pattern = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            for entry in std::fs::read_dir(&dir)? {
                let f = entry?.path();
                if f.is_file() && wildcard(&pattern, &f.file_name().unwrap_or_default().to_string_lossy()) {
                    out.push(f);
                }
            }
        } else {
            return Err(Error::NotFound(format!("'{arg}' is not a file, folder or wildcard")));
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn walk(dir: &Path, recursive: bool, f: &mut dyn FnMut(&Path)) -> Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            if recursive {
                walk(&p, true, f)?;
            }
        } else {
            f(&p);
        }
    }
    Ok(())
}

/// Case-insensitive `*` and `?` matching.
fn wildcard(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.to_lowercase().chars().collect(), name.to_lowercase().chars().collect());
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::wildcard;

    #[test]
    fn wildcards_match_file_names() {
        assert!(wildcard("*.png", "Brick_01.PNG"));
        assert!(wildcard("brick_??.jpg", "brick_07.jpg"));
        assert!(!wildcard("*.png", "brick.jpg"));
        assert!(wildcard("*", "anything"));
        assert!(!wildcard("a*b", "acd"));
    }
}
