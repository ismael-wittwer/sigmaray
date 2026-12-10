//! AI seam filling: local LaMa (`seamless.ai_inpaint`) and BYOK cloud models (`seamless.cloud`,
//! `ai.cloud_inpaint`).
//!
//! Both seamless methods offset the texture by half a tile, so the seams form a cross in the
//! middle, repaint that cross and offset back.

use sigmaray_core::imgproc::{Filter, resize};
use sigmaray_core::{ColorSpace, Wrap};
use sigmaray_ops::seamless::{collect_maps, cross_mask, finish, shift, with_map_ports};
use sigmaray_sdk::prelude::*;
use sigmaray_sdk::{ImageEditRequest, ProviderInfo};

use crate::generators::{blend_into, default_inpaint_model, lama_fill};

fn mask_image(w: u32, h: u32, band: f32) -> Image {
    let m = cross_mask(w, h, band);
    let mut img = Image::from_fn_gray(w, h, |x, y| if m[(y * w + x) as usize] { 1.0 } else { 0.0 });
    img.kind = MapKind::Mask;
    img
}

fn wrapped_crop(img: &Image, x0: i64, y0: i64, s: u32) -> Image {
    let mut out = Image::from_fn(s, s, img.channels(), |x, y, px| {
        for (c, v) in px.iter_mut().enumerate() {
            *v = img.fetch(x0 + x as i64, y0 + y as i64, c, Wrap::Repeat);
        }
    });
    out.color_space = img.color_space;
    out.kind = img.kind;
    out
}

fn wrapped_paste(dst: &mut Image, src: &Image, x0: i64, y0: i64) {
    let (w, h) = dst.dims();
    for y in 0..src.height() {
        for x in 0..src.width() {
            let tx = (x0 + x as i64).rem_euclid(w as i64) as u32;
            let ty = (y0 + y as i64).rem_euclid(h as i64) as u32;
            dst.pixel_mut(tx, ty).copy_from_slice(src.pixel(x, y));
        }
    }
}

/// Window centres along a wrapped line of length `len`, starting at `start`.
fn centres(start: u32, len: u32, stride: u32) -> Vec<i64> {
    let n = len.div_ceil(stride.max(1)).max(1);
    (0..n).map(|i| start as i64 + (i as i64 * len as i64) / n as i64).collect()
}

fn provider_param_error(ctx: &RunContext) -> Error {
    let list: Vec<String> = ctx.providers().list_providers().iter().map(|p| format!("{}{}", p.id, if p.has_key { " (key set)" } else { "" })).collect();
    if list.is_empty() {
        Error::params("set `provider`; no BYOK providers are available in this host")
    } else {
        Error::params(format!("set `provider` to one of: {} (cloud calls are never made implicitly)", list.join(", ")))
    }
}

fn usage(ctx: &RunContext, provider: &str, model: &str, calls: u32) -> serde_json::Value {
    let info: Option<ProviderInfo> = ctx.providers().list_providers().into_iter().find(|p| p.id == provider);
    let model = if model.is_empty() { info.as_ref().map(|i| i.default_model.clone()).unwrap_or_default() } else { model.to_string() };
    let cost = info.and_then(|i| i.estimated_cost_usd).map(|c| c * calls as f64);
    serde_json::json!({ "provider": provider, "model": model, "calls": calls, "estimated_cost_usd": cost })
}

// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AiSeamParams {
    /// Inpainting model id. Empty = LaMa.
    #[schemars(extend("x-ui" = {"widget": "model", "task": "inpaint"}))]
    pub model: String,
    /// Width of the repainted seam band, as a fraction of the texture size.
    #[schemars(range(min = 0.02, max = 0.3))]
    pub band: f32,
    /// Soft edge between original and repainted pixels, in pixels.
    #[schemars(range(min = 0.0, max = 32.0))]
    pub feather: f32,
}

impl Default for AiSeamParams {
    fn default() -> Self {
        Self { model: String::new(), band: 0.08, feather: 3.0 }
    }
}

#[generator]
#[derive(Default)]
pub struct AiSeamless;

impl TypedGenerator for AiSeamless {
    type Params = AiSeamParams;

