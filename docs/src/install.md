# Install

## Desktop app

Download the installer for your system from the
[releases page](https://github.com/ismael-wittwer/sigmaray/releases):

| System | File |
|---|---|
| Windows 10 and 11 | `Sigmaray_<version>_x64-setup.exe` (NSIS) or `Sigmaray_<version>_x64_en-US.msi` |
| macOS (Apple silicon or Intel) | `Sigmaray_<version>_aarch64.dmg` or `Sigmaray_<version>_x64.dmg` |
| Linux | `Sigmaray_<version>_amd64.AppImage`, `.deb` or `.rpm` |

Pushes to `main` publish a Windows preview at a fixed address:
[Sigmaray-windows-x64-setup.exe](https://github.com/ismael-wittwer/sigmaray/releases/download/preview/Sigmaray-windows-x64-setup.exe).
That link always serves the newest build. The table above is the versioned installers from a published `v*` release.

The app uses the GPU through Vulkan, Metal or DirectX 12 and falls back to the CPU when none is
available. On Windows it needs the WebView2 runtime, which Windows 11 already includes; the
installer adds it on Windows 10 when missing.

## Command line

The CLI is a single binary. Download `sigmaray-<version>-<target>.tar.gz` (or `.zip` on Windows)
from the releases page, unpack it and put `sigmaray` on your `PATH`. Keep any library files that
come with it (for example `DirectML.dll`) next to the binary.

Pushes to `main` also publish a Windows CLI preview at a fixed address:
[sigmaray-windows-x64.zip](https://github.com/ismael-wittwer/sigmaray/releases/download/preview/sigmaray-windows-x64.zip).

| Target | Local AI acceleration |
|---|---|
| `x86_64-pc-windows-msvc` | DirectML (any DirectX 12 GPU) |
| `aarch64-apple-darwin`, `x86_64-apple-darwin` | Core ML |
| `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | CPU (build with `--features cuda` for NVIDIA) |

Image processing and baking use the GPU on every target; the table is only about the ONNX
Runtime execution provider for the local AI ops.

### With Cargo

```sh
cargo install --locked sigmaray-cli                    # from crates.io
cargo install --locked --git https://github.com/ismael-wittwer/sigmaray sigmaray-cli
cargo install --locked sigmaray-cli --features cuda    # NVIDIA CUDA for local AI
```

The features `cuda`, `directml` and `coreml` pick extra ONNX Runtime execution providers. ONNX
Runtime itself is downloaded and linked at build time. On Linux the build needs `pkg-config`,
`libssl-dev` and `libdbus-1-dev` (the last one for the OS keychain).

## Docker

The image runs the CLI, so everything below works with `docker run`:

```sh
docker run --rm -v "$PWD:/work" ghcr.io/ismael-wittwer/sigmaray pbr rock.jpg -o maps --json
docker run --rm -i -v "$PWD:/work" ghcr.io/ismael-wittwer/sigmaray mcp            # MCP over stdio
docker run --rm -p 7878:7878 -e SIGMARAY_TOKEN=change-me \
  ghcr.io/ismael-wittwer/sigmaray serve --addr 0.0.0.0:7878 --allow-remote         # HTTP API
```

`ghcr.io/ismael-wittwer/sigmaray:latest-cuda` runs the local AI models with CUDA:

```sh
docker run --rm --gpus all -v "$PWD:/work" -v sigmaray-models:/models \
  ghcr.io/ismael-wittwer/sigmaray:latest-cuda height rock.jpg --ai-model depth-anything-v2-small
```

Inside the container models are stored in `/models` (mount a volume to keep them) and download
automatically when an op needs one (`SIGMARAY_AUTO_DOWNLOAD=1`). The CPU image sets
`SIGMARAY_DEVICE=cpu`. To build the images yourself:

```sh
docker build -t sigmaray .
docker build -t sigmaray:cuda --build-arg VARIANT=cuda .
```

## Environment variables

| Variable | Effect |
|---|---|
| `SIGMARAY_DEVICE` | `auto` (default), `gpu` or `cpu` |
| `SIGMARAY_EP` | ONNX Runtime provider: `auto`, `cpu`, `cuda`, `directml`, `coreml` |
| `SIGMARAY_MODEL_DIR` | Where local AI models live |
| `SIGMARAY_AUTO_DOWNLOAD` | `1` downloads a missing model instead of failing with exit code 7 |
| `SIGMARAY_CONFIG_DIR` | Settings, plugin approvals and provider manifests |
| `SIGMARAY_PLUGIN_DIR` | Where installed plugins live |
| `SIGMARAY_<PROVIDER>_API_KEY` | API key for a cloud provider, e.g. `SIGMARAY_OPENAI_API_KEY` |
| `SIGMARAY_TOKEN` | Bearer token required by `sigmaray serve` |
| `SIGMARAY_LOG` | Log filter, e.g. `sigmaray=debug` |
