//! `sigmaray plugin new --kind ...`: working plugin templates with tests.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sigmaray_core::{Error, Result};

pub const WIT: &str = include_str!("../wit/sigmaray-plugin.wit");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateKind {
    Wgsl,
    Onnx,
    Rust,
    Python,
    Wasm,
}

impl std::str::FromStr for TemplateKind {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s {
            "wgsl" => Ok(Self::Wgsl),
            "onnx" => Ok(Self::Onnx),
            "rust" => Ok(Self::Rust),
            "python" => Ok(Self::Python),
            "wasm" => Ok(Self::Wasm),
            _ => Err(format!("unknown template '{s}' (wgsl, onnx, rust, python, wasm)")),
        }
    }
}

impl TemplateKind {
    pub const ALL: [&'static str; 5] = ["wgsl", "onnx", "rust", "python", "wasm"];
}

/// Create a plugin from a template. `id` is the plugin id, e.g. `acme.rust_stains`.
/// `sdk_path` makes Rust templates depend on a local `sigmaray-sdk` checkout instead of crates.io.
pub fn scaffold(kind: TemplateKind, id: &str, dest: &Path, sdk_path: Option<&Path>) -> Result<Vec<PathBuf>> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')) {
        return Err(Error::params(format!("plugin id '{id}' must be lowercase letters, digits, '.', '-' or '_'")));
    }
    if dest.exists() && std::fs::read_dir(dest)?.next().is_some() {
        return Err(Error::OutputExists(dest.display().to_string()));
    }
    let short = id.rsplit('.').next().unwrap_or(id).replace('-', "_");
    let generator_id = if id.contains('.') { id.replace('-', "_") } else { format!("custom.{short}") };
    let crate_name = id.replace(['.', '_'], "-");
    let sdk_dep = match sdk_path {
        Some(p) => format!("sigmaray-sdk = {{ path = {:?} }}", dependency_path(dest, p).to_string_lossy().replace('\\', "/")),
        None => format!("sigmaray-sdk = \"{}\"", env!("CARGO_PKG_VERSION")),
    };
    let fill = |t: &str| {
        t.replace("{{sdk_dep}}", &sdk_dep)
            .replace("{{id}}", id)
            .replace("{{short}}", &short)
            .replace("{{generator}}", &generator_id)
            .replace("{{crate}}", &crate_name)
            .replace("{{crate_snake}}", &crate_name.replace('-', "_"))
            .replace("{{api}}", &sigmaray_sdk::API_VERSION.to_string())
    };
    let files: Vec<(&str, String)> = match kind {
        TemplateKind::Wgsl => {
            vec![("sigmaray-plugin.toml", fill(WGSL_PLUGIN)), ("generator.toml", fill(WGSL_GENERATOR)), ("shader.wgsl", fill(WGSL_SHADER)), ("README.md", fill(README_DECLARATIVE))]
        }
        TemplateKind::Onnx => vec![("sigmaray-plugin.toml", fill(ONNX_PLUGIN)), ("generator.toml", fill(ONNX_GENERATOR)), ("README.md", fill(README_DECLARATIVE))],
        TemplateKind::Rust => vec![
            ("sigmaray-plugin.toml", fill(RUST_PLUGIN)),
            ("Cargo.toml", fill(RUST_CARGO)),
            ("src/main.rs", fill(RUST_MAIN)),
            ("tests/conformance.rs", fill(RUST_TEST)),
            ("README.md", fill(README_RUST)),
        ],
        TemplateKind::Python => vec![("sigmaray-plugin.toml", fill(PY_PLUGIN)), ("plugin.py", fill(PY_MAIN)), ("README.md", fill(README_PY))],
        TemplateKind::Wasm => vec![
            ("sigmaray-plugin.toml", fill(WASM_PLUGIN)),
            ("Cargo.toml", fill(WASM_CARGO)),
            ("src/lib.rs", fill(WASM_LIB)),
            ("wit/sigmaray-plugin.wit", WIT.to_string()),
            ("README.md", fill(README_WASM)),
        ],
    };
    let mut written = vec![];
    for (rel, content) in files {
        let path = dest.join(rel);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(&path, content)?;
        written.push(path);
    }
    Ok(written)
}

fn absolute(p: &Path) -> PathBuf {
    let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => p,
    }
}

