# examples.terrace

A Rust generator packaged as a subprocess plugin.

```sh
cargo test                       # conformance suite
cargo build --release
sigmaray plugin test .           # same suite, through the plugin protocol
sigmaray plugin install . --build --yes
sigmaray examples.terrace height.png -o out/
```
