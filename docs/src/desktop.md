# Desktop app

The app has five workspaces, picked in the top bar: **Material**, **Sky**, **Bake**, **Graph** and
**Models & keys**. Everything it does is a recipe run by the same engine as the CLI, so any result
can be saved as a recipe (Ctrl S) or copied as a CLI command and repeated without the app.

Press **Ctrl K** anywhere to search every command.

## Material

Drop a photo on the window (or Ctrl O). The left panel lists the maps Sigmaray derives from it;
select one to adjust it in the inspector on the right. Previews update as you drag a slider: they
run at preview size first, then refine to full resolution.

- **Crop** (the crop button on the source, or Crop in its inspector) opens the crop dialog. Drag to
  draw, move or resize the region; edges snap to the image bounds and centre (hold Ctrl to drag
  freely). Lock the aspect ratio (original, 1:1, 2:1, 3:2, 4:3, 16:9 or custom, landscape or
  portrait; Shift keeps the current shape), pick a power-of-two size, keep sides at powers of two
  while dragging, and optionally resample the result to a power-of-two size. The crop is an
  `image.crop` node at the start of the recipe, stored as fractions of the image, so batch runs crop
  the same region of every image.
- **Make tileable** runs one of the seamless engines before every other map. Algorithmic engines
  run locally in milliseconds; **Local AI** uses LaMa; **Cloud AI** uses your own API key and
  asks before it spends money. The verdict next to it is the seam score from `seamless.check`.
- **Full PBR set** turns on every map.
- **Export for** picks an export profile (Unreal Engine, Unity HDRP, Unity URP, Godot, glTF / three.js,
  Blender, separate maps, or your own). A profile sets the normal map convention (OpenGL or DirectX), the
  channel packing (for example ORM), the image format and bit depth, and the file names.
  The pencil button edits a custom profile or customizes a copy of a built-in one; **+** starts a new one.

### Export profiles

Built-in and custom profiles share one JSON format. Custom profiles are saved as `{id}.json` in the
`export-profiles` folder of the Sigmaray config directory (on Windows
`%APPDATA%\sigmaray\sigmaray\config\export-profiles`), so you can also write or share them by hand:

```json
{
  "id": "studio",
  "name": "Studio",
  "description": "TGA textures with DirectX normals",
  "normal_format": "directx",
  "pack": "unreal_orm",
  "naming": "T_{name}_{suffix}",
  "format": "tga",
  "maps": {
    "albedo": { "suffix": "D" },
    "normal": { "suffix": "N" },
    "packed": { "suffix": "ORM" },
    "height": { "suffix": "H", "format": "png", "bit_depth": "16" },
    "ao": { "suffix": "AO", "export": true }
  }
}
```

- `naming` is the file name without extension: `{name}` is the material name, `{suffix}` the map's
  suffix (its id when unset) and `{map}` the map id.
- `format` is `png`, `tga`, `tiff`, `exr`, `jpg`, `webp`, `bmp` or `dds`; a map can override it, and
  `bit_depth` (`"8"`, `"16"` or `"32"`) is clamped to what the format supports.
- `pack` is the id of a packing profile (see below), for example `unreal_orm`. When set, the maps it
  packs go into the packed texture and are only written separately when their entry says
  `"export": true` (height is always kept).
- `export` turns a map on or off when the profile is picked; leave it out to keep your choice.

### Packing profiles

A packing profile says what goes into each channel of the packed texture. The built-ins are
`unreal_orm`, `gltf_orm`, `godot_orm`, `unity_hdrp_mask` and `unity_urp_metallic`. In the export
profile editor, the buttons next to **Packing** customize the selected layout or create a new
one. Custom packing profiles are saved as `{id}.json` in the `pack-profiles` folder next to
`export-profiles`:

```json
{
  "id": "studio_mask",
  "name": "Studio mask",
  "description": "Metallic, AO, cavity and smoothness",
  "channels": [
    { "source": "metallic" },
    { "source": "ao" },
    { "source": "cavity" },
    { "source": "roughness", "invert": true }
  ]
}
```

