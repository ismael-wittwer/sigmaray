//! Built-in AI generators. They only talk to models through [`RunContext::models`], so they work
//! with any [`sigmaray_sdk::ModelRuntime`] (the ONNX Runtime one in this crate, or a test double).

use sigmaray_core::imgproc::{Filter, resize};
use sigmaray_core::{ColorSpace, Wrap};
use sigmaray_sdk::Tensor;
use sigmaray_sdk::model::ImageModelSpec;
use sigmaray_sdk::prelude::*;

use crate::catalog::Catalog;

fn catalog() -> &'static Catalog {
    static C: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
    C.get_or_init(Catalog::builtin)
}

/// The pipeline for a model: the catalog's, or a generic one for models registered by plugins.
fn spec_for(model: &str, task: &str, fallback: impl FnOnce(&str) -> ImageModelSpec) -> Result<(String, ImageModelSpec)> {
    let id =
        if model.is_empty() { catalog().default_for(task).map(|m| m.id.clone()).ok_or_else(|| Error::Unavailable(format!("no default {task} model")))? } else { model.to_string() };
    if let Some(e) = catalog().get(&id) {
        if e.task != task {
            return Err(Error::params(format!("model '{id}' is a {} model, not {task}", e.task)));
        }
        if let Some(spec) = e.spec()? {
            return Ok((id, spec));
        }
    }
    let spec = fallback(&id);
    Ok((id, spec))
}