/// `target` relative to `from` when both share a root, so generated manifests stay portable.
fn dependency_path(from: &Path, target: &Path) -> PathBuf {
    use std::path::Component;
    let (from, target) = (absolute(from), absolute(target));
    let a: Vec<Component> = from.components().collect();
    let b: Vec<Component> = target.components().collect();
    if a.first() != b.first() {
        return target;
    }
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut rel = PathBuf::new();
    for _ in common..a.len() {
        rel.push("..");
    }
    for c in &b[common..] {
        rel.push(c);
    }
    rel
}

const WGSL_PLUGIN: &str = r#"[plugin]
id = "{{id}}"
name = "{{short}} (WGSL)"
version = "0.1.0"
description = "A WGSL compute-shader generator."
license = "MIT"
kind = "declarative"
capabilities = ["gpu"]
"#;

const WGSL_GENERATOR: &str = r#"type = "wgsl"
id = "{{generator}}"
version = 1
name = "{{short}}"
category = "utility"
description = "Adjusts contrast around mid-grey. Edit shader.wgsl to make it your own."
tiling = true
shader = "shader.wgsl"

[[inputs]]
name = "image"
description = "Any map"

[[outputs]]
name = "image"

[[params]]
name = "amount"
type = "number"
default = 1.5
min = 0.0
max = 4.0
description = "Contrast multiplier"
ui = "slider"

[[examples]]
description = "Boost contrast"
cli = "sigmaray {{generator}} in.png --amount 2 -o out/"
"#;

const WGSL_SHADER: &str = r#"// Bindings and helpers (dims, params, in_<input>, fetch_<input>(x, y), param_<name>(),
// store(x, y, v), uv(x, y), hash(p)) are generated from generator.toml and prepended.

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= dims.width || id.y >= dims.height) { return; }
    let c = fetch_image(i32(id.x), i32(id.y));
    let rgb = (c.rgb - vec3<f32>(0.5)) * param_amount() + vec3<f32>(0.5);
    store(id.x, id.y, vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), c.a));
}
"#;

const ONNX_PLUGIN: &str = r#"[plugin]
id = "{{id}}"
name = "{{short}} (ONNX)"
version = "0.1.0"
description = "A local AI model wrapped as a generator."
license = "MIT"
kind = "declarative"
capabilities = ["ai-local"]
"#;

const ONNX_GENERATOR: &str = r#"type = "onnx"
id = "{{generator}}"
version = 1
name = "{{short}} depth"
category = "ai"
description = "Relative depth with MiDaS v2.1 small (MIT). Replace the model and pipeline with your own."

[model]
id = "{{short}}-midas-small"
url = "https://github.com/isl-org/MiDaS/releases/download/v2_1/model-small.onnx"
# sha256 = "..."   # pin the file; computed on first download when omitted
license = "MIT"
commercial_use = true
size_mb = 66
task = "depth"

# How images are fed to the model (fields of sigmaray_sdk::model::ImageModelSpec).
[pipeline]
size = [256, 256]
mean = [0.485, 0.456, 0.406]
std = [0.229, 0.224, 0.225]
normalize = "percentile"

[[inputs]]
name = "image"
kind = "base_color"

[[outputs]]
name = "depth"
kind = "depth"

[[params]]
name = "invert"
type = "boolean"
default = false
description = "Invert the depth map"

[[examples]]
description = "Depth from a photo"
cli = "sigmaray {{generator}} photo.jpg -o out/"
"#;

const README_DECLARATIVE: &str = r#"# {{id}}

A declarative Sigmaray plugin. Try it without installing:

```sh
sigmaray --plugin-dir . ops describe {{generator}}
sigmaray plugin test .
```

Install it for your user:

```sh
sigmaray plugin install . --yes
sigmaray {{generator}} input.png -o out/
```
"#;

const RUST_PLUGIN: &str = r#"[plugin]
id = "{{id}}"
name = "{{short}} (Rust)"
version = "0.1.0"
description = "A Rust generator served as a subprocess plugin."
license = "MIT"
kind = "process"
capabilities = []

[process]
command = "target/release/{{crate}}"
build = "cargo build --release"
"#;

const RUST_CARGO: &str = r#"[package]
name = "{{crate}}"
version = "0.1.0"
edition = "2024"
license = "MIT"
publish = false

[dependencies]
{{sdk_dep}}
serde = { version = "1", features = ["derive"] }

[workspace]
"#;

const RUST_MAIN: &str = r#"//! A Sigmaray generator written in Rust and served over the subprocess plugin protocol.
//! The same code works as a built-in: only `main` is plugin-specific.

use sigmaray_sdk::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[schemars(crate = "sigmaray_sdk::schemars")]
#[serde(default)]
pub struct Params {
    /// Number of grey levels.
    #[schemars(range(min = 2, max = 64))]
    pub levels: u32,
}