    fn describe() -> GeneratorDescriptor {
        with_map_ports(
            GeneratorDescriptor::new("seamless.ai_inpaint", 1, "Seamless: AI seam fill", Category::Seamless)
                .description("Offsets the texture by half a tile and repaints the seam cross with a local inpainting model (LaMa), working along the seams in overlapping windows. Handles large structures that patch-based methods repeat. Connected maps are inpainted the same way, so they follow the image closely but not pixel-exactly; use seamless.patchmatch when maps must stay exactly aligned.")
                .input(PortSpec::image("image").required())
                .output(PortSpec::image("image").required())
                .output(PortSpec::image("mask").kind(MapKind::Mask).doc("Repainted area"))
                .capability(Capability::AiLocal)
                .tiling()
                .example("Make a photo tileable with LaMa", "sigmaray seamless.ai_inpaint photo.jpg -o out/"),
        )
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let model = default_inpaint_model(&p.model);
        let mut maps = collect_maps(inputs)?;
        let (w, h) = maps[0].1.dims();
        let (dx, dy) = (w / 2, h / 2);
        let linear = maps[0].1.color_space == ColorSpace::Linear;
        for (name, m) in maps.iter_mut() {
            let src = if *name == "image" && linear { m.to_srgb() } else { m.clone() };
            *m = shift(&src, dx, dy);
        }

        let full_mask = mask_image(w, h, p.band);
        let mut remaining = full_mask.clone();
        let band_px = (p.band * w.min(h) as f32).round() as u32;
        let win = (band_px * 4).clamp(512, 1536).min(w.min(h));
        let stride = (win * 2 / 3).max(1);
        let windows: Vec<(i64, i64)> = centres(0, h, stride).into_iter().map(|y| (dx as i64, y)).chain(centres(0, w, stride).into_iter().map(|x| (x, dy as i64))).collect();

        for (i, (cx, cy)) in windows.iter().enumerate() {
            ctx.check_cancelled()?;
            ctx.progress(i as f32 / windows.len() as f32, "repainting seams");
            let (x0, y0) = (cx - win as i64 / 2, cy - win as i64 / 2);
            let wmask = wrapped_crop(&remaining, x0, y0, win);
            if !wmask.data().iter().any(|&v| v > 0.5) {
                continue;
            }
            for (_, m) in maps.iter_mut() {
                let mut crop = wrapped_crop(m, x0, y0, win);
                let filled = lama_fill(ctx, &model, &crop.to_channels(3), &wmask)?;
                blend_into(&mut crop, 0, 0, &filled, &wmask, p.feather);
                wrapped_paste(m, &crop, x0, y0);
            }
            wrapped_paste(&mut remaining, &Image::new(win, win, 1), x0, y0);
        }

        for (name, m) in maps.iter_mut() {
            let back = shift(m, w - dx, h - dy);
            *m = if *name == "image" && linear { back.to_linear() } else { back };
        }
        let mut out = finish(maps);
        out.insert("mask", shift(&full_mask, w - dx, h - dy));
        ctx.progress(1.0, "done");
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CloudInpaintParams {
    /// BYOK provider id (see `sigmaray keys list`). Required: cloud calls are never made implicitly.
    #[schemars(extend("x-ui" = {"widget": "provider"}))]
    pub provider: String,
    /// What to paint into the masked area.
    #[schemars(extend("x-ui" = {"widget": "textarea"}))]
    pub prompt: String,
    /// Provider model. Empty = the provider's default.
    pub model: String,
}

impl Default for CloudInpaintParams {
    fn default() -> Self {
        Self { provider: String::new(), prompt: "Fill the masked area so it blends naturally with its surroundings.".into(), model: String::new() }
    }
}

#[generator]
#[derive(Default)]
pub struct CloudInpaint;

impl TypedGenerator for CloudInpaint {
    type Params = CloudInpaintParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("ai.cloud_inpaint", 1, "Cloud inpaint (BYOK)", Category::Ai)
            .description("Fills the white area of a mask with a cloud image model using your own API key (OpenAI, Stability, fal.ai, Replicate, Gemini or a provider manifest). Pixels outside the mask are kept exactly. Sends the image to the provider and may cost money; see `usage` for the estimate.")
            .input(PortSpec::image("image").required())
            .input(PortSpec::image("mask").kind(MapKind::Mask).required().doc("White = repaint, black = keep"))
            .output(PortSpec::image("image").required())
            .output(PortSpec::json("usage").required().doc("Provider, model, number of calls and estimated cost in USD"))
            .capability(Capability::Network)
            .nondeterministic()
            .example("Replace a patch with moss", "sigmaray ai.cloud_inpaint wall.png --mask patch.png --provider stability --prompt moss -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        if p.provider.is_empty() {
            return Err(provider_param_error(ctx));
        }
        let img = inputs.image("image")?;
        let req = ImageEditRequest {
            image: img.as_ref().clone(),
            mask: Some(inputs.image("mask")?.as_ref().clone()),
            prompt: p.prompt.clone(),
            model: (!p.model.is_empty()).then(|| p.model.clone()),
        };
        ctx.progress(0.1, &format!("calling {}", p.provider));
        let mut out = ctx.providers().edit_image(&p.provider, &req)?;
        out.kind = img.kind;
        ctx.progress(1.0, "done");
        Ok(Ports::single("image", out).with("usage", usage(ctx, &p.provider, &p.model, 1)))
    }
}

// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CloudSeamParams {
    /// BYOK provider id (see `sigmaray keys list`). Required: cloud calls are never made implicitly.
    #[schemars(extend("x-ui" = {"widget": "provider"}))]
    pub provider: String,
    /// Instruction for the model.
    #[schemars(extend("x-ui" = {"widget": "textarea"}))]
    pub prompt: String,
    /// Provider model. Empty = the provider's default.
    pub model: String,
    /// Width of the repainted seam band, as a fraction of the texture size.
    #[schemars(range(min = 0.02, max = 0.3))]
    pub band: f32,
    /// Longest side sent to the provider; larger textures are repainted at this size and only the seam band is upscaled back.
    #[schemars(range(min = 256, max = 4096))]
    pub max_size: u32,
}

