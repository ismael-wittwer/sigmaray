# Skies and environment maps

```sh
sigmaray sky pano.hdr --to cube -o out/                  # repair a panorama, write a cube cross
sigmaray sky landscape.jpg --fov 75 -o out/             # a photo extended to a full 360° sky
sigmaray sky ball.jpg --input mirror_ball -o out/        # mirror ball to a panorama, blind spot filled
sigmaray sky.convert sky.hdr --to mirror_ball --size 1024 -o out/
sigmaray sky.check pano.hdr --json                       # is it seamless?
```

Sigmaray reads and writes four projections and converts between any of them:

| Projection | Image | Notes |
|---|---|---|
| `equirect` | 2:1 latitude-longitude panorama | The usual HDRI format |
| `cube` | Six square faces as a horizontal cross (4:3), vertical cross (3:4), strip (6:1), vertical strip (1:6) or 3×2 grid, or six separate files | Faces in the order +X, −X, +Y, −Y, +Z, −Z (`px` .. `nz`) |
| `mirror_ball` | Square photo of a chrome ball | Sees almost the whole sphere; the area right behind the ball is a blind spot |
| `angular` | Square angular (light probe) map | Distance from the centre is proportional to the angle from the front |

HDR values survive every step: EXR and Radiance `.hdr` inputs stay linear floats, and `.exr` or
`.hdr` outputs keep values above 1 (the sun). PNG outputs are clipped to 0..1.

## Ops

| Op | Does |
|---|---|
| `sky.make` (alias `sky`) | Any input to a seamless sky in one step: photos are extended, projected maps are repaired, and the result is written in the projection you pick |
| `sky.convert` | Reprojects between the four projections; also reads or writes six separate face images |
| `sky.seamless` (alias `sky-seamless`) | Repairs an equirect or cube map: the 360° seam, pinched or smeared poles, cube face edges, and holes given by a mask |
| `sky.check` (alias `sky-check`) | Measures the seam and the poles, with a heatmap |
| `sky.from_photo` | Wraps a regular photo around the horizon and fills the rest of the sphere algorithmically |
| `sky.cloud` | The same with a cloud image model and your own key: paints the rest of the sphere around a photo, or repairs a panorama ([BYOK](byok.md)) |

Every op reports a `mask` where it applies: white where pixels were synthesised, repaired or have
no source data (a mirror ball's blind spot, missing cube faces).

## Converting

`sky.convert --from` says what the input is. `auto` (the default) reads a 2:1 image as an
equirect, a cube layout's aspect ratio as a cube map, and other square images as a mirror ball;
name `angular` explicitly. Separate faces go to `--px` .. `--nz`, and a cube output also writes
each face as its own output next to the assembled layout.

- `--size` is the equirect width, the cube face size or the disc diameter. `0` keeps the input's
  detail (for example a 1024 px cube face becomes a 4096 px wide equirect).
- `--yaw` turns the sky around the vertical axis; positive values bring what was on the right to
  the front.
- Downscaling supersamples automatically; `--supersample` sets it by hand.
- Mirror ball input: `--blind-spot` (degrees, default 20) is how much of the area behind the ball
  is marked in `mask`, since the ball's rim stretches it beyond use. Pass that mask to
  `sky.seamless` to fill it.

Orientation follows the usual conventions, so maps open the right way round in engines and DCC
tools: the centre of an equirect looks forward (+Z), its top row is straight up (+Y), and cube faces
use the OpenGL / DDS orientation.

## Repairing

`sky.seamless` fixes what stitching and projection leave behind:

| Setting | Values |
|---|---|
| `seam` | `blend` (default) evens out the step across the 360° seam over `band` (a fraction of the width); `patchmatch` rebuilds the band from matching patches (equirects; cube maps always blend); `none` |
| `poles` | `smooth` (default) replaces the zenith and nadir caps of `pole_size` degrees with a smooth fill seen straight down, which removes pinching and swirls; `patchmatch` fills them with texture, which also removes a tripod; `none` |
| `holes` | How masked areas are filled: `patchmatch` (default) or `smooth` |

Cube maps are repaired face edge by face edge, so each face pair meets exactly. The blend only
moves colour near the seam; everything outside the band and the caps is unchanged.

`sky.check` reports `score`, the colour jump across the seam relative to the image's own detail
(about 1 is seamless, above 2 is visible), and for equirects `pole_top` and `pole_bottom` (0 is
clean, above 0.15 means a pinched or smeared pole). For cube maps the score is the worst face edge.

## From a photo

A regular photo covers only part of the sphere. Give its horizontal field of view (`--fov`, about
65° to 75° for a phone's main camera) and, if the camera was tilted, `--pitch`.

- **Algorithmic** (`sky.from_photo`, or `sky` with photo input). The photo is projected onto the
  sphere and its strip is continued around the horizon: `synthesize` (default) grows new texture
  from the photo with PatchMatch, `mirror` repeats it mirrored so it wraps without a seam. Above
  and below the strip the sky fades into the photo's average top and bottom colours. This suits
  overcast skies, clouds and distant landscapes; it can't invent what the photo doesn't show.
- **Generative** (`sky.cloud --provider ...`). The photo is placed exactly where it belongs and the
  rest of the sphere is painted one overlapping perspective view at a time: a ring of views around
  the horizon, then straight up and straight down. Each view is one provider call; views with
  nothing left to paint are skipped, and the run stops before the first call if it would need more
  than `max_calls` (default 12). The photo's pixels are kept exactly.

`sky.cloud --source panorama` repairs an existing panorama the same way: it repaints the seam and
both poles (`repair`, in degrees) and any area white in `mask`. HDR panoramas are scaled down to the
provider's 0..1 range for the call and back afterwards, so pixels it doesn't repaint keep their
original values.

## In the desktop app

The **Sky** workspace takes the same steps as `sky.make`, each one adjustable:

1. **Source**: drop a panorama, cube map, mirror ball or photo. Its type is detected from the
   aspect ratio; change **Source is** if it's a mirror ball, an angular map or a square photo.
2. **Build the panorama** (photos only): **Algorithmic** or **Cloud AI**.
3. **Repair seams and poles**: **Algorithmic** or **Cloud AI**. On by default for photos and mirror
   balls, off for finished panoramas and cube maps.
4. **Output**: projection, cube layout, size and yaw. **Format** picks EXR, HDR or PNG, and cube
   maps can also be written as six face files.

The 3D view surrounds the scene with the sky and lights a chrome or matte ball with it, so you can
judge how it lights a scene; the 2D view shows the selected step, and Tile repeats it to check the
360° seam. Cloud steps never run on their own: previews leave them out until you press **Run with
cloud steps**, which shows the providers and the most it can cost first.