/// Run `f` on a copy of `img` padded by `pad` pixels of wrapped content, then crop the result
/// (scaled by `scale`) back, so models that see a whole image still produce tileable output.
fn wrap_padded(img: &Image, pad: u32, scale: u32, f: impl FnOnce(&Image) -> Result<Image>) -> Result<Image> {
    let (w, h) = img.dims();
    let padded = Image::from_fn(w + 2 * pad, h + 2 * pad, img.channels(), |x, y, px| {
        for (c, v) in px.iter_mut().enumerate() {
            *v = img.fetch(x as i64 - pad as i64, y as i64 - pad as i64, c, Wrap::Repeat);
        }
    })
    .with_color_space(img.color_space);
    let out = f(&padded)?;
    let (ow, oh) = ((w + 2 * pad) * scale, (h + 2 * pad) * scale);
    let out = if out.dims() != (ow, oh) { resize(&out, ow, oh, Filter::Auto, Wrap::Clamp) } else { out };
    Ok(out.crop(pad * scale, pad * scale, w * scale, h * scale))
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct DepthParams {
    /// Depth model id. Empty = the default depth model.
    #[schemars(extend("x-ui" = {"widget": "model", "task": "depth"}))]
    pub model: String,
    /// Feed wrapped context around the edges so the depth map tiles.
    pub tileable: bool,
    /// Longest side fed to the model (0 = the model's default). Larger keeps more detail but is slower.
    #[schemars(range(min = 0, max = 2048))]
    pub resolution: u32,
    /// Swap near and far.
    pub invert: bool,
    /// Remove the camera tilt and very large-scale trends depth models infer from photos
    /// (0 = keep the raw estimate, 1 = flat surface for textures).
    #[schemars(range(min = 0.0, max = 1.0))]
    pub flatten: f32,
}

impl Default for DepthParams {
    fn default() -> Self {
        Self { model: String::new(), tileable: true, resolution: 0, invert: false, flatten: 1.0 }
    }
}

/// Subtract the least-squares plane and the lowest frequencies, keeping relief.
fn flatten(depth: &Image, strength: f32, wrap: Wrap) -> Image {
    if strength <= 0.0 {
        return depth.clone();
    }
    let (w, h) = depth.dims();
    let (cx, cy) = ((w as f32 - 1.0) / 2.0, (h as f32 - 1.0) / 2.0);
    let (mut sxd, mut syd, mut sxx, mut syy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for y in 0..h {
        for x in 0..w {
            let d = depth.pixel(x, y)[0] as f64;
            let (dx, dy) = (x as f64 - cx as f64, y as f64 - cy as f64);
            sxd += dx * d;
            syd += dy * d;
            sxx += dx * dx;
            syy += dy * dy;
        }
    }
    let (a, b) = ((sxd / sxx.max(1e-9)) as f32 * strength, (syd / syy.max(1e-9)) as f32 * strength);
    let planar = Image::from_fn(w, h, 1, |x, y, px| px[0] = depth.pixel(x, y)[0] - a * (x as f32 - cx) - b * (y as f32 - cy)).with_kind(depth.kind);
    let low = sigmaray_core::imgproc::gaussian_blur(&planar, w.max(h) as f32 / 6.0, wrap);
    let mean = low.mean();
    planar.zip_map(&low, |d, l| d - (l - mean) * strength).expect("same size").normalized()
}

#[generator]
#[derive(Default)]
pub struct Depth;

impl Depth {
    pub const ID: &'static str = "ai.depth";
}

impl TypedGenerator for Depth {
    type Params = DepthParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new(Self::ID, 1, "AI depth", Category::Ai)
            .description(
                "Estimates relative depth (near = bright) from a single image with a local model such as Depth Anything V2. Used by height.from_color for large-scale shape.",
            )
            .input(PortSpec::image("image").required().doc("Photo or color texture"))
            .output(PortSpec::image("depth").kind(MapKind::Depth).required())
            .capability(Capability::AiLocal)
            .tiling()
            .example("Depth with the default model", "sigmaray ai.depth photo.jpg -o out/")
            .example("Higher resolution with Depth Anything V1 Base", "sigmaray ai.depth photo.jpg --model depth-anything-v1-base --resolution 1022 -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let (_, mut spec) = spec_for(&p.model, "depth", |id| {
            let mut s = ImageModelSpec::new(id).imagenet();
            s.max_side = Some(518);
            s.multiple_of = 14;
            s.normalize = sigmaray_sdk::model::Normalize::MinMax;
            s
        })?;
        if p.resolution > 0 && spec.size.is_none() {
            spec.max_side = Some(p.resolution);
        }
        spec.invert ^= p.invert;
        let ctx: &RunContext = ctx;
        let depth = if p.tileable {
            let pad = img.width().max(img.height()) / 8;
            wrap_padded(img, pad, 1, |padded| spec.run(ctx, padded))?
        } else {
            spec.run(ctx, img)?
        };
        let wrap = if p.tileable { Wrap::Repeat } else { Wrap::Clamp };
        let mut depth = flatten(&depth.to_channels(1).normalized(), p.flatten, wrap).with_kind(MapKind::Depth);
        depth.color_space = ColorSpace::NonColor;
        Ok(Ports::single("depth", depth))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AiUpscaleParams {
    /// Upscaler model id. Empty = the default upscaler.
    #[schemars(extend("x-ui" = {"widget": "model", "task": "upscale"}))]
    pub model: String,
    /// Keep the result tileable.
    pub tileable: bool,
}

impl Default for AiUpscaleParams {
    fn default() -> Self {
        Self { model: String::new(), tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct AiUpscale;

impl TypedGenerator for AiUpscale {
    type Params = AiUpscaleParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("ai.upscale", 1, "AI upscale", Category::Ai)
            .description("Upscales an image by the model's native factor (2x or 4x) with a local super-resolution model, processed in overlapping tiles. Use `upscale --ai-model` for other factors.")
            .input(PortSpec::image("image").required())
            .output(PortSpec::image("image").required())
            .capability(Capability::AiLocal)
            .tiling()
            .example("4x with Swin2SR", "sigmaray ai.upscale small.png -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let (_, spec) = spec_for(&p.model, "upscale", |id| {
            let mut s = ImageModelSpec::new(id);
            s.upscale = 4;
            s.normalize = sigmaray_sdk::model::Normalize::Clamp;
            s.tile = Some(sigmaray_sdk::model::TileSpec { size: 128, overlap: 16 });
            s
        })?;
        let ctx: &RunContext = ctx;
        let color_space = img.color_space;
        let alpha = (img.channels() == 4).then(|| img.channel(3));
        let rgb = img.to_channels(3);
        let mut out = if p.tileable {
            let pad = spec.tile.as_ref().map(|t| t.overlap).unwrap_or(16);
            wrap_padded(&rgb, pad, spec.upscale.max(1), |padded| spec.run(ctx, padded))?
        } else {
            spec.run(ctx, &rgb)?
        };
        if img.channels() < 3 {
            out = out.to_channels(img.channels());
        }
        if let Some(a) = alpha {
            let a = resize(&a, out.width(), out.height(), Filter::Auto, if p.tileable { Wrap::Repeat } else { Wrap::Clamp });
            out = out.with_alpha(&a)?;
        }
        // The network sees sRGB-encoded color (data maps as-is); restore the input's color space.
        out = match color_space {
            ColorSpace::Linear => out.to_linear(),
            ColorSpace::NonColor => out.with_color_space(ColorSpace::NonColor),
            ColorSpace::Srgb => out,
        };
        out.kind = img.kind;
        Ok(Ports::single("image", out))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct InpaintParams {
    /// Inpainting model id. Empty = LaMa.
    #[schemars(extend("x-ui" = {"widget": "model", "task": "inpaint"}))]
    pub model: String,
    /// Context around the masked area, as a fraction of its size.
    #[schemars(range(min = 0.0, max = 2.0))]
    pub context: f32,
    /// Soft edge between original and inpainted pixels, in pixels.
    #[schemars(range(min = 0.0, max = 64.0))]
    pub feather: f32,
}

impl Default for InpaintParams {
    fn default() -> Self {
        Self { model: String::new(), context: 0.5, feather: 4.0 }
    }
}

#[generator]
#[derive(Default)]
pub struct Inpaint;

/// Native resolution of LaMa-style inpainting models.
const INPAINT_SIZE: u32 = 512;

impl TypedGenerator for Inpaint {
    type Params = InpaintParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("ai.inpaint", 1, "AI inpaint", Category::Ai)
            .description("Fills the white area of a mask with plausible content using a local inpainting model (LaMa). Only the region around the mask is processed, so the rest of the image is untouched.")
            .input(PortSpec::image("image").required())
            .input(PortSpec::image("mask").kind(MapKind::Mask).required().doc("White = fill, black = keep"))
            .output(PortSpec::image("image").required())
            .capability(Capability::AiLocal)
            .example("Remove a blemish", "sigmaray ai.inpaint photo.png --mask spot.png -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let (w, h) = img.dims();
        let mask = inputs.image("mask")?.to_channels(1);
        let mask = if mask.dims() != (w, h) { resize(&mask, w, h, Filter::Auto, Wrap::Clamp) } else { mask };
        let model = default_inpaint_model(&p.model);

        // Bounding box of the mask, grown by the context margin and made square.
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
        for y in 0..h {
            for x in 0..w {
                if mask.pixel(x, y)[0] > 0.5 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        if x1 <= x0 {
            return Ok(Ports::single("image", img.clone()));
        }
        let side = ((x1 - x0).max(y1 - y0) as f32 * (1.0 + p.context)).ceil().max(32.0).min(w.max(h) as f32) as u32;
        let cx = (x0 + x1) / 2;
        let cy = (y0 + y1) / 2;
        let bw = side.min(w);
        let bh = side.min(h);
        let bx = cx.saturating_sub(bw / 2).min(w - bw);
        let by = cy.saturating_sub(bh / 2).min(h - bh);

        let crop = img.crop(bx, by, bw, bh).to_srgb().to_channels(3);
        let crop_mask = mask.crop(bx, by, bw, bh);
        ctx.progress(0.2, "inpainting");
        let filled = lama_fill(ctx, &model, &crop, &crop_mask)?;
        let mut out = img.to_srgb();
        blend_into(&mut out, bx, by, &filled, &crop_mask, p.feather);
        let mut out = if img.color_space == ColorSpace::Linear { out.to_linear() } else { out };
        ctx.progress(1.0, "done");
        out.kind = img.kind;
        Ok(Ports::single("image", out))
    }
}

pub(crate) fn default_inpaint_model(model: &str) -> String {
    if model.is_empty() { catalog().default_for("inpaint").map(|m| m.id.clone()).unwrap_or_else(|| "lama".into()) } else { model.to_string() }
}

/// Inpaint the white area of `mask` in a 3-channel sRGB `crop`, returning a 3-channel sRGB image
/// of the same size. The model runs at its native square resolution.
pub(crate) fn lama_fill(ctx: &RunContext, model: &str, crop: &Image, mask: &Image) -> Result<Image> {
    let (bw, bh) = crop.dims();
    let s = INPAINT_SIZE;
    let small = resize(crop, s, s, Filter::Auto, Wrap::Clamp);
    let small_mask = resize(mask, s, s, Filter::Auto, Wrap::Clamp).map(|v| if v > 0.5 { 1.0 } else { 0.0 });
    let mut img_t = vec![0.0; (3 * s * s) as usize];
    for y in 0..s {
        for x in 0..s {
            let px = small.pixel(x, y);
            for c in 0..3 {
                img_t[(c as u32 * s * s + y * s + x) as usize] = px[c].clamp(0.0, 1.0);
            }
        }
    }
    let outs = ctx.models().run_model(
        model,
        vec![(None, Tensor::new(vec![1, 3, s as usize, s as usize], img_t)?), (None, Tensor::new(vec![1, 1, s as usize, s as usize], small_mask.data().to_vec())?)],
    )?;
    let out = outs.into_iter().next().ok_or_else(|| Error::other(format!("model '{model}' returned no output")))?;
    let mut filled = ImageModelSpec::new(model).from_tensor(&out)?;
    // LaMa exports differ: some return 0..255, others 0..1.
    if filled.data().iter().copied().fold(0.0f32, f32::max) > 1.5 {
        filled.map_inplace(|v| v / 255.0);
    }
    filled.map_inplace(|v| v.clamp(0.0, 1.0));
    filled.color_space = ColorSpace::Srgb;
    Ok(resize(&filled.to_channels(3), bw, bh, Filter::Auto, Wrap::Clamp))
}

/// Blend `filled` into `dst` at (`bx`, `by`) where `mask` is white, with a soft edge of `feather` pixels.
pub(crate) fn blend_into(dst: &mut Image, bx: u32, by: u32, filled: &Image, mask: &Image, feather: f32) {
    let (bw, bh) = mask.dims();
    let soft = if feather > 0.0 { sigmaray_core::imgproc::gaussian_blur(mask, feather * 0.5, Wrap::Clamp) } else { mask.clone() };
    let ch = dst.channels() as usize;
    for y in 0..bh {
        for x in 0..bw {
            let a = soft.pixel(x, y)[0].max(mask.pixel(x, y)[0]).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let f = filled.pixel(x, y);
            let o = dst.pixel_mut(x + bx, y + by);
            if ch >= 3 {
                for c in 0..3 {
                    o[c] = o[c] * (1.0 - a) + f[c] * a;
                }
            } else {
                o[0] = o[0] * (1.0 - a) + (f[0] + f[1] + f[2]) / 3.0 * a;
            }
        }
    }
}