impl Default for Params {
    fn default() -> Self {
        Self { levels: 6 }
    }
}

#[generator]
#[derive(Default)]
pub struct Terrace;

impl TypedGenerator for Terrace {
    type Params = Params;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("{{generator}}", 1, "Terrace height", Category::Height)
            .description("Quantizes a height map into terraces.")
            .input(PortSpec::image("height").kind(MapKind::Height).required())
            .output(PortSpec::image("height").kind(MapKind::Height))
            .tiling()
            .example("Six terraces", "sigmaray {{generator}} height.png --levels 6 -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Params) -> Result<Ports> {
        let h = inputs.image("height")?;
        let n = p.levels.max(2) as f32 - 1.0;
        ctx.progress(0.5, "terracing");
        let out = h.map(|v| (v * n).round() / n);
        Ok(Ports::single("height", out))
    }
}

fn main() -> std::io::Result<()> {
    sigmaray_sdk::process::serve_inventory()
}
"#;

const RUST_TEST: &str = r#"// Runs the Sigmaray conformance suite against the generator in-process.
#[path = "../src/main.rs"]
#[allow(dead_code)]
mod plugin;

#[test]
fn conformance() {
    let registry = sigmaray_sdk::Registry::from_inventory();
    for g in registry.list() {
        sigmaray_sdk::testing::assert_conformance(g.as_ref(), &Default::default());
    }
}
"#;

const README_RUST: &str = r#"# {{id}}

A Rust generator packaged as a subprocess plugin.

```sh
cargo test                       # conformance suite
cargo build --release
sigmaray plugin test .           # same suite, through the plugin protocol
sigmaray plugin install . --build --yes
sigmaray {{generator}} height.png -o out/
```
"#;

const PY_PLUGIN: &str = r#"[plugin]
id = "{{id}}"
name = "{{short}} (Python)"
version = "0.1.0"
description = "A generator written in Python (standard library only)."
license = "MIT"
kind = "process"
capabilities = []

[process]
command = "python"
args = ["plugin.py"]
"#;

const PY_MAIN: &str = r#"#!/usr/bin/env python3
"""Sigmaray subprocess plugin: newline-delimited JSON-RPC 2.0 over stdio.

Images arrive as raw little-endian float32 files (interleaved channels); see
`sigmaray_sdk::process` for the protocol.
"""
import array
import json
import os
import sys

API_VERSION = {{api}}

GENERATORS = [{
    "descriptor": {
        "id": "{{generator}}",
        "version": 1,
        "name": "Invert",
        "category": "utility",
        "description": "Inverts any map (1 - v), keeping alpha.",
        "inputs": [{"name": "image", "type": "image", "required": True}],
        "outputs": [{"name": "image", "type": "image"}],
        "preserves_tiling": True,
        "examples": [{"description": "Invert", "cli": "sigmaray {{generator}} in.png -o out/"}],
    },
    "params_schema": {
        "type": "object",
        "additionalProperties": False,
        "properties": {
            "amount": {"type": "number", "minimum": 0, "maximum": 1, "default": 1.0, "description": "Blend amount"}
        },
    },
}]


def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


def read_image(v):
    data = array.array("f")
    with open(v["path"], "rb") as f:
        data.frombytes(f.read())
    if sys.byteorder != "little":
        data.byteswap()
    return data


def write_image(v, data, path):
    if sys.byteorder != "little":
        data.byteswap()
    with open(path, "wb") as f:
        f.write(data.tobytes())
    out = dict(v)
    out["path"] = path
    return out


def run(params):
    p = params.get("params") or {}
    unknown = set(p) - {"amount"}
    if unknown:
        raise ValueError(json.dumps({"code": "invalid_params", "message": f"unknown param(s) {sorted(unknown)}"}))
    amount = float(p.get("amount", 1.0))
    src = params["inputs"]["image"]
    data = read_image(src)
    c = src["channels"]
    for i in range(len(data)):
        if c == 4 and i % 4 == 3:
            continue
        data[i] = data[i] + (1.0 - 2.0 * data[i]) * amount
    path = os.path.join(params["work_dir"], "out_image.f32")
    return {"outputs": {"image": write_image(src, data, path)}}


