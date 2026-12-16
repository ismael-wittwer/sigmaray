# Sigmaray op reference

Generated from the live registry by `sigmaray docs ops`. Do not edit by hand.

- **height**: [`displacement.from_height`](#displacementfrom_height), [`height.from_color`](#heightfrom_color), [`height.from_normal`](#heightfrom_normal)
- **normal**: [`normal.blend`](#normalblend), [`normal.convert`](#normalconvert), [`normal.from_color`](#normalfrom_color), [`normal.from_height`](#normalfrom_height)
- **occlusion**: [`ao.from_height`](#aofrom_height), [`cavity.from_height`](#cavityfrom_height), [`curvature.from_height`](#curvaturefrom_height)
- **material**: [`albedo.delight`](#albedodelight), [`metallic.from_color`](#metallicfrom_color), [`roughness.from_color`](#roughnessfrom_color), [`specular.from_color`](#specularfrom_color)
- **bake**: [`bake.mesh`](#bakemesh)
- **seamless**: [`seamless.ai_inpaint`](#seamlessai_inpaint), [`seamless.check`](#seamlesscheck), [`seamless.cloud`](#seamlesscloud), [`seamless.histogram`](#seamlesshistogram), [`seamless.make`](#seamlessmake), [`seamless.offset_blend`](#seamlessoffset_blend), [`seamless.patchmatch`](#seamlesspatchmatch), [`seamless.quilt`](#seamlessquilt)
- **sky**: [`sky.check`](#skycheck), [`sky.cloud`](#skycloud), [`sky.convert`](#skyconvert), [`sky.from_photo`](#skyfrom_photo), [`sky.make`](#skymake), [`sky.seamless`](#skyseamless)
- **ai**: [`ai.cloud_inpaint`](#aicloud_inpaint), [`ai.depth`](#aidepth), [`ai.inpaint`](#aiinpaint), [`ai.upscale`](#aiupscale)
- **utility**: [`image.channel`](#imagechannel), [`image.color_correct`](#imagecolor_correct), [`image.crop`](#imagecrop), [`image.histogram_match`](#imagehistogram_match), [`image.levels`](#imagelevels), [`image.resize`](#imageresize), [`image.upscale`](#imageupscale), [`pack.channels`](#packchannels)
- **composite**: [`pbr.from_color`](#pbrfrom_color)

## `ai.cloud_inpaint`

**Cloud inpaint (BYOK)** · v1 · ai

Fills the white area of a mask with a cloud image model using your own API key (OpenAI, Stability, fal.ai, Replicate, Gemini or a provider manifest). Pixels outside the mask are kept exactly. Sends the image to the provider and may cost money; see `usage` for the estimate.

_non-deterministic · needs `network`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `mask` * | in | Image | mask | White = repaint, black = keep |
| `image` * | out | Image |  |  |
| `usage` * | out | Json |  | Provider, model, number of calls and estimated cost in USD |

| Param | Type | Default | Description |
|---|---|---|---|
| `provider` | string | `""` | BYOK provider id (see `sigmaray keys list`). Required: cloud calls are never made implicitly. |
| `prompt` | string | `"Fill the masked area so it blends naturally with its surroundings."` | What to paint into the masked area. |
| `model` | string | `""` | Provider model. Empty = the provider's default. |

Replace a patch with moss:

```sh
sigmaray ai.cloud_inpaint wall.png --mask patch.png --provider stability --prompt moss -o out/
```

## `ai.depth`

**AI depth** · v1 · ai

Estimates relative depth (near = bright) from a single image with a local model such as Depth Anything V2. Used by height.from_color for large-scale shape.

_preserves tiling · needs `ai-local`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  | Photo or color texture |
| `depth` * | out | Image | depth |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `model` | string | `""` | Depth model id. Empty = the default depth model. |
| `tileable` | boolean | `true` | Feed wrapped context around the edges so the depth map tiles. |
| `resolution` | integer [0, 2048] | `0` | Longest side fed to the model (0 = the model's default). Larger keeps more detail but is slower. |
| `invert` | boolean | `false` | Swap near and far. |
| `flatten` | number [0.0, 1.0] | `1.0` | Remove the camera tilt and very large-scale trends depth models infer from photos (0 = keep the raw estimate, 1 = flat surface for textures). |

Depth with the default model:

```sh
sigmaray ai.depth photo.jpg -o out/
```

Higher resolution with Depth Anything V1 Base:

```sh
sigmaray ai.depth photo.jpg --model depth-anything-v1-base --resolution 1022 -o out/
```

## `ai.inpaint`

**AI inpaint** · v1 · ai

Fills the white area of a mask with plausible content using a local inpainting model (LaMa). Only the region around the mask is processed, so the rest of the image is untouched.

_needs `ai-local`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `mask` * | in | Image | mask | White = fill, black = keep |
| `image` * | out | Image |  |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `model` | string | `""` | Inpainting model id. Empty = LaMa. |
| `context` | number [0.0, 2.0] | `0.5` | Context around the masked area, as a fraction of its size. |
| `feather` | number [0.0, 64.0] | `4.0` | Soft edge between original and inpainted pixels, in pixels. |

Remove a blemish:

```sh
sigmaray ai.inpaint photo.png --mask spot.png -o out/
```

## `ai.upscale`

**AI upscale** · v1 · ai

Upscales an image by the model's native factor (2x or 4x) with a local super-resolution model, processed in overlapping tiles. Use `upscale --ai-model` for other factors.

_preserves tiling · needs `ai-local`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `image` * | out | Image |  |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `model` | string | `""` | Upscaler model id. Empty = the default upscaler. |
| `tileable` | boolean | `true` | Keep the result tileable. |

4x with Swin2SR:

```sh
sigmaray ai.upscale small.png -o out/
```

## `albedo.delight`

**Delight albedo** · v1 · material · aliases: `delight`, `albedo`

Removes baked lighting from a photo texture: flattens large-scale shading, lifts shadows and compresses highlights. Optional AI delighting via a BYOK provider.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | base_color |  |
| `albedo` * | out | Image | albedo |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `flatten` | number [0.0, 1.0] | `0.8` | Strength of the large-scale lighting removal. |
| `radius` | number [0.01, 0.5] | `0.12` | Size of the lighting gradient removed, as a fraction of the image size. |
| `shadow_lift` | number [0.0, 1.0] | `0.4` | Brighten baked shadows. |
| `highlight_compress` | number [0.0, 1.0] | `0.3` | Darken baked highlights. |
| `provider` | string | `""` | Optional BYOK provider id ("openai", "stability", ...) for AI delighting. Empty = algorithmic. |
| `tileable` | boolean | `true` |  |

## `ao.from_height`

**Ambient occlusion from height** · v1 · occlusion · aliases: `ao`

Horizon-based ambient occlusion ray-marched over the height field (GPU accelerated).

_preserves tiling · needs `gpu`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `height` * | in | Image | height |  |
| `ao` * | out | Image | ambient_occlusion |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `radius` | number [1.0, 128.0] | `24.0` | Search radius in pixels at 1024 px. |
| `depth` | number [1.0, 256.0] | `24.0` | Height range expressed in pixels at 1024 px (how tall the surface is). |
| `directions` | integer [4, 32] | `12` | Number of horizon directions. |
| `steps` | integer [2, 64] | `12` | Samples per direction. |
| `power` | number [0.1, 4.0] | `1.0` | Contrast exponent applied to the result. |
| `tileable` | boolean | `true` |  |

AO from height:

```sh
sigmaray ao height.png -o out/
```

Wider, softer AO:

```sh
sigmaray ao height.png --radius 64 --power 0.8 -o out/
```

## `bake.mesh`

**Bake high to low poly** · v1 · bake · aliases: `bake`

Projects a high-poly mesh onto a low-poly mesh's UVs: tangent-space normals (MikkTSpace, matching Blender, Unreal and Unity), object-space normals, ambient occlusion, bent normals, curvature, thickness, position, height, material ID and vertex colours. Rays start above the low-poly surface (front_distance) or on an optional cage with the low-poly topology, and run on the GPU when one is available.

_needs `gpu`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `low` * | in | Mesh |  | Low-poly mesh with UVs (obj, gltf, glb, ply, fbx) |
| `high` * | in | Mesh |  | High-poly mesh |
| `cage` | in | Mesh |  | Cage with the low-poly topology (optional) |
| `normal` | out | Image | normal |  |
| `object_normal` | out | Image | object_normal |  |
| `ao` | out | Image | ambient_occlusion |  |
| `bent_normal` | out | Image | bent_normal |  |
| `curvature` | out | Image | curvature |  |
| `thickness` | out | Image | thickness |  |
| `position` | out | Image | position |  |
| `height` | out | Image | height |  |
| `material_id` | out | Image | material_id |  |
| `vertex_color` | out | Image | vertex_color |  |
| `mask` | out | Image | mask |  |
| `ray_miss` | out | Image | mask |  |
| `report` * | out | Json |  | Backend, coverage, ray misses, height range and warnings |

| Param | Type | Default | Description |
|---|---|---|---|
| `maps` | array | `["normal","ao","curvature","height"]` | Maps to bake. |
| `resolution` | integer [16, 16384] | `2048` | Output width and height in pixels. |
| `supersample` | integer [1, 16] | `4` | Samples per texel for anti-aliasing: 1, 4, 9 or 16. |
| `front_distance` | number | `0.02` | How far above the low-poly surface rays start (fraction of the mesh size, or mesh units with `absolute_distances`). Ignored where a cage is given. |
| `back_distance` | number | `0.02` | How far below the low-poly surface rays continue. |
| `absolute_distances` | boolean | `false` | Interpret all distances in mesh units instead of fractions of the mesh size. |
| `normal_format` | string | `"opengl"` | Tangent-space normal convention. |
| `ao_rays` | integer [1, 1024] | `64` | Rays per texel for ambient occlusion and bent normals. |
| `ao_distance` | number | `0.1` | Occlusion search distance. |
| `ao_ground` | boolean | `false` | Treat a ground plane below the high-poly mesh as an occluder. |
| `thickness_rays` | integer [1, 1024] | `32` | Rays per texel for thickness. |
| `thickness_distance` | number | `0.2` | Thickness search distance. |
| `curvature_strength` | number [0.0, 10.0] | `1.0` | Contrast of the curvature map. |
| `dilation` | integer [0, 256] | `16` | Padding around UV islands, in pixels. |
| `id_colors` | object | `{}` | Material name to `#RRGGBB` for the material ID map (others get stable automatic colours). |

Normal, AO and curvature at 4K:

```sh
sigmaray bake --low low.fbx --high high.obj --maps normal,ao,curvature --res 4096 -o out/
```

With a cage and DirectX normals:

```sh
sigmaray bake --low low.obj --high high.obj --cage cage.obj --normal-format directx -o out/
```

## `cavity.from_height`

**Cavity from height** · v1 · occlusion · aliases: `cavity`

Small-scale cavity map (high-pass of height). 0.5 = flat, darker = recessed, brighter = raised.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `height` * | in | Image | height |  |
| `cavity` * | out | Image | cavity |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `radius` | number [0.5, 32.0] | `4.0` | Size of the features considered cavities (pixels at 1024 px). |
| `strength` | number [0.0, 10.0] | `4.0` |  |
| `tileable` | boolean | `true` |  |

## `curvature.from_height`

**Curvature from height** · v1 · occlusion · aliases: `curvature`

Mean curvature (negative Laplacian of height). Outputs a combined map (0.5 = flat) and separate convex/concave masks for edge wear and dirt.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `height` * | in | Image | height |  |
| `curvature` * | out | Image | curvature |  |
| `convex` | out | Image | mask |  |
| `concave` | out | Image | mask |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `radius` | number [0.5, 16.0] | `1.5` | Scale of the curvature features (pixels at 1024 px). |
| `strength` | number [0.0, 50.0] | `12.0` |  |
| `tileable` | boolean | `true` |  |

## `displacement.from_height`

**Displacement from height** · v1 · height · aliases: `displacement`

Produces a 32-bit float displacement map (signed, in scene units) plus mid-level/scale metadata that exporters write to a sidecar JSON file.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `height` * | in | Image | height |  |
| `displacement` * | out | Image | displacement |  |
| `metadata` | out | Json |  | { mid_level, scale } for renderer setup |

| Param | Type | Default | Description |
|---|---|---|---|
| `mid_level` | number [0.0, 1.0] | `0.5` | Height value that maps to zero displacement. |
| `scale` | number [0.0, 10.0] | `1.0` | Displacement scale in scene units for a full 0..1 height range. |
| `smooth` | number [0.0, 8.0] | `0.5` | Pre-blur to remove stair-stepping from 8-bit sources (pixels at 1024 px). |
| `tileable` | boolean | `true` |  |

## `height.from_color`

**Height from color** · v1 · height · aliases: `height`

Derives a height map from a color/albedo texture by frequency-weighted luminance analysis, optionally guided by a local AI depth model for large-scale shape.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | base_color | Color texture |
| `height` * | out | Image | height |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `ai_model` | string | `""` | Local AI depth model id (e.g. "depth-anything-v2-small"). Empty = algorithm only. |
| `ai_weight` | number [0.0, 1.0] | `0.6` | How much of the large-scale shape comes from the AI depth estimate (0..1). |
| `fine` | number [0.0, 2.0] | `0.6` | Weight of fine surface detail (pores, grain). |
| `medium` | number [0.0, 2.0] | `1.0` | Weight of medium detail (cracks, stones). |
| `large` | number [0.0, 2.0] | `0.8` | Weight of large forms. |
| `delight` | boolean | `true` | Remove baked-in lighting gradients from the color before deriving height. |
| `invert` | boolean | `false` | Invert the result (dark = high). |
| `contrast` | number [-1.0, 1.0] | `0.0` | Contrast adjustment of the final height (-1..1). |
| `blur` | number [0.0, 8.0] | `0.0` | Final smoothing in pixels at 1024 px. |
| `tileable` | boolean | `true` | Treat the texture as tileable (wrap-around filtering). |

Height from a photo:

```sh
sigmaray height brick.jpg -o out/
```

Height with AI depth:

```sh
sigmaray height brick.jpg --ai-model depth-anything-v2-small -o out/
```

## `height.from_normal`

**Height from normal** · v1 · height

Reconstructs height from a tangent-space normal map with an FFT Poisson solver.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `normal` * | in | Image | normal |  |
| `height` * | out | Image | height |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `format` | string | `"opengl"` | Convention of the input normal map. |
| `strength` | number [0.01, 10.0] | `1.0` | Height range scale before normalization. |
| `normalize` | boolean | `true` | Normalize the output to 0..1. |

Recover height:

```sh
sigmaray height.from_normal n.png -o out/
```

## `image.channel`

**Extract channel** · v1 · utility · aliases: `channel`

Extracts one channel (or luminance) as a grayscale map, e.g. to unpack ORM textures.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `image` * | out | Image |  |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `channel` | integer [-1, 3] | `-1` | Channel index (0 = R, 1 = G, 2 = B, 3 = A) or -1 for luminance. |
| `kind` | "generic" \| "base_color" \| "albedo" \| "height" \| "displacement" \| "normal" \| "object_normal" \| "bent_normal" \| "ambient_occlusion" \| "roughness" \| "metallic" \| "specular" \| "cavity" \| "curvature" \| "thickness" \| "position" \| "material_id" \| "vertex_color" \| "mask" \| "packed" \| "seam_error" \| "depth" \| "environment" | `"mask"` | Map kind assigned to the output. |

## `image.color_correct`

**Color correct** · v1 · utility · aliases: `color`

Brightness, contrast, saturation, hue and gamma adjustments in sRGB space.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | base_color |  |
| `image` * | out | Image | base_color |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `brightness` | number [-1.0, 1.0] | `0.0` |  |
| `contrast` | number [-1.0, 1.0] | `0.0` |  |
| `saturation` | number [0.0, 2.0] | `1.0` |  |
| `hue` | number [-0.5, 0.5] | `0.0` | Hue shift in turns (-0.5..0.5). |
| `gamma` | number [0.1, 4.0] | `1.0` |  |

## `image.crop`

**Crop** · v1 · utility · aliases: `crop`

Crops a region given as fractions of the image, so the same crop fits previews and images of any size. Optionally resamples the result, e.g. to a power-of-two size.

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `image` * | out | Image |  |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `x` | number [0.0, 1.0] | `0.0` | Left edge as a fraction of the image width. |
| `y` | number [0.0, 1.0] | `0.0` | Top edge as a fraction of the image height. |
| `width` | number [0.0, 1.0] | `1.0` | Width as a fraction of the image width. |
| `height` | number [0.0, 1.0] | `1.0` | Height as a fraction of the image height. |
| `output_width` | integer | `0` | Resample the crop to this width (0 = keep the cropped size, or follow the aspect from the output height). |
| `output_height` | integer | `0` | Resample the crop to this height (0 = keep the cropped size, or follow the aspect from the output width). |

Centre square, resampled to 1024 px:

```sh
sigmaray crop photo.jpg --x 0.125 --width 0.75 --output-width 1024 --output-height 1024 -o out/
```

## `image.histogram_match`

**Histogram match** · v1 · utility

Matches the per-channel value distribution of an image to a reference image (e.g. to unify textures from different photos).

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `reference` * | in | Image |  |  |
| `image` * | out | Image |  |  |

## `image.levels`

**Levels & curves** · v1 · utility · aliases: `levels`

Levels (black/white points, gamma), optional curve and invert. Works on any map.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `image` * | out | Image |  |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `in_black` | number [0.0, 1.0] | `0.0` |  |
| `in_white` | number [0.0, 1.0] | `1.0` |  |
| `gamma` | number [0.1, 10.0] | `1.0` |  |
| `out_black` | number [0.0, 1.0] | `0.0` |  |
| `out_white` | number [0.0, 1.0] | `1.0` |  |
| `curve` | array | `[]` | Optional curve control points [[x, y], ...] applied after levels. |
| `invert` | boolean | `false` |  |

## `image.resize`

**Resize** · v1 · utility · aliases: `resize`

High-quality resize (anti-aliased downscale, bicubic upscale).

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `image` * | out | Image |  |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `width` | integer | `0` | Target width (0 = keep aspect from height). |
| `height` | integer | `0` | Target height (0 = keep aspect from width). |
| `scale` | number [0.01, 16.0] | `1.0` | Uniform scale factor used when width and height are 0. |
| `tileable` | boolean | `true` |  |

## `image.upscale`

**Upscale** · v1 · utility · aliases: `upscale`

Upscales a texture with bicubic filtering or a local AI super-resolution model (Real-ESRGAN, BSD-3).

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `image` * | out | Image |  |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `factor` | number [1.0, 8.0] | `2.0` | Upscale factor. |
| `ai_model` | string | `""` | Local AI upscaler model (e.g. "realesrgan-x4plus"). Empty = bicubic. |
| `tileable` | boolean | `true` |  |

AI 4x upscale:

```sh
sigmaray upscale small.png --factor 4 --ai-model realesrgan-x4plus -o out/
```

## `metallic.from_color`

**Metallic from color** · v1 · material · aliases: `metallic`

Metallic map from a constant, a bright/desaturated heuristic, a picked base color with tolerance, or an external mask (e.g. a SAM 2 segmentation).

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | base_color |  |
| `mask` | in | Image | mask | Metal regions; overrides the heuristic |
| `metallic` * | out | Image | metallic |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `value_threshold` | number [0.0, 1.0] | `0.75` | Brightness above which low-saturation pixels may count as metal. |
| `saturation_max` | number [0.0, 1.0] | `0.25` | Maximum saturation of bare metal (raise for gold/copper). |
| `softness` | number [0.0, 0.5] | `0.08` | Width of the soft transition. |
| `constant` | number [-1.0, 1.0] | `0.0` | Constant metallic value. Set to -1 to detect metal with the brightness/saturation heuristic. |
| `color_select` | boolean | `false` | Base color pixels close to `select_color` become metal (overrides the constant and the heuristic). |
| `select_color` | string | `"#C0C0C0"` | Color of the metal regions, as #RRGGBB. |
| `tolerance` | number [0.0, 1.0] | `0.15` | Maximum RGB distance to `select_color` (0 = exact match, 1 = everything); `softness` widens the edge. |
| `invert` | boolean | `false` | Swap metal and non-metal in the result. |

## `normal.blend`

**Blend normals** · v1 · normal

Combines a base and a detail normal map with Reoriented Normal Mapping.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `base` * | in | Image | normal |  |
| `detail` * | in | Image | normal |  |
| `normal` * | out | Image | normal |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `detail_strength` | number [0.0, 2.0] | `1.0` | Strength of the detail normal. |

## `normal.convert`

**Convert normal map** · v1 · normal

Flips channels between OpenGL and DirectX conventions, rescales intensity and renormalizes.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `normal` * | in | Image | normal |  |
| `normal` * | out | Image | normal |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `flip_green` | boolean | `false` | Flip the green channel (OpenGL <-> DirectX). |
| `flip_red` | boolean | `false` | Flip the red channel. |
| `intensity` | number [0.0, 4.0] | `null` | Scale the XY tilt (1 = unchanged). |

OpenGL to DirectX:

```sh
sigmaray normal.convert n.png --flip-green -o out/
```

## `normal.from_color`

**Normal from color** · v1 · normal

Direct color-to-normal conversion: derives an intermediate height from luminance, then computes normals.

_preserves tiling · needs `gpu`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | base_color |  |
| `normal` * | out | Image | normal |  |
| `height` | out | Image | height |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `strength` | number [0.0, 20.0] | `1.0` |  |
| `fine` | number [0.0, 2.0] | `0.8` |  |
| `medium` | number [0.0, 2.0] | `1.0` |  |
| `large` | number [0.0, 2.0] | `0.5` |  |
| `format` | string | `"opengl"` |  |
| `invert` | boolean | `false` |  |
| `tileable` | boolean | `true` |  |

Normal map straight from a photo:

```sh
sigmaray normal.from_color wood.jpg -o out/
```

## `normal.from_height`

**Normal from height** · v1 · normal · aliases: `normal`

Tangent-space normal map from a height map using multi-scale Sobel/Scharr gradients (GPU accelerated).

_preserves tiling · needs `gpu`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `height` * | in | Image | height |  |
| `normal` * | out | Image | normal |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `strength` | number [0.0, 20.0] | `1.0` | Overall bump strength. |
| `fine` | number [0.0, 2.0] | `1.0` | Weight of fine detail (full resolution gradients). |
| `medium` | number [0.0, 2.0] | `0.0` | Weight of medium-scale gradients. |
| `large` | number [0.0, 2.0] | `0.0` | Weight of large-scale gradients. |
| `kernel` | "sobel" \| "scharr" \| "central" | `"sobel"` |  |
| `format` | string | `"opengl"` |  |
| `invert_height` | boolean | `false` |  |
| `tileable` | boolean | `true` |  |

OpenGL normal map:

```sh
sigmaray normal height.png -o out/
```

DirectX normal map for Unreal:

```sh
sigmaray normal height.png --format directx --strength 2 -o out/
```

## `pack.channels`

**Pack channels** · v1 · utility · aliases: `pack`

Packs grayscale maps into one texture using engine presets (Unreal ORM, glTF ORM, Godot ORM, Unity HDRP mask map, Unity URP metallic), a custom channel layout or custom r/g/b/a inputs.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `ao` | in | Image | ambient_occlusion |  |
| `roughness` | in | Image | roughness |  |
| `metallic` | in | Image | metallic |  |
| `detail_mask` | in | Image | mask |  |
| `height` | in | Image | height |  |
| `cavity` | in | Image | cavity |  |
| `curvature` | in | Image | curvature |  |
| `r` | in | Image | generic |  |
| `g` | in | Image | generic |  |
| `b` | in | Image | generic |  |
| `a` | in | Image | generic |  |
| `packed` * | out | Image | packed |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `preset` | string | `"unreal_orm"` |  |
| `fill` | number [0.0, 1.0] | `0.0` | Value used for channels whose input is missing. |
| `default_ao` | number [0.0, 1.0] | `1.0` | Default AO when no AO input is given. |
| `default_roughness` | number [0.0, 1.0] | `0.5` | Default roughness when no roughness input is given. |
| `default_metallic` | number [0.0, 1.0] | `0.0` | Default metallic when no metallic input is given. |
| `layout` | array | `[]` | With the custom preset: the R, G, B and A channels in order (1 to 4). Missing inputs fall back to the defaults above. |

Unreal ORM:

```sh
sigmaray pack --ao ao.png --roughness r.png --metallic m.png --preset unreal_orm -o out/
```

## `pbr.from_color`

**Full PBR set from color** · v1 · composite · aliases: `pbr`

Generates albedo, height, normal, AO, roughness, metallic, displacement, cavity and curvature from one color texture by chaining the registered generators (plugins that override them are used automatically).

_preserves tiling · needs `gpu`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | base_color |  |
| `albedo` * | out | Image | albedo |  |
| `height` * | out | Image | height |  |
| `normal` * | out | Image | normal |  |
| `ao` * | out | Image | ambient_occlusion |  |
| `roughness` * | out | Image | roughness |  |
| `metallic` * | out | Image | metallic |  |
| `displacement` * | out | Image | displacement |  |
| `cavity` * | out | Image | cavity |  |
| `curvature` * | out | Image | curvature |  |
| `packed` | out | Image | packed |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `delight` | boolean | `true` | Remove baked lighting to produce the albedo. |
| `ai_model` | string | `""` | Local AI depth model used for height (empty = algorithmic). |
| `normal_strength` | number [0.0, 20.0] | `1.0` |  |
| `normal_format` | string | `"opengl"` |  |
| `ao_radius` | number [1.0, 128.0] | `24.0` |  |
| `roughness` | number [0.0, 1.0] | `0.6` |  |
| `metallic` | number [-1.0, 1.0] | `0.0` | Constant metallic, or -1 to detect metal heuristically. |
| `displacement_scale` | number [0.0, 10.0] | `1.0` |  |
| `pack` | any | `null` | Also produce a channel-packed texture with this preset. |
| `tileable` | boolean | `true` |  |
| `overrides` | object | `{}` | Per-generator param overrides, keyed by generator id, e.g. {"ao.from_height": {"steps": 24}}. |

Unreal-ready material:

```sh
sigmaray pbr brick.jpg --normal-format directx --pack unreal_orm -o out/
```

With AI depth:

```sh
sigmaray pbr rock.jpg --ai-model depth-anything-v2-small -o out/
```

## `roughness.from_color`

**Roughness from color** · v1 · material · aliases: `roughness`

Estimates roughness from local brightness and saturation, optionally using a metallic mask for metal regions.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | base_color |  |
| `metallic` | in | Image | metallic | Optional metal mask |
| `roughness` * | out | Image | roughness |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `base` | number [0.0, 1.0] | `0.6` | Average roughness of the material. |
| `variation` | number [0.0, 2.0] | `0.6` | How strongly brightness variations modulate roughness. |
| `invert` | boolean | `false` | Bright areas become rougher instead of smoother. |
| `saturation_influence` | number [0.0, 1.0] | `0.2` | Saturated areas become smoother (paint, varnish). |
| `metal_roughness` | number [0.0, 1.0] | `0.3` | Roughness of metal regions when a metallic mask is connected. |
| `detail_radius` | number [0.0, 16.0] | `8.0` | Fine-detail filter radius (pixels at 1024 px). |
| `tileable` | boolean | `true` |  |

## `seamless.ai_inpaint`

**Seamless: AI seam fill** · v1 · seamless

Offsets the texture by half a tile and repaints the seam cross with a local inpainting model (LaMa), working along the seams in overlapping windows. Handles large structures that patch-based methods repeat. Connected maps are inpainted the same way, so they follow the image closely but not pixel-exactly; use seamless.patchmatch when maps must stay exactly aligned.

_preserves tiling · needs `ai-local`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `normal` | in | Image | normal | Processed with the same seams as `image` |
| `height` | in | Image | height | Processed with the same seams as `image` |
| `roughness` | in | Image | roughness | Processed with the same seams as `image` |
| `metallic` | in | Image | metallic | Processed with the same seams as `image` |
| `ao` | in | Image | ambient_occlusion | Processed with the same seams as `image` |
| `image` * | out | Image |  |  |
| `mask` | out | Image | mask | Repainted area |
| `normal` | out | Image | normal |  |
| `height` | out | Image | height |  |
| `roughness` | out | Image | roughness |  |
| `metallic` | out | Image | metallic |  |
| `ao` | out | Image | ambient_occlusion |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `model` | string | `""` | Inpainting model id. Empty = LaMa. |
| `band` | number [0.02, 0.3] | `0.08` | Width of the repainted seam band, as a fraction of the texture size. |
| `feather` | number [0.0, 32.0] | `3.0` | Soft edge between original and repainted pixels, in pixels. |

Make a photo tileable with LaMa:

```sh
sigmaray seamless.ai_inpaint photo.jpg -o out/
```

## `seamless.check`

**Tiling check** · v1 · seamless · aliases: `tiling-check`

Measures how well a texture tiles. `score` is the seam-to-interior contrast ratio: about 1 is seamless, above 2 is a visible seam. Also renders a 3x3 tiled preview and a heatmap of the seam error along the tile borders.

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `preview` * | out | Image |  | 3x3 tiled preview |
| `heatmap` * | out | Image | seam_error | Seam error along the tile borders (0 = none, 1 = strong) |
| `score` * | out | Scalar |  | Worst-axis seam ratio (1 = seamless) |
| `report` * | out | Json |  |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `preview_size` | integer [256, 8192] | `2048` | Longest side of the 3x3 preview. |

Is this texture tileable?:

```sh
sigmaray seamless.check tile.png --json
```

## `seamless.cloud`

**Seamless: cloud AI (BYOK)** · v1 · seamless

Offsets the texture by half a tile and has a cloud image model repaint the seam cross, using your own API key. Best for content no local method can continue. Only the seam band changes. Sends the image to the provider and may cost money; see `usage` for the estimate.

_preserves tiling · non-deterministic · needs `network`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `image` * | out | Image |  |  |
| `mask` | out | Image | mask | Repainted area |
| `usage` * | out | Json |  | Provider, model, number of calls and estimated cost in USD |

| Param | Type | Default | Description |
|---|---|---|---|
| `provider` | string | `""` | BYOK provider id (see `sigmaray keys list`). Required: cloud calls are never made implicitly. |
| `prompt` | string | `"Seamlessly continue the surrounding texture across the masked strips, matching its material, lighting, scale and detail. No visible seams, borders or new objects."` | Instruction for the model. |
| `model` | string | `""` | Provider model. Empty = the provider's default. |
| `band` | number [0.02, 0.3] | `0.1` | Width of the repainted seam band, as a fraction of the texture size. |
| `max_size` | integer [256, 4096] | `1536` | Longest side sent to the provider; larger textures are repainted at this size and only the seam band is upscaled back. |

Tile a photo with OpenAI:

```sh
sigmaray seamless.cloud photo.jpg --provider openai -o out/
```

## `seamless.histogram`

**Seamless: histogram-preserving blend** · v1 · seamless

Edge blend in a Gaussianised space with variance-preserving weights (Heitz & Neyret 2018). Keeps contrast and grain in the blended area, ideal for stochastic textures such as sand, grass, concrete or noise.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `normal` | in | Image | normal | Processed with the same seams as `image` |
| `height` | in | Image | height | Processed with the same seams as `image` |
| `roughness` | in | Image | roughness | Processed with the same seams as `image` |
| `metallic` | in | Image | metallic | Processed with the same seams as `image` |
| `ao` | in | Image | ambient_occlusion | Processed with the same seams as `image` |
| `image` * | out | Image |  |  |
| `normal` | out | Image | normal |  |
| `height` | out | Image | height |  |
| `roughness` | out | Image | roughness |  |
| `metallic` | out | Image | metallic |  |
| `ao` | out | Image | ambient_occlusion |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `blend` | number [0.02, 0.33] | `0.15` | Width of the cross-fade between the texture's opposite edges (fraction of the tile). |
| `keep_size` | boolean | `true` | Resample the tile back to the input size (the overlap makes it slightly smaller). |

Tile a gravel photo without losing contrast:

```sh
sigmaray seamless.histogram gravel.jpg -o out/
```

## `seamless.make`

**Make seamless** · v1 · seamless · aliases: `seamless`

Makes a texture (and its other maps) tile seamlessly with the chosen method. AI methods: seamless.ai_inpaint (local LaMa) and seamless.cloud (BYOK).

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `normal` | in | Image | normal | Processed with the same seams as `image` |
| `height` | in | Image | height | Processed with the same seams as `image` |
| `roughness` | in | Image | roughness | Processed with the same seams as `image` |
| `metallic` | in | Image | metallic | Processed with the same seams as `image` |
| `ao` | in | Image | ambient_occlusion | Processed with the same seams as `image` |
| `image` * | out | Image |  |  |
| `normal` | out | Image | normal |  |
| `height` | out | Image | height |  |
| `roughness` | out | Image | roughness |  |
| `metallic` | out | Image | metallic |  |
| `ao` | out | Image | ambient_occlusion |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `method` | string | `"quilt"` |  |
| `overlap` | number [0.02, 0.33] | `0.15` | Edge overlap for `quilt`, `offset_blend` and `histogram` (fraction of the tile). |
| `band` | number [0.02, 0.4] | `0.06` | Seam band for `patchmatch`. |

Make a photo tileable:

```sh
sigmaray seamless photo.jpg -o out/
```

Keep a whole material aligned:

```sh
sigmaray seamless albedo.png --normal n.png --roughness r.png --method patchmatch -o out/
```

## `seamless.offset_blend`

**Seamless: edge blend** · v1 · seamless

Makes a texture tile by cross-fading its opposite edges into each other. Fast and robust; may ghost on strongly structured textures (use seamless.quilt there).

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `normal` | in | Image | normal | Processed with the same seams as `image` |
| `height` | in | Image | height | Processed with the same seams as `image` |
| `roughness` | in | Image | roughness | Processed with the same seams as `image` |
| `metallic` | in | Image | metallic | Processed with the same seams as `image` |
| `ao` | in | Image | ambient_occlusion | Processed with the same seams as `image` |
| `image` * | out | Image |  |  |
| `normal` | out | Image | normal |  |
| `height` | out | Image | height |  |
| `roughness` | out | Image | roughness |  |
| `metallic` | out | Image | metallic |  |
| `ao` | out | Image | ambient_occlusion |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `blend` | number [0.02, 0.33] | `0.15` | Width of the cross-fade between the texture's opposite edges (fraction of the tile). |
| `keep_size` | boolean | `true` | Resample the tile back to the input size (the overlap makes it slightly smaller). |

Make a photo tileable:

```sh
sigmaray seamless.offset_blend photo.png -o out/
```

## `seamless.patchmatch`

**Seamless: PatchMatch seam fill** · v1 · seamless

Offsets the texture by half a tile and re-synthesises the seam cross from patches of the texture itself (PatchMatch). Every map copies the same source pixels, so material sets stay perfectly aligned.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `normal` | in | Image | normal | Processed with the same seams as `image` |
| `height` | in | Image | height | Processed with the same seams as `image` |
| `roughness` | in | Image | roughness | Processed with the same seams as `image` |
| `metallic` | in | Image | metallic | Processed with the same seams as `image` |
| `ao` | in | Image | ambient_occlusion | Processed with the same seams as `image` |
| `image` * | out | Image |  |  |
| `mask` | out | Image | mask | Re-synthesised area |
| `normal` | out | Image | normal |  |
| `height` | out | Image | height |  |
| `roughness` | out | Image | roughness |  |
| `metallic` | out | Image | metallic |  |
| `ao` | out | Image | ambient_occlusion |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `band` | number [0.02, 0.4] | `0.06` | Width of the re-synthesised seam band (fraction of the tile). |
| `iterations` | integer [1, 10] | `4` | Search/vote iterations per pyramid level. |
| `recenter` | boolean | `true` | Shift the result back so the original centre stays in the centre. |

Fill the seams of a full material:

```sh
sigmaray seamless.patchmatch albedo.png --normal normal.png --height height.png -o out/
```

## `seamless.quilt`

**Seamless: quilting cut** · v1 · seamless

Joins the texture's opposite edges along minimum-error boundary cuts (Efros & Freeman image quilting). No ghosting; best for structured textures such as bricks, tiles, planks or rock.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image |  |  |
| `normal` | in | Image | normal | Processed with the same seams as `image` |
| `height` | in | Image | height | Processed with the same seams as `image` |
| `roughness` | in | Image | roughness | Processed with the same seams as `image` |
| `metallic` | in | Image | metallic | Processed with the same seams as `image` |
| `ao` | in | Image | ambient_occlusion | Processed with the same seams as `image` |
| `image` * | out | Image |  |  |
| `normal` | out | Image | normal |  |
| `height` | out | Image | height |  |
| `roughness` | out | Image | roughness |  |
| `metallic` | out | Image | metallic |  |
| `ao` | out | Image | ambient_occlusion |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `overlap` | number [0.02, 0.33] | `0.15` | Width of the band in which the cut is searched (fraction of the tile). |
| `feather` | number [0.0, 32.0] | `2.0` | Soft edge along the cuts, in pixels. |
| `keep_size` | boolean | `true` | Resample the tile back to the input size (the overlap makes it slightly smaller). |

Tile a brick wall along its mortar lines:

```sh
sigmaray seamless.quilt bricks.jpg -o out/
```

## `sky.check`

**Sky: seam check** · v1 · sky · aliases: `sky-check`

Measures how seamless a sky map is. `score` is the seam-to-interior contrast ratio of the 360 degree seam (equirect) or the worst cube edge: about 1 is seamless, above 2 is visible. The report also rates the poles (0 = clean, above 0.15 = pinched or smeared).

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | environment |  |
| `heatmap` * | out | Image | seam_error | Seam and pole error (0 = none, 1 = strong) |
| `score` * | out | Scalar |  | Seam ratio (1 = seamless) |
| `report` * | out | Json |  |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `projection` | string | `"auto"` | Projection of `image`. |
| `layout` | string | `"auto"` | Cube layout of `image` when it is a cube map. |

Is this panorama seamless?:

```sh
sigmaray sky.check pano.hdr --json
```

## `sky.cloud`

**Sky: cloud AI (BYOK)** · v1 · sky

Paints a full 360 degree sky around a photo, or repairs a panorama, with a cloud image model using your own API key. The sphere is completed one overlapping perspective view at a time (a horizon ring, then zenith and nadir), each view one provider call within `max_calls`. Known pixels are kept exactly; see `usage` for the cost estimate.

_non-deterministic · needs `network`_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | environment | Photo or equirect panorama |
| `mask` | in | Image | mask | Panorama: white = paint (same size as image) |
| `image` * | out | Image | environment | Equirect panorama (2:1) |
| `mask` * | out | Image | mask | Painted area |
| `usage` * | out | Json |  | Provider, model, number of calls and estimated cost in USD |

| Param | Type | Default | Description |
|---|---|---|---|
| `provider` | string | `""` | BYOK provider id (see `sigmaray keys list`). Required: cloud calls are never made implicitly. |
| `prompt` | string | `"Fill the masked area so it continues the picture seamlessly: same place, sky, lighting, weather and camera style, with a consistent horizon and perspective. No text, borders or people."` | Instruction for every view. Describing the scene helps. |
| `model` | string | `""` | Provider model. Empty = the provider's default. |
| `source` | string | `"auto"` | What `image` is. |
| `fov` | number [10.0, 170.0] | `70.0` | Photo: horizontal field of view in degrees. |
| `pitch` | number [-60.0, 60.0] | `0.0` | Photo: camera tilt in degrees, positive when looking up. |
| `yaw` | number [-180.0, 180.0] | `0.0` | Photo: where the photo lands, in degrees around from the panorama centre. |
| `repair` | number [1.0, 45.0] | `6.0` | Panorama without a mask: half-width of the repainted seam band and radius of the pole caps, in degrees. |
| `width` | integer [0, 16384] | `0` | Output width in pixels (the height is half). 0 = automatic. |
| `view_size` | integer [256, 2048] | `1024` | Size of each request in pixels. |
| `view_fov` | number [60.0, 120.0] | `90.0` | Field of view of each request in degrees. |
| `max_calls` | integer [1, 32] | `12` | Most provider calls this run may make; it fails before the first call if it would need more. |

Paint a sky panorama around a photo:

```sh
sigmaray sky.cloud beach.jpg --provider openai --fov 75 -o out/
```

Repair the seam and poles of a panorama:

```sh
sigmaray sky.cloud pano.jpg --provider stability --source panorama -o out/
```

## `sky.convert`

**Sky: convert projection** · v1 · sky

Reprojects a sky or environment map between equirectangular (2:1), cube map (cross, strip or 3x2 grid, or six separate faces), mirror ball and angular map. Values are resampled in their own colour space, so HDR maps stay HDR.

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` | in | Image | environment | Sky map in any supported projection |
| `px` | in | Image | environment | +X face (right) |
| `nx` | in | Image | environment | -X face (left) |
| `py` | in | Image | environment | +Y face (up) |
| `ny` | in | Image | environment | -Y face (down) |
| `pz` | in | Image | environment | +Z face (front) |
| `nz` | in | Image | environment | -Z face (back) |
| `image` * | out | Image | environment |  |
| `mask` | out | Image | mask | Areas the source does not cover (mirror ball blind spot, missing faces) |
| `px` | out | Image | environment | +X face (right) |
| `nx` | out | Image | environment | -X face (left) |
| `py` | out | Image | environment | +Y face (up) |
| `ny` | out | Image | environment | -Y face (down) |
| `pz` | out | Image | environment | +Z face (front) |
| `nz` | out | Image | environment | -Z face (back) |

| Param | Type | Default | Description |
|---|---|---|---|
| `from` | string | `"auto"` | Projection of `image`. Separate face inputs are always read as a cube map. |
| `input_layout` | string | `"auto"` | Cube layout of `image` when it is a cube map. |
| `to` | string | `"equirect"` | Output projection. |
| `layout` | string | `"horizontal_cross"` | Layout of the cube map image when `to` is `cube`. The faces are also returned separately. |
| `size` | integer [0, 16384] | `0` | Output size in pixels: equirect width, cube face size or disc diameter. 0 = keep the input's detail. |
| `yaw` | number [-180.0, 180.0] | `0.0` | Turn the sky around the vertical axis, in degrees. Positive values bring what was on the right to the centre. |
| `supersample` | integer [0, 8] | `0` | Sub-samples per pixel and axis. 0 = automatic (more when the output is smaller than the input). |
| `blind_spot` | number [0.0, 90.0] | `20.0` | Mirror ball input: directions within this many degrees of the blind spot behind the ball are marked in `mask`. |

Equirect HDRI to a cube cross:

```sh
sigmaray sky.convert sky.hdr --to cube -o out/
```

Mirror ball photo to a 4K panorama:

```sh
sigmaray sky.convert ball.jpg --from mirror_ball --size 4096 -o out/
```

Six faces to an equirect:

```sh
sigmaray sky.convert --px px.png --nx nx.png --py py.png --ny ny.png --pz pz.png --nz nz.png -o out/
```

## `sky.from_photo`

**Sky: from photo** · v1 · sky

Turns an ordinary photo into a seamless 360 degree equirect sky without AI: the photo is placed around the horizon, the rest of the ring is synthesised from its own patches (or mirrored), and the top and bottom fade into smooth, pinch-free poles. For painted completions use sky.cloud.

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | base_color | Photo |
| `image` * | out | Image | environment | Equirect panorama (2:1) |
| `mask` * | out | Image | mask | Area not taken from the photo |

| Param | Type | Default | Description |
|---|---|---|---|
| `method` | string | `"synthesize"` | How the part of the sphere outside the photo is made. |
| `fov` | number [10.0, 270.0] | `70.0` | Horizontal field of view of the photo in degrees (a phone's main camera is about 70). |
| `pitch` | number [-60.0, 60.0] | `0.0` | Camera tilt in degrees; positive when the photo looks up. |
| `yaw` | number [-180.0, 180.0] | `0.0` | Where the photo lands, in degrees around from the panorama centre. |
| `extend` | number [0.0, 1.0] | `0.35` | How far the photo is continued above and below before fading out, as a fraction of its height. |
| `width` | integer [0, 16384] | `0` | Output width in pixels (the height is half). 0 = match the photo's detail. |

Sky panorama from a landscape photo:

```sh
sigmaray sky.from_photo landscape.jpg --fov 75 -o out/
```

## `sky.make`

**Make sky** · v1 · sky · aliases: `sky`

One step from any input to a seamless sky: photos are extended to a full sphere (sky.from_photo), projected maps are repaired (sky.seamless; mirror ball blind spots are filled) and the result is written as equirect, cube map, mirror ball or angular map. Generative completion: sky.cloud (BYOK).

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | environment | Photo or sky map |
| `image` * | out | Image | environment |  |
| `mask` * | out | Image | mask | Synthesised or repaired area |
| `px` | out | Image | environment | +X face (right) |
| `nx` | out | Image | environment | -X face (left) |
| `py` | out | Image | environment | +Y face (up) |
| `ny` | out | Image | environment | -Y face (down) |
| `pz` | out | Image | environment | +Z face (front) |
| `nz` | out | Image | environment | -Z face (back) |

| Param | Type | Default | Description |
|---|---|---|---|
| `input` | string | `"auto"` | What `image` is. |
| `method` | string | `"synthesize"` | Photo input: how the rest of the sphere is made. |
| `fov` | number [10.0, 270.0] | `70.0` | Photo input: horizontal field of view in degrees. |
| `pitch` | number [-60.0, 60.0] | `0.0` | Photo input: camera tilt in degrees, positive when looking up. |
| `repair` | boolean | `true` | Projected input: repair the seam and poles and fill blind spots or missing faces. |
| `to` | string | `"equirect"` | Output projection. |
| `layout` | string | `"horizontal_cross"` | Layout of the cube map image when `to` is `cube`. |
| `size` | integer [0, 16384] | `0` | Output size: equirect width, cube face size or disc diameter. 0 = automatic. |
| `yaw` | number [-180.0, 180.0] | `0.0` | Turn the result around the vertical axis, in degrees. |

Photo to a seamless equirect:

```sh
sigmaray sky photo.jpg -o out/
```

Repair a panorama and write a cube cross:

```sh
sigmaray sky pano.hdr --to cube -o out/
```

Mirror ball to a panorama:

```sh
sigmaray sky ball.jpg --input mirror_ball -o out/
```

## `sky.seamless`

**Sky: repair seams and poles** · v1 · sky · aliases: `sky-seamless`

Makes an equirect or cube map sky seamless: blends or re-synthesises the 360 degree seam (or the twelve cube edges), cleans pinched or smeared poles, and fills the white area of an optional mask (mirror ball blind spot, tripod, missing faces).

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | environment | Equirect (2:1) or cube map layout |
| `mask` | in | Image | mask | White = fill (same size as image) |
| `image` * | out | Image | environment |  |
| `mask` * | out | Image | mask | Changed area |

| Param | Type | Default | Description |
|---|---|---|---|
| `projection` | string | `"auto"` | Projection of `image`. |
| `layout` | string | `"auto"` | Cube layout of `image` when it is a cube map. |
| `seam` | string | `"blend"` | How the 360 degree seam (equirect) or the face edges (cube map) are made continuous. |
| `band` | number [0.005, 0.25] | `0.03` | Width of the repaired seam band: fraction of the panorama width, or of a cube face. |
| `poles` | string | `"smooth"` | How the poles of an equirect are cleaned up. Cube maps have no poles. |
| `pole_size` | number [1.0, 45.0] | `6.0` | Radius of each pole cap in degrees. |
| `holes` | string | `"patchmatch"` | How the white area of `mask` is filled (blind spots, missing faces, tripods). |

Fix the seam and poles of a stitched panorama:

```sh
sigmaray sky.seamless pano.hdr -o out/
```

Remove a tripod at the nadir:

```sh
sigmaray sky.seamless pano.jpg --poles patchmatch --pole-size 15 -o out/
```

## `specular.from_color`

**Specular (F0) from color** · v1 · material · aliases: `specular`

Specular/glossiness-workflow F0 color: dielectric F0 for non-metals, albedo for metals.

_preserves tiling_

| Port | Direction | Type | Kind | Description |
|---|---|---|---|---|
| `image` * | in | Image | base_color |  |
| `metallic` | in | Image | metallic |  |
| `specular` * | out | Image | specular |  |

| Param | Type | Default | Description |
|---|---|---|---|
| `dielectric_f0` | number [0.0, 0.16] | `0.04` | F0 reflectance of dielectrics (0.04 = 4%, typical for most non-metals). |

