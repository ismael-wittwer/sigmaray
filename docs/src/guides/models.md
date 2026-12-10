# Local AI models

Sigmaray works without any AI model. Models add three things, all running locally through ONNX
Runtime:

| Task | Used by | Models |
|---|---|---|
| Depth | `ai.depth`, and `height.from_color` with `--ai-model` | Depth Anything V2 / V1 / 3, MiDaS, DPT, MoGe-2 |
| Inpainting | `seamless.ai_inpaint`, `ai.inpaint` | LaMa |
| Upscaling | `ai.upscale` | Swin2SR, Real-ESRGAN |

Every model in the catalog is open source with a licence that allows commercial use; the
[model reference](../reference/models.md) lists each one with its licence, source and size.

```sh
sigmaray models list                         # what's available and installed
sigmaray models install depth-anything-v2-small
sigmaray models verify                       # re-check SHA-256 of installed files
sigmaray models import moge-2-vits-normal moge.onnx   # a file you exported yourself
sigmaray models dir                          # where they live (SIGMARAY_MODEL_DIR)
```

Downloads are checked against the SHA-256 in the catalog. Nothing downloads without being asked:
an op that needs a missing model fails with exit code 7 and the install command, unless
`SIGMARAY_AUTO_DOWNLOAD=1` is set. Some models have no ready-made ONNX file; their catalog entry
carries the export command (the scripts are in `tools/model-export/`), and `models import`
installs the result.

## AI-guided height

Photos rarely contain true depth. `height.from_color` builds height from frequency bands of the
image (fine, medium and large detail) and can mix in a depth model's estimate for large-scale
shape:

```sh
sigmaray height rock.jpg --ai-model depth-anything-v2-small --ai-weight 0.6 -o maps/
```

The model supplies the overall form and the algorithm keeps the fine detail and tiling.

## Execution providers

The CPU provider always works. Builds with `--features directml` (Windows), `cuda` (NVIDIA) or
`coreml` (macOS) use the GPU; `SIGMARAY_EP` picks one explicitly. `sigmaray info` shows which
provider is active.
