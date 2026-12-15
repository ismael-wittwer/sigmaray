# Development

## Layout

| Crate | |
|---|---|
| `sigmaray-core` | Images, map kinds, colour spaces, errors, CPU image processing |
| `sigmaray-io` | Images (PNG, JPEG, TGA, TIFF, EXR, BMP, WebP) and meshes (glTF, OBJ, FBX) |
| `sigmaray-gpu` | wgpu device, compute pipelines, the WGSL generator runtime |
| `sigmaray-sdk`, `sigmaray-sdk-macros` | The generator trait, registry, `#[generator]`, conformance harness, subprocess protocol |
| `sigmaray-ops` | Every built-in 2D generator |
| `sigmaray-bake` | BVH and GPU ray-cast baker, cages, mikktspace |
| `sigmaray-ai` | ONNX Runtime sessions, model catalog and downloads, BYOK providers |
| `sigmaray-graph` | Recipes, planning, the content-hash cache, the executor |
| `sigmaray-plugin-host` | Plugin discovery, approval, WGSL/ONNX manifests, process and WASM hosts, scaffolding |
| `sigmaray-api` | The engine facade, MCP server, HTTP server, OpenAPI |
| `sigmaray-cli` | The `sigmaray` binary |
| `apps/desktop` | Tauri 2 shell (`src-tauri`) and the Svelte 5 interface (`src`) |

## Building

```sh
cargo build -p sigmaray-cli                      # target/debug/sigmaray
cargo build -p sigmaray-cli --release --features directml   # or cuda, coreml

cd apps/desktop && npm ci
npx tauri dev                                    # desktop app with hot reload
npx tauri dev -- -- texture.png                  # open a file on start
npx tauri build                                  # installers for this OS
```

Linux needs the WebKitGTK development packages listed in `.github/actions/setup/action.yml`.

## Tests

```sh
cargo test --workspace                           # everything; GPU tests skip without an adapter
cargo test -p sigmaray-ops                       # golden images and conformance for every built-in
SIGMARAY_BLESS=1 cargo test -p sigmaray-ops      # accept intended output changes
cargo test -p sigmaray-gpu -p sigmaray-bake -p sigmaray-plugin-host \
  --features sigmaray-gpu/gpu-tests,sigmaray-bake/gpu-tests,sigmaray-plugin-host/gpu-tests
cd apps/desktop && npm run check                 # Svelte and TypeScript
```

GPU tests skip with a message when no adapter is found; the `gpu-tests` features make that a
failure, so a GPU machine or CI job can't pass by accident. `SIGMARAY_ALLOW_SOFTWARE_GPU=1` accepts
a software adapter such as Mesa lavapipe, which is how CI runs them. The GPU baker is tested
against the CPU baker, and WGSL plugins against their formula.

The baker is checked against Blender: `crates/sigmaray-bake/tests/reference.rs` compares a
tangent-space normal bake with one made by Cycles on the same meshes (mean error 0.09°). The
fixtures come from `tools/blender/bake_reference.py`:

```sh
blender -b --factory-startup --python tools/blender/bake_reference.py -- crates/sigmaray-bake/tests/fixtures
```

## Benchmarks

```sh
cargo bench -p sigmaray-ops                      # 2D generators at 512²
cargo bench -p sigmaray-bake                     # CPU and GPU bakes
```

## Code style

`cargo fmt` (see `rustfmt.toml`) and `cargo clippy --workspace --all-targets -- -D warnings` must
be clean. Keep generators deterministic for a given seed, return errors with the right
`sigmaray_core::Error` variant (it becomes the exit code and HTTP status), and give every param a
doc comment: it is the CLI help, the inspector tooltip and the agent's documentation at once.

## Documentation

This book lives in `docs/`. The pages under `reference/` are generated; after changing an op's
descriptor or params, or the model catalog, run:

```sh
tools/gen-docs.sh
mdbook serve docs
```

## CI and releases

`.github/workflows/ci.yml` runs formatting, clippy and the Svelte check; tests on Linux, Windows
and macOS; the GPU tests on lavapipe; and the docs build, which fails when the generated
references are stale.

Pushing to `main` runs `.github/workflows/preview.yml`, which builds the Windows NSIS installer
and the Windows CLI and uploads `Sigmaray-windows-x64-setup.exe` and `sigmaray-windows-x64.zip`
to the `preview` prerelease, moving the `preview` tag to the new commit. Both assets are replaced
on every push. Windows desktop builds enable DirectML from `tauri.windows.conf.json`. Installer
builds also pass `--config src-tauri/tauri.bundle-windows.conf.json` to bundle the ONNX Runtime
DLLs. That file is kept separate because its `target/release` glob fails debug builds.

Pushing a `v*` tag runs `.github/workflows/release.yml`, which creates a draft release with:

- CLI archives for Linux (x86-64, ARM64), Windows (DirectML) and macOS (Apple silicon, Intel;
  CoreML),
- desktop installers built by `tauri-action` (signed when the signing secrets are set),
- `ghcr.io/ismael-wittwer/sigmaray` images, `cpu` and `cuda`,
- and, when the `PUBLISH_CRATES` variable is set, the crates on crates.io.