for line in sys.stdin:
    if not line.strip():
        continue
    msg = json.loads(line)
    mid, method = msg.get("id"), msg.get("method")
    if mid is None:
        continue  # notifications (cancel) are ignored by this simple plugin
    try:
        if method == "initialize":
            send({"jsonrpc": "2.0", "id": mid, "result": {"api_version": API_VERSION, "generators": GENERATORS}})
        elif method == "run":
            send({"jsonrpc": "2.0", "id": mid, "result": run(msg["params"])})
        elif method == "shutdown":
            send({"jsonrpc": "2.0", "id": mid, "result": {}})
            break
        else:
            send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"method not found: {method}"}})
    except Exception as e:  # report errors with a stable code
        text = str(e)
        try:
            err = json.loads(text)
        except ValueError:
            err = {"code": "error", "message": text}
        send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32000, "message": err["message"], "data": {"code": err["code"]}}})
"#;

const README_PY: &str = r#"# {{id}}

A Python subprocess plugin (standard library only).

```sh
sigmaray plugin test .
sigmaray plugin install . --yes
sigmaray {{generator}} in.png -o out/
```
"#;

const WASM_PLUGIN: &str = r#"[plugin]
id = "{{id}}"
name = "{{short}} (WASM)"
version = "0.1.0"
description = "A sandboxed WebAssembly component generator."
license = "MIT"
kind = "wasm"
capabilities = []

[wasm]
component = "target/wasm32-wasip2/release/{{crate_snake}}.wasm"
build = "cargo build --release --target wasm32-wasip2"
"#;

const WASM_CARGO: &str = r#"[package]
name = "{{crate}}"
version = "0.1.0"
edition = "2024"
license = "MIT"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
wit-bindgen = "0.64"
serde_json = "1"

[profile.release]
opt-level = "s"
lto = true

[workspace]
"#;

const WASM_LIB: &str = r#"//! A Sigmaray generator compiled to a WebAssembly component (no filesystem or network access).
wit_bindgen::generate!({ world: "generator-plugin", path: "wit" });

use sigmaray::plugin::host;
use sigmaray::plugin::types::{Image, Value};

struct Plugin;

const ID: &str = "{{generator}}";

impl Guest for Plugin {
    fn describe() -> String {
        serde_json::json!({
            "api_version": {{api}},
            "generators": [{
                "descriptor": {
                    "id": ID, "version": 1, "name": "Posterize", "category": "utility",
                    "description": "Reduces each channel to a number of levels.",
                    "inputs": [{ "name": "image", "type": "image", "required": true }],
                    "outputs": [{ "name": "image", "type": "image" }],
                    "preserves_tiling": true,
                    "examples": [{ "description": "Four levels", "cli": format!("sigmaray {ID} in.png --levels 4 -o out/") }]
                },
                "params_schema": {
                    "type": "object", "additionalProperties": false,
                    "properties": { "levels": { "type": "integer", "minimum": 2, "maximum": 64, "default": 4, "description": "Levels per channel" } }
                }
            }]
        })
        .to_string()
    }

    fn run(id: String, inputs: Vec<Port>, params: String, _options: RunOptions) -> Result<Vec<Port>, String> {
        if id.split('@').next() != Some(ID) {
            return Err(format!("unknown generator '{id}'"));
        }
        let params: serde_json::Value = serde_json::from_str(&params).map_err(|e| e.to_string())?;
        if let Some(obj) = params.as_object() {
            if let Some(k) = obj.keys().find(|k| k.as_str() != "levels") {
                return Err(serde_json::json!({ "code": "invalid_params", "message": format!("unknown param '{k}'") }).to_string());
            }
        }
        let levels = params.get("levels").and_then(|v| v.as_u64()).unwrap_or(4).clamp(2, 64) as f32 - 1.0;
        let Some(Port { value: Value::Image(img), .. }) = inputs.into_iter().find(|p| p.name == "image") else {
            return Err(serde_json::json!({ "code": "invalid_input", "message": "missing input 'image'" }).to_string());
        };
        host::progress(0.5, "posterizing");
        if host::is_cancelled() {
            return Err(serde_json::json!({ "code": "cancelled", "message": "cancelled" }).to_string());
        }
        let alpha = if img.channels == 4 { Some(3) } else { None };
        let data = img
            .data
            .iter()
            .enumerate()
            .map(|(i, v)| if Some(i % img.channels as usize) == alpha { *v } else { (v * levels).round() / levels })
            .collect();
        Ok(vec![Port { name: "image".into(), value: Value::Image(Image { data, ..img }) }])
    }
}

export!(Plugin);
"#;

const README_WASM: &str = r#"# {{id}}

A sandboxed WebAssembly component plugin.

```sh
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
sigmaray plugin test .
sigmaray plugin install . --yes
sigmaray {{generator}} in.png --levels 4 -o out/
```
"#;
