# Seamless textures

```sh
sigmaray tiling-check rock.jpg                      # how badly does it tile?
sigmaray seamless rock.jpg -o tiled/                # tiled/rock_image.png
sigmaray seamless rock.jpg --normal rock_n.png --height rock_h.png -o tiled/   # keep maps in sync
```

## Measuring

`seamless.check` (alias `tiling-check`) compares the colour jump across the tile borders with the
typical difference between neighbouring pixels inside the image. Its `score` is that ratio for the
worse axis:

| Score | Meaning |
|---|---|
| about 1 | Seamless; the border looks like any other part of the image |
| 1.5 to 2 | A faint seam, visible on smooth materials or up close |
| above 2 | A visible seam |

It also writes a 3×3 tiled preview and a heatmap of the seam error along the borders. The
desktop app shows the score next to **Make tileable** and the heatmap in the Tile view.

## Engines

`seamless.make` picks one with `--method`; each is also its own op.

| Method | Op | Good for |
|---|---|---|
| `quilt` (default) | `seamless.quilt` | Most photos. Cuts the overlap along the path of least difference, so the seam follows natural edges |
| `patchmatch` | `seamless.patchmatch` | Strong structure such as bricks or tiles. Rebuilds a band around the seam from matching patches elsewhere in the image |
| `histogram` | `seamless.histogram` | Stochastic textures (sand, gravel, noise). Blends while preserving contrast, so the overlap doesn't go flat |
| `offset_blend` | `seamless.offset_blend` | The classic half-offset cross-fade; fastest, softest |
| | `seamless.ai_inpaint` | Local AI (LaMa) repaints the seam cross. Needs the `lama` model |
| | `seamless.cloud` | A cloud image model with your own key ([BYOK](byok.md)) |

`--overlap` (quilt, histogram, offset blend) and `--band` (PatchMatch) set how much of the tile
is rebuilt; larger values hide stronger seams but change more of the image.

## Keeping a material consistent

Pass the other maps of the same material (`--normal`, `--height`, `--roughness`, `--metallic`,
`--ao`) and the engine applies the same cut or patch layout to each. Quilting, blending and
PatchMatch keep the maps exactly aligned; the AI fill repaints each map separately, so they follow
the colour closely but not pixel for pixel. When you only have the colour map, make it tileable
first and derive the other maps from the result, which is what the desktop app's
**Make tileable** does.

## What changes

The offset-based engines (PatchMatch, LaMa, cloud) shift the texture by half a tile so the old
borders meet in a cross through the middle, then rebuild only a band along that cross. The
overlap-based engines (quilting, histogram, edge blend) rebuild a band along the borders in place.
Outside that band the pixels are the originals; the AI engines composite the model's result back
into the band only.
