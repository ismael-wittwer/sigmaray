# examples.contrast

A declarative Sigmaray plugin. Try it without installing:

```sh
sigmaray --plugin-dir . ops describe examples.contrast
sigmaray plugin test .
```

Install it for your user:

```sh
sigmaray plugin install . --yes
sigmaray examples.contrast input.png -o out/
```
