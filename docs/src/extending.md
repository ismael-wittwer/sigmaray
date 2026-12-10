# Writing generators

Every op in Sigmaray, built-in or not, is a **generator**: a descriptor (id, version, ports,
category), a params JSON Schema and a `run` function. Once registered, a generator appears
everywhere at once: as a CLI subcommand with flags generated from its schema, as an MCP tool and
HTTP route, as a node in the desktop graph editor with an inspector built from the same schema,
and in `sigmaray manifest` and the [op reference](reference/ops.md).

There are five ways to write one:

| Kind | You write | Runs | Start with |
|---|---|---|---|
| WGSL | A compute shader and `generator.toml` | On the GPU, CPU fallback via the software adapter | `sigmaray plugin new --kind wgsl my-op` |
| ONNX | `generator.toml` pointing at a model | ONNX Runtime | `--kind onnx` |
| Rust | A `TypedGenerator` impl | A subprocess, or compiled in | `--kind rust` |
| Python (or any language) | A JSON-RPC loop on stdio | A subprocess | `--kind python` |
| WASM | A WIT component | Sandboxed in wasmtime, no host access | `--kind wasm` |

The [`plugins/`](https://github.com/ismael-wittwer/sigmaray/tree/main/plugins) folder has a
working example of each.

## The plugin folder

```text
my-op/
  sigmaray-plugin.toml     # who you are and what you need
  generator.toml           # declarative kinds: ports, params, shader or model
  shader.wgsl              # (WGSL)
  tests/golden/            # written by `plugin test --bless`
```

```toml
# sigmaray-plugin.toml
[plugin]
id = "studio.contrast"
name = "Contrast"
version = "0.1.0"
description = "Adjusts contrast around mid-grey."
license = "MIT"
kind = "declarative"           # declarative (WGSL/ONNX), process or wasm
capabilities = ["gpu"]         # gpu, ai-local, network, filesystem

# kind = "process" instead:
# [process]
# command = "python"
# args = ["plugin.py"]
```

```toml
# generator.toml
type = "wgsl"
id = "studio.contrast"
version = 1
name = "Contrast"
category = "utility"
description = "Adjusts contrast around mid-grey."
tiling = true                  # output tiles if the input does
shader = "shader.wgsl"

[[inputs]]
name = "image"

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
cli = "sigmaray studio.contrast in.png --amount 2 -o out/"
```

For WGSL, the bindings and helpers (`dims`, `fetch_<input>(x, y)`, `param_<name>()`,
`store(x, y, v)`, `uv(x, y)`, `hash(p)`) are generated from `generator.toml` and prepended to
your shader:

```wgsl
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= dims.width || id.y >= dims.height) { return; }
    let c = fetch_image(i32(id.x), i32(id.y));
    let rgb = (c.rgb - vec3<f32>(0.5)) * param_amount() + vec3<f32>(0.5);
    store(id.x, id.y, vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), c.a));
}
```

## Develop, test, install

```sh
sigmaray plugin new --kind wgsl my-op
sigmaray --plugin-dir my-op my-op in.png -o out/     # run it without installing
sigmaray plugin test my-op                           # conformance suite
sigmaray plugin test my-op --bless                   # record golden images
sigmaray plugin install my-op                        # user folder; --project for ./.sigmaray/plugins
sigmaray plugin approve my-op --all
```

The desktop app loads installed, approved plugins at startup; they appear in the graph editor's
library with an inspector built from their params schema.

`plugin test` checks that a generator:

- has a valid descriptor and params schema,
- runs with its defaults,
- rejects unknown params,
- is deterministic,
- keeps a tiling input tiling (if it says `tiling`),
- stops when cancelled,
- and, with golden images recorded, still produces them.

## Capabilities and trust

Plugins declare what they need. Installed plugins load only after the user approves those
capabilities (`plugin approve`, or `plugin install --yes`/`--approve gpu`); a plugin whose
manifest later asks for more is disabled until approved again. Folders passed with `--plugin-dir`
are trusted, since you are developing them.

WASM plugins are sandboxed: they never see environment variables or arguments, and reach files or
the network only through the `filesystem` and `network` capabilities the user approved. Process
plugins are ordinary native programs, so approving one effectively grants them everything; prefer
WASM for plugins you distribute.

## Rust generators

The same Rust code works as a subprocess plugin and as a built-in. Params are an ordinary struct;
its doc comments, ranges and defaults become the JSON Schema, CLI flags and inspector widgets.

```rust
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
        GeneratorDescriptor::new("examples.terrace", 1, "Terrace height", Category::Height)
            .description("Quantizes a height map into terraces.")
            .input(PortSpec::image("height").kind(MapKind::Height).required())
            .output(PortSpec::image("height").kind(MapKind::Height))
            .tiling()
            .example("Six terraces", "sigmaray examples.terrace height.png --levels 6 -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Params) -> Result<Ports> {
        let h = inputs.image("height")?;
        let n = p.levels.max(2) as f32 - 1.0;
        ctx.progress(0.5, "terracing");
        Ok(Ports::single("height", h.map(|v| (v * n).round() / n)))
    }
}

// As a plugin binary:
fn main() -> std::io::Result<()> {
    sigmaray_sdk::process::serve_inventory()
}
```

`RunContext` gives a generator the GPU (`ctx.gpu()`, `None` on CPU), local models
(`ctx.models()`), cloud providers, progress, cancellation checks, a temp folder, the run seed and
whether this is a preview run. `ctx.call(id, inputs, params)` runs another generator, which is how
`pbr.from_color` is built from the single-map ops. Bump `version` when outputs change; recipes can
pin `op@version`.

To make it a built-in instead, add the module to `crates/sigmaray-ops/src/` (or depend on the
crate from the CLI). `#[generator]` registers it; there is no list to update. Built-ins get the
same conformance suite plus golden images in `crates/sigmaray-ops/tests/golden`, refreshed with
`SIGMARAY_BLESS=1 cargo test -p sigmaray-ops`.

## The subprocess protocol

Process plugins speak newline-delimited JSON-RPC 2.0 on stdin and stdout:

| Method | |
|---|---|
| `initialize` | Returns `api_version` and the plugin's generators (descriptor and params schema) |
| `run` | `{generator, inputs, params, preview, seed, work_dir}`; returns `{outputs}` |
| `cancel` (notification) | `{request}`: stop that run |
| `shutdown` | Reply `{}`, then exit |

Images are passed as files of raw little-endian `f32` samples with interleaved channels, described
by `{type: "image", path, width, height, channels, kind, color_space}`; meshes as OBJ files; and
scalars, text and JSON inline. The plugin sends `progress {request, fraction, message}` and
`log {level, message}` notifications. Errors carry a stable code in `error.data.code` (`invalid_params`, `invalid_input`, ...),
which becomes the CLI exit code. `plugins/python-invert/plugin.py` implements the whole protocol
in 100 lines of standard-library Python.