- `channels` lists R, G, B and optionally A (1 to 4 entries).
- `source` is `ao`, `roughness`, `metallic`, `height`, `cavity`, `curvature`, `detail_mask` (white)
  or `constant`, which writes `value` (0 to 1).
- `invert` writes 1 − value, so inverted roughness is smoothness.
- Custom profiles run as `pack.channels` with `preset: "custom"` and the channels as `layout`. A
  packing profile can't be deleted while an export profile still uses it.
- **Batch a folder…** applies the current material, with every setting, to each image in a
  folder and exports a full set per image. It is the same as `sigmaray batch` with the saved
  recipe.

The viewport has four modes (keys 1 to 4):

| Mode | Shows |
|---|---|
| 2D | The selected map, one channel at a time (C cycles channels), with a pixel readout |
| 3D | The material on a sphere, cube, plane or your low-poly mesh, with HDR environments and displacement |
| Tile | 3×3 tiling with the seam heatmap overlaid |
| Compare | A pinned result (P) against the current one, split by a divider you can drag |

F fits the view, and **1:1** shows actual pixels.

## Sky

Drop a panorama, cube map, mirror ball photo or regular photo. The left panel shows the steps
from that source to a seamless sky (build the panorama from a photo, repair seams and poles,
write the output projection); select one to adjust it in the inspector. Each of the first two
has an **Algorithmic** and a **Cloud AI** engine. The 3D view puts you inside the sky with a
chrome or matte ball lit by it, 2D shows the selected step and Tile checks the 360° seam.
**Export sky** (Ctrl E) writes an equirect, cube map (optionally also six face files), mirror
ball or angular map as EXR, Radiance HDR or PNG. See
[Skies and environment maps](guides/sky.md).

## Bake

Drop a low-poly and a high-poly mesh (OBJ, glTF, GLB, PLY or FBX). Names containing `low`/`high`
(or `_lp`/`_hp`) go to the right slots; you can also drop onto a slot. An optional cage mesh gives
exact ray distances. Pick the maps, press **Bake** (Ctrl B) and check the result facts: coverage,
ray misses (with an overlay that shows where rays missed), height range and warnings. See
[Baking](guides/baking.md) for what the settings do.

## Graph

The graph editor shows a recipe as nodes: inputs on the left, ops in the middle and exports on the
right. Every node shows a live thumbnail of its output, and the inspector shows the selected
node's settings with a large preview.

| Do | How |
|---|---|
| Add a node | Tab, double-click or right-click the canvas, or pick one from the library on the left |
| Connect | Drag from an output port to an input port |
| Add a node that takes this output | Drag from an output port and drop on empty canvas |
| Disconnect | Drag a connected input away and drop it anywhere |
| Export an output | Tick it under **Export** in the inspector, or drop a wire on empty canvas and pick *Export to a file* |
| Delete, duplicate | Del, Ctrl D |
| Pan, zoom, frame | Drag the background, mouse wheel, F |

Nodes whose required inputs are not connected are skipped by the preview and say what they need.
Wires are coloured by type: images, meshes, and numbers or JSON. Cycles cannot be connected.

**Edit the material as a node graph** (Ctrl K) opens the current material stack in the graph,
where you can add anything the stack can't do: blend normals from two sources, run a plugin, mix
an AI depth estimate into the height. Recipes that are not plain material stacks always open in
the graph. **Save recipe** writes TOML with the node positions, which `sigmaray run` ignores.

## Models & keys

Local AI models with their task, licence, size and project page; install or remove them here or
with `sigmaray models`. Cloud providers list whether a key is set and where it comes from (the OS
keychain or an environment variable). Keys never leave the machine except in calls to that
provider.

## Shortcuts

| Keys | Action |
|---|---|
| Ctrl K | Command palette |
| Ctrl O | Open an image (Material, Sky), mesh (Bake) or recipe (Graph) |
| Ctrl E, Shift Ctrl E | Export, export to another folder |
| Ctrl S | Save the workspace as a recipe |
| Ctrl B | Bake |
| Ctrl Z, Ctrl Shift Z | Undo, redo |
| 1 2 3 4 | 2D, 3D, Tile, Compare |
| C, P, F | Cycle channels, pin for comparison, fit |
