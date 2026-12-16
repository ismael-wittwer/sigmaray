# Sigmaray

PBR texture maps, seamless textures, skies and high-to-low-poly baking, as a desktop app, a
command-line tool and an API for agents. Written in Rust, runs locally, dual-licensed under MIT or Apache-2.0.

Sigmaray is one engine with three front ends that do the same work: the desktop app, the
`sigmaray` CLI, and an agent API. A result in the app can be saved as a recipe and run again from
a script, a build pipeline or an agent.

- **Maps from a photo**: height, normal, ambient occlusion, cavity, curvature, roughness, metallic, specular, displacement, a delit albedo and a packed ORM map, with optional local AI depth.
- **Seamless textures**: quilting, PatchMatch, histogram-preserving blending, local AI seam fill and cloud models with your own key, with a measured seam score.
- **Skies**: convert between equirectangular, cube map, mirror ball and angular maps, repair seams and poles, and extend a regular photo to a full 360° sky, algorithmically or with a cloud model. HDR stays HDR.
- **Baking**: normal, ambient occlusion, curvature, height, position, thickness and more, from a high-poly mesh onto a low-poly mesh, on the GPU or the CPU, with an optional cage.
- **Recipes**: node graphs you build in the desktop editor and run anywhere, including over a whole folder.
- **For agents**: every op is a CLI command with `--json`, an MCP tool and an HTTP route, all generated from the same schemas.
- **Extensible**: new generators as WGSL shaders, ONNX models, WASM components or programs in any language.

## Material

Drop a photo on the window, or press Ctrl O. The list on the left is the maps derived from it.
Choose one to edit it in the inspector. Previews update as you drag a slider, first at preview
size and then at full resolution. Keys 1 to 4 switch the viewport between 2D, 3D, a 3×3 tile and
a compare split.

**Crop** is the first step when the photo is not already a power of two. This one is 1024 × 768.
A 1:1 crop takes the centre 512 × 512, and **Resample to 1024 px** writes a 1024 × 1024 texture.
The footer marks it **Power of two**. The same crop, stored as fractions of the image, applies to
every file in a batch.

![Crop dialog: a 512×512 square on a 1024×768 cobblestone photo, resampled to 1024×1024](docs/images/crop.webp)

![Material workspace: cobblestone repeated four times on a sphere, with broad normal detail and an Unreal Engine export profile](docs/images/material-3d.webp)

The 3D view shows the material on a sphere, cube, plane or your low-poly mesh, under an HDR
environment, with displacement. Repeat is 4 here, so the stones stay a readable size on the sphere. **Export for** sets the normal convention, the channel packing,
the file names and the image format. The Unreal Engine profile writes DirectX normals and packs
occlusion, roughness and metallic into `T_cobblestone_ORM.png`. Ambient occlusion, roughness and metallic
then read “Not exported”, because the packed texture already holds them.

![2D view of the normal map: fine detail 0.07, medium 0.43, large 0.78, Sobel kernel, DirectX format](docs/images/material-2d.webp)

The 2D view is the selected map, one channel at a time, with a pixel readout. C cycles channels.
F fits the view, and 1:1 shows actual pixels. Fine detail is kept low (0.07) and the medium and
large bands (0.43 and 0.78) shape each stone.

Height can take its large-scale shape from a local depth model. **Depth Anything V2 Small** is
mixed in at weight 0.65; the frequency bands keep the mortar lines and the grain on each stone.
The badge names the model and its licence. Nothing is downloaded until you pick one.

![Height map of the cobblestones, with Depth Anything V2 Small guiding the large-scale shape](docs/images/material-height.webp)

**Make tileable** runs before the other maps. Algorithmic engines run locally. Local AI uses LaMa,
and Cloud AI uses your own key and asks before it spends anything. The badge in the tile view is
the seam score from `seamless.check`: about 1 means the texture tiles. This pass is image quilting.

![Tile view of a quilting seamless pass, with the seam heatmap and a score of 1.09](docs/images/material-tile.webp)

**Compare** pins the current map with P and splits it against the map after the next edit.
The left half is the pinned normal, with the broad stone detail. The right half is the same map
with fine detail at 1.6.

