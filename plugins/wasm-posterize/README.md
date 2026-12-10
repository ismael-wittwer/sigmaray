# examples.posterize

A sandboxed WebAssembly component plugin.

```sh
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
sigmaray plugin test .
sigmaray plugin install . --yes
sigmaray examples.posterize in.png --levels 4 -o out/
```
