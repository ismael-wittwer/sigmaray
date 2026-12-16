# Cloud AI with your own key (BYOK)

Everything in Sigmaray runs locally by default. These ops can call a cloud image model instead,
using an API key you provide:

| Op | What it does | Calls per run |
|---|---|---|
| `seamless.cloud` | Offsets the texture by half a tile and has the model repaint the seam cross | 1 |
| `ai.cloud_inpaint` | Repaints the white area of a mask | 1 |
| `sky.cloud` | Paints a full 360° sky around a photo, or repairs a panorama's seam and poles, one perspective view at a time ([Skies](sky.md)) | up to `max_calls` (default 12) |
| `albedo.delight` | With `provider` set, the model removes baked lighting instead of the algorithmic pass | 1 |

Cloud calls only happen when you name a provider (`--provider openai`); no op picks one for you.
The image is sent to that provider and the call may cost money. Ops that can make more than one
call take `max_calls` and stop before the first call when the work would need more, so a run never
costs more than `max_calls` times the provider's price. Runs report a `usage` output with the
provider, model, number of calls and an estimated cost in USD. Pixels outside the mask (or seam
band) are always restored from the original, whatever the model returns.

All of these ops go through one shared connection in the generator SDK (`CloudCall` in
`sigmaray-sdk`), which enforces the explicit provider, the call budget, progress, cancellation and
the `usage` report. [Plugins](../extending.md) that send pixels to a provider should use it too.

## In the desktop app

Any cloud step, whether in a material (**Make tileable** with **Cloud AI**, or the albedo with a
provider set), a node graph or the Sky workspace, is left out of the live previews. The maps and
nodes that don't depend on it keep updating; the ones that do wait until you press **Run with
cloud steps** (in the graph, **Run N cloud nodes**). Before anything is sent, a dialog lists each cloud
step with its provider and the most calls it can make, and the estimated total cost. Exporting and
batch runs ask the same way. A step without a provider asks you to choose one instead of running.

## Providers

| Id | Service | Default model | ~USD per image |
|---|---|---|---|
| `openai` | OpenAI Images | `gpt-image-1` | 0.07 |
| `stability` | Stability AI inpaint | `stable-image-inpaint` | 0.03 |
| `fal` | fal.ai | `fal-ai/flux-pro/v1/fill` | 0.05 |
| `replicate` | Replicate | `black-forest-labs/flux-fill-pro` | 0.05 |
| `gemini` | Google Gemini | `gemini-2.5-flash-image` | 0.04 |

Costs are rough estimates for the default model; the provider's pricing page is authoritative.
Pass `--model` to use another model of the same provider (any fal or Replicate model with image,
mask and prompt inputs works).

## Keys

```sh
sigmaray keys list                      # providers, key source, masked key, estimated cost
sigmaray keys set openai                # paste the key (or pipe it: `echo $KEY | sigmaray keys set openai`)
sigmaray keys remove openai
```

Keys are stored in the OS keychain (Windows Credential Manager, macOS Keychain, Secret Service on
Linux) under the service `dev.sigmaray`. The environment variable `SIGMARAY_<PROVIDER>_API_KEY`
(for example `SIGMARAY_OPENAI_API_KEY`) takes precedence, which suits CI and agents. Keys are
never written to recipes, logs, caches or error messages.

`SIGMARAY_<PROVIDER>_BASE_URL` points a built-in provider at a proxy or compatible endpoint.

## Adding a provider without code

Any HTTP image-edit endpoint can be added with a TOML manifest in the folder printed by
`sigmaray keys dir` (`<config>/providers/<id>.toml`):

```toml
id = "my-inpaint"
name = "My inpaint proxy"
url = "https://example.com/v1/{model}/inpaint"
default_model = "fill-v2"
estimated_cost_usd = 0.02

[auth]                 # sent as `<header>: <prefix><key>`
header = "Authorization"
prefix = "Bearer "

[request]
format = "multipart"   # or "json"
[request.fields]       # dotted names nest in JSON bodies
image = "{image}"
mask = "{mask}"
prompt = "{prompt}"
"options.steps" = 30

[request.headers]
Accept = "application/json"

[response]
kind = "json"          # or "image" for a raw image body
pointer = "/images/0/url"
```

Placeholders:

| Placeholder | Value |
|---|---|
| `{image}`, `{mask}` | PNG file part (multipart) or data URI (JSON) |
| `{image_base64}`, `{mask_base64}` | Base64 PNG |
| `{image_data_uri}`, `{mask_data_uri}` | `data:image/png;base64,...` |
| `{prompt}`, `{model}` | Prompt and model (also usable in `url`) |

Masks are white where the image is repainted. Fields that use the mask are left out when no mask
is sent. The response pointer may lead to an `https://` URL, a data URI or plain base64. URLs
must use `https://`; plain `http://` is accepted for `localhost` only. The key is set like any
other: `sigmaray keys set my-inpaint`.

## Local alternative

`seamless.ai_inpaint` repaints the seam cross with LaMa on your machine (`sigmaray models install
lama`): no key, no upload, no cost. It works along the seams in overlapping 512-pixel windows, so
large textures take a few seconds per window on a CPU.
