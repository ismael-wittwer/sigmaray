# examples.midas

A declarative Sigmaray plugin. Try it without installing:

```sh
sigmaray --plugin-dir . ops describe examples.midas
sigmaray plugin test .
```

Install it for your user:

```sh
sigmaray plugin install . --yes
sigmaray examples.midas input.png -o out/
```