![Compare split of the cobblestone normal: pinned broad detail on the left, fine detail on the right](docs/images/material-compare.webp)

## Sky

Drop a panorama, a cube map, a mirror ball photo or a regular photo. Sigmaray detects which it is,
builds a full panorama from a photo, repairs the 360° seam and the poles, and exports an
equirect, a cube map, a mirror ball or an angular map as EXR, HDR or PNG. Building and repairing
each have an algorithmic and a cloud engine. The 3D view puts you inside the sky with a chrome
ball lit by it.

## Bake

Drop a low-poly mesh and a high-poly mesh (OBJ, glTF, GLB, PLY or FBX). Names containing `low` or
`high` land in the right slots. An optional cage mesh sets the ray distances. Ctrl B bakes.

![Bake workspace: the tangent-space normal baked onto a low-poly sphere, with full UV coverage and ray misses under 0.1%](docs/images/bake.webp)

The report next to the meshes is the bake result: UV coverage, ray misses, samples per texel,
whether it ran on the GPU, and the height range. A ray-miss overlay shows where rays failed to
hit the high poly. The maps match Blender's Cycles to within a tenth of a degree on the reference
fixture.

## Graph

The graph is the same recipe as nodes: inputs on the left, ops in the middle, exports on the
right. Every image node shows a live thumbnail. Tab, double-click or right-click adds a node.
Drag between ports to connect.

![Node graph of the cobblestone material: crop, quilting, AI-guided height, normal and a packed ORM export](docs/images/graph.webp)

**Edit the material as a node graph** opens the current stack here, where you can do what the
stack cannot: blend two normal maps, run a plugin, or mix an AI depth estimate into the height.
Save recipe writes TOML, including the node positions. `sigmaray run` executes that file and
ignores the positions.

## Models and keys

![Models and keys, with local depth models, their licences and download buttons](docs/images/models.webp)

Local models estimate depth, fill seams and upscale. They download only when you ask, and every
model in the catalog is open source with a licence that allows commercial use. Cloud providers
are listed with whether a key is set. Keys stay in the OS keychain or an environment variable and
leave the machine only in the call to that provider.

Ctrl K opens the command palette from any workspace: open, export, bake, switch view, or copy the
current recipe as TOML.

![Command palette over the material workspace, with open, export, batch, and the workspace list](docs/images/palette.webp)

## Command line

```sh
sigmaray pbr rock.jpg -o maps/
sigmaray seamless rock.jpg -o tiled/
sigmaray tiling-check tiled/rock_image.png
sigmaray sky pano.hdr --to cube -o sky/
sigmaray bake --low low.fbx --high high.obj --maps normal,ao -o maps/
sigmaray batch material.sigma.toml textures/ -o out/
sigmaray mcp
```

`sigmaray <command> --help` lists every flag with its default and range. With `--json` the result
is one JSON document on stdout and logs go to stderr.

## Agents

`sigmaray mcp` speaks MCP over stdio for Cursor, Claude and other clients. `sigmaray serve`
exposes the same ops as HTTP with an OpenAPI document. Every command also accepts `--json`, so a
script can do what an agent can. See the [agent guide](docs/src/agents/index.md).

## Install

Desktop installers, the CLI binary, `cargo install` and Docker are in the
[install guide](docs/src/install.md). The app uses the GPU through Vulkan, Metal or DirectX 12 and
falls back to the CPU when none is available.

The rest of the user guide: [desktop app](docs/src/desktop.md), [command line](docs/src/cli.md),
[recipes](docs/src/recipes.md), [seamless textures](docs/src/guides/seamless.md),
[skies](docs/src/guides/sky.md), [baking](docs/src/guides/baking.md), [local models](docs/src/guides/models.md),
[cloud AI with your own key](docs/src/guides/byok.md), [writing generators](docs/src/extending.md)
and [development](docs/src/development.md).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Local AI
models are downloaded separately under their own licences, all of which allow commercial use; see
the [model reference](docs/src/reference/models.md).

The material screenshots start from a 1024×768 cobblestone photo, cropped to 512×512 and resampled to 1024×1024.
