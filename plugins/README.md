# Example plugins

Each folder is a complete plugin, created with `sigmaray plugin new` and exercised by
`crates/sigmaray-plugin-host/tests/plugins.rs`. Copy one to start your own.

| Folder | Kind | Generator | Needs |
|---|---|---|---|
| `wgsl-contrast` | declarative WGSL shader | `examples.contrast` | GPU |
| `onnx-midas` | declarative ONNX model | `examples.midas` | local AI runtime, model download |
| `rust-terrace` | subprocess (Rust, `sigmaray-sdk`) | `examples.terrace` | `cargo build --release` |
| `python-invert` | subprocess (Python, standard library) | `examples.invert` | `python` on `PATH` |
| `wasm-posterize` | sandboxed WASM component | `examples.posterize` | `cargo build --release --target wasm32-wasip2` |

```sh
sigmaray plugin test plugins/wgsl-contrast          # conformance suite
sigmaray --plugin-dir plugins/python-invert examples.invert in.png -o out/
sigmaray plugin install plugins/rust-terrace --build --yes
```

Plugins declare capabilities (`gpu`, `ai-local`, `network`, `filesystem`) in
`sigmaray-plugin.toml`; installed plugins load only after the user approves them
(`sigmaray plugin approve <id> --all`). Folders passed with `--plugin-dir` are trusted.
