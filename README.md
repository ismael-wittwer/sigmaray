# Sigmaray

PBR texture maps, seamless textures and high-to-low-poly baking, as a desktop app, a command-line
tool and an API for agents. Written in Rust, runs locally, MIT or Apache-2.0.

- **Maps from a photo**: height, normal, ambient occlusion, cavity, curvature, roughness,
  metallic, specular, displacement, a delit albedo and packed ORM, with optional local AI depth.
- **Seamless textures**: quilting, PatchMatch, histogram-preserving blending, local AI seam fill
  and cloud models with your own key, with a measured seam score.
- **Baking**: normal, AO, curvature, height, position, thickness and more from high to low poly
  meshes, on the GPU or CPU, with cages; matches Blender's Cycles to within a tenth of a degree.
- **Recipes**: node graphs you build in the desktop editor and run anywhere, over whole folders.
- **For agents**: every op is a CLI command with `--json`, an MCP tool and an HTTP route, all
  generated from the same schemas.
- **Extensible**: new generators as WGSL shaders, ONNX models, WASM components or programs in any
  language.

```sh
sigmaray pbr rock.jpg -o maps/
sigmaray seamless rock.jpg -o tiled/
sigmaray bake --low low.fbx --high high.obj --maps normal,ao -o maps/
sigmaray mcp                                    # for Cursor, Claude and other MCP clients
```

Read the [user guide](docs/src/introduction.md): [install](docs/src/install.md),
[desktop app](docs/src/desktop.md), [CLI](docs/src/cli.md), [agents](docs/src/agents/index.md),
[writing generators](docs/src/extending.md) and [development](docs/src/development.md).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Local AI
models are downloaded separately under their own licences, all of which allow commercial use; see
the [model reference](docs/src/reference/models.md).