impl Default for CloudSeamParams {
    fn default() -> Self {
        Self {
            provider: String::new(),
            prompt:
                "Seamlessly continue the surrounding texture across the masked strips, matching its material, lighting, scale and detail. No visible seams, borders or new objects."
                    .into(),
            model: String::new(),
            band: 0.1,
            max_size: 1536,
        }
    }
}

#[generator]
#[derive(Default)]
pub struct CloudSeamless;

impl TypedGenerator for CloudSeamless {
    type Params = CloudSeamParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("seamless.cloud", 1, "Seamless: cloud AI (BYOK)", Category::Seamless)
            .description("Offsets the texture by half a tile and has a cloud image model repaint the seam cross, using your own API key. Best for content no local method can continue. Only the seam band changes. Sends the image to the provider and may cost money; see `usage` for the estimate.")
            .input(PortSpec::image("image").required())
            .output(PortSpec::image("image").required())
            .output(PortSpec::image("mask").kind(MapKind::Mask).doc("Repainted area"))
            .output(PortSpec::json("usage").required().doc("Provider, model, number of calls and estimated cost in USD"))
            .capability(Capability::Network)
            .nondeterministic()
            .tiling()
            .example("Tile a photo with OpenAI", "sigmaray seamless.cloud photo.jpg --provider openai -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        if p.provider.is_empty() {
            return Err(provider_param_error(ctx));
        }
        let img = inputs.image("image")?;
        let (w, h) = img.dims();
        let (dx, dy) = (w / 2, h / 2);
        let shifted = shift(img, dx, dy);
        let mask = mask_image(w, h, p.band);

        let scale = (p.max_size.max(64) as f32 / w.max(h) as f32).min(1.0);
        let (sw, sh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
        let (req_img, req_mask) = if scale < 1.0 {
            let mut small = resize(&shifted, sw, sh, Filter::Auto, Wrap::Repeat);
            small.color_space = shifted.color_space;
            (small, resize(&mask, sw, sh, Filter::Auto, Wrap::Repeat).map(|v| if v > 0.5 { 1.0 } else { 0.0 }))
        } else {
            (shifted.clone(), mask.clone())
        };
        let req = ImageEditRequest { image: req_img, mask: Some(req_mask), prompt: p.prompt.clone(), model: (!p.model.is_empty()).then(|| p.model.clone()) };
        ctx.progress(0.1, &format!("calling {}", p.provider));
        let edited = ctx.providers().edit_image(&p.provider, &req)?;
        ctx.check_cancelled()?;

        let mut result = if scale < 1.0 {
            let mut up = resize(&edited, w, h, Filter::Auto, Wrap::Repeat).to_channels(3);
            up.color_space = shifted.color_space;
            let mut base = shifted.clone();
            blend_into(&mut base, 0, 0, &up, &mask, 2.0);
            base
        } else {
            edited
        };
        result = shift(&result, w - dx, h - dy);
        result.kind = img.kind;
        ctx.progress(1.0, "done");
        Ok(Ports::single("image", result).with("mask", shift(&mask, w - dx, h - dy)).with("usage", usage(ctx, &p.provider, &p.model, 1)))
    }
}
