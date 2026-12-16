# Sigmaray

Sigmaray turns photos and scans into game-ready materials and bakes high-poly detail onto
low-poly meshes. It is one Rust engine with three front ends that do exactly the same things:

- a **desktop app** with live previews, a 3D material view, tiling checks and a node graph editor;
- the **`sigmaray` CLI**, which works on its own in scripts, build pipelines and containers;
- an **agent API**: an MCP server, a local HTTP API with an OpenAPI document, and `--json` on
  every command.

What it makes:

| From | Maps |
|---|---|
| A colour photo | albedo (delit), height, normal, ambient occlusion, roughness, metallic, specular, displacement, cavity, curvature, packed ORM |
| Any texture | a seamless version, by quilting, PatchMatch, histogram-preserving blending, local AI inpainting (LaMa) or a cloud model with your own key |
| A panorama, cube map, mirror ball or photo | a seamless sky as an equirect, cube map, mirror ball or angular map, HDR kept; photos are extended to the full sphere algorithmically or by a cloud model |
| A height or normal map | normals (OpenGL or DirectX), height from normals, AO, cavity, curvature |
| A high-poly and a low-poly mesh | tangent and object-space normals, AO, bent normals, curvature, thickness, position, height, material ID, vertex colour, mask |

Local AI models estimate depth for better height maps (Depth Anything, MiDaS, MoGe), fill seams
(LaMa) and upscale (Swin2SR, Real-ESRGAN). Every model in the catalog is open source and its
licence allows commercial use; models download only when you ask for them.

Generators are plugins of one interface. The built-in ones are Rust; you can add your own as a
WGSL shader, an ONNX model, a sandboxed WASM component or a program in any language, and they show
up in the CLI, the desktop app and the agent API automatically. See [Writing generators](extending.md).

## Thirty seconds with the CLI

```sh
sigmaray pbr rock.jpg -o maps/                    # every map from one photo
sigmaray seamless rock.jpg -o tiled/              # make it tile: tiled/rock_image.png
sigmaray tiling-check tiled/rock_image.png        # score about 1 = seamless
sigmaray bake --low low.fbx --high high.obj --maps normal,ao -o maps/
sigmaray batch material.sigma.toml textures/ -o out/   # one recipe, a whole folder
```

Sigmaray is dual-licensed under MIT or Apache-2.0.
