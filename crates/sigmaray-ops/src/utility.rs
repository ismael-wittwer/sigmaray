//! General image utilities.

use sigmaray_core::color::{hsv_to_rgb, rgb_to_hsv};
use sigmaray_core::imgproc::{self, Filter};
use sigmaray_sdk::prelude::*;

use crate::common::wrap_of;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ResizeParams {
    /// Target width (0 = keep aspect from height).
    pub width: u32,
    /// Target height (0 = keep aspect from width).
    pub height: u32,
    /// Uniform scale factor used when width and height are 0.
    #[schemars(range(min = 0.01, max = 16.0))]
    pub scale: f32,
    pub tileable: bool,
}

impl Default for ResizeParams {
    fn default() -> Self {
        Self { width: 0, height: 0, scale: 1.0, tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct Resize;

pub fn target_size(src: (u32, u32), p: &ResizeParams) -> (u32, u32) {
    let (w, h) = src;
    match (p.width, p.height) {
        (0, 0) => (((w as f32 * p.scale).round() as u32).max(1), ((h as f32 * p.scale).round() as u32).max(1)),
        (tw, 0) => (tw, ((h as f32 * tw as f32 / w as f32).round() as u32).max(1)),
        (0, th) => (((w as f32 * th as f32 / h as f32).round() as u32).max(1), th),
        (tw, th) => (tw, th),
    }
}

impl TypedGenerator for Resize {
    type Params = ResizeParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("image.resize", 1, "Resize", Category::Utility)
            .description("High-quality resize (anti-aliased downscale, bicubic upscale).")
            .alias("resize")
            .input(PortSpec::image("image").required())
            .output(PortSpec::image("image").required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let (w, h) = target_size(img.dims(), &p);
        if w > 32768 || h > 32768 {
            return Err(Error::params("target size exceeds 32768 px"));
        }
        Ok(Ports::single("image", imgproc::resize(img, w, h, Filter::Auto, wrap_of(p.tileable))))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CropParams {
    /// Left edge as a fraction of the image width.
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Region"}))]
    pub x: f64,
    /// Top edge as a fraction of the image height.
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Region"}))]
    pub y: f64,
    /// Width as a fraction of the image width.
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Region"}))]
    pub width: f64,
    /// Height as a fraction of the image height.
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Region"}))]
    pub height: f64,
    /// Resample the crop to this width (0 = keep the cropped size, or follow the aspect from the output height).
    #[schemars(extend("x-ui" = {"group": "Output"}))]
    pub output_width: u32,
    /// Resample the crop to this height (0 = keep the cropped size, or follow the aspect from the output width).
    #[schemars(extend("x-ui" = {"group": "Output"}))]
    pub output_height: u32,
}

impl Default for CropParams {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, width: 1.0, height: 1.0, output_width: 0, output_height: 0 }
    }
}

/// The pixel rectangle `(x, y, width, height)` of a fractional crop, at least 1 px and inside the image.
pub fn crop_rect(src: (u32, u32), p: &CropParams) -> (u32, u32, u32, u32) {
    let axis = |size: u32, start: f64, len: f64| {
        let s = size as f64;
        let a = (start.clamp(0.0, 1.0) * s).round().min(s - 1.0);
        let b = ((start + len).clamp(0.0, 1.0) * s).round().clamp(a + 1.0, s);
        (a as u32, (b - a) as u32)
    };
    let (x, w) = axis(src.0, p.x, p.width);
    let (y, h) = axis(src.1, p.y, p.height);
    (x, y, w, h)
}

#[generator]
#[derive(Default)]
pub struct Crop;

impl Crop {
    fn crop(img: &Image, p: &CropParams, fit: Option<u32>) -> Result<Ports> {
        if !(p.width > 0.0 && p.height > 0.0) {
            return Err(Error::params("crop width and height must be greater than 0"));
        }
        let (x, y, w, h) = crop_rect(img.dims(), p);
        let cropped = img.crop(x, y, w, h);
        if p.output_width == 0 && p.output_height == 0 {
            return Ok(Ports::single("image", cropped));
        }
        let (mut tw, mut th) = target_size((w, h), &ResizeParams { width: p.output_width, height: p.output_height, scale: 1.0, tileable: false });
        if tw > 32768 || th > 32768 {
            return Err(Error::params("output size exceeds 32768 px"));
        }
        if let Some(max) = fit
            && tw.max(th) > max
        {
            let k = max as f64 / tw.max(th) as f64;
            (tw, th) = (((tw as f64 * k).round() as u32).max(1), ((th as f64 * k).round() as u32).max(1));
        }
        Ok(Ports::single("image", imgproc::resize(&cropped, tw, th, Filter::Auto, Wrap::Clamp)))
    }
}

impl TypedGenerator for Crop {
    type Params = CropParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("image.crop", 1, "Crop", Category::Utility)
            .description("Crops a region given as fractions of the image, so the same crop fits previews and images of any size. Optionally resamples the result, e.g. to a power-of-two size.")
            .alias("crop")
            .input(PortSpec::image("image").required())
            .output(PortSpec::image("image").required())
            .example("Centre square, resampled to 1024 px", "sigmaray crop photo.jpg --x 0.125 --width 0.75 --output-width 1024 --output-height 1024 -o out/")
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        Self::crop(inputs.image("image")?, &p, None)
    }

    /// Previews get downscaled inputs, so the resample stays at most the input's size.
    fn preview_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let fit = img.width().max(img.height());
        Self::crop(img, &p, Some(fit))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct LevelsParams {
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Input"}))]
    pub in_black: f32,
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Input"}))]
    pub in_white: f32,
    #[schemars(range(min = 0.1, max = 10.0))]
    pub gamma: f32,
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Output"}))]
    pub out_black: f32,
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Output"}))]
    pub out_white: f32,
    /// Optional curve control points [[x, y], ...] applied after levels.
    #[schemars(extend("x-ui" = {"widget": "curve"}))]
    pub curve: Vec<[f32; 2]>,
    pub invert: bool,
}

impl Default for LevelsParams {
    fn default() -> Self {
        Self { in_black: 0.0, in_white: 1.0, gamma: 1.0, out_black: 0.0, out_white: 1.0, curve: vec![], invert: false }
    }
}

#[generator]
#[derive(Default)]
pub struct Levels;

impl TypedGenerator for Levels {
    type Params = LevelsParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("image.levels", 1, "Levels & curves", Category::Utility)
            .description("Levels (black/white points, gamma), optional curve and invert. Works on any map.")
            .alias("levels")
            .input(PortSpec::image("image").required())
            .output(PortSpec::image("image").required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let mut curve = p.curve.clone();
        curve.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let ch = img.channels() as usize;
        let has_alpha = ch == 2 || ch == 4;
        let mut out = img.as_ref().clone();
        for (i, v) in out.data_mut().iter_mut().enumerate() {
            if has_alpha && i % ch == ch - 1 {
                continue;
            }
            let mut x = imgproc::levels(*v, p.in_black, p.in_white, p.gamma, p.out_black, p.out_white);
            if !curve.is_empty() {
                x = imgproc::curve(x, &curve);
            }
            *v = if p.invert { 1.0 - x } else { x };
        }
        Ok(Ports::single("image", out))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ColorCorrectParams {
    #[schemars(range(min = -1.0, max = 1.0))]
    pub brightness: f32,
    #[schemars(range(min = -1.0, max = 1.0))]
    pub contrast: f32,
    #[schemars(range(min = 0.0, max = 2.0))]
    pub saturation: f32,
    /// Hue shift in turns (-0.5..0.5).
    #[schemars(range(min = -0.5, max = 0.5))]
    pub hue: f32,
    #[schemars(range(min = 0.1, max = 4.0))]
    pub gamma: f32,
}

impl Default for ColorCorrectParams {
    fn default() -> Self {
        Self { brightness: 0.0, contrast: 0.0, saturation: 1.0, hue: 0.0, gamma: 1.0 }
    }
}

#[generator]
#[derive(Default)]
pub struct ColorCorrect;

impl TypedGenerator for ColorCorrect {
    type Params = ColorCorrectParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("image.color_correct", 1, "Color correct", Category::Utility)
            .description("Brightness, contrast, saturation, hue and gamma adjustments in sRGB space.")
            .alias("color")
            .input(PortSpec::image("image").kind(MapKind::BaseColor).required())
            .output(PortSpec::image("image").kind(MapKind::BaseColor).required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let src = inputs.image("image")?;
        let was_linear = src.color_space == sigmaray_core::ColorSpace::Linear;
        let img = src.to_srgb();
        let ch = img.channels() as usize;
        let mut out = img.clone();
        for px in out.data_mut().chunks_exact_mut(ch) {
            if ch >= 3 {
                let (mut h, mut s, mut v) = rgb_to_hsv(px[0], px[1], px[2]);
                h += p.hue;
                s = (s * p.saturation).clamp(0.0, 1.0);
                v = imgproc::contrast(v + p.brightness, p.contrast, 0.5).clamp(0.0, 1.0).powf(1.0 / p.gamma);
                let (r, g, b) = hsv_to_rgb(h, s, v);
                px[0] = r;
                px[1] = g;
                px[2] = b;
            } else {
                px[0] = imgproc::contrast(px[0] + p.brightness, p.contrast, 0.5).clamp(0.0, 1.0).powf(1.0 / p.gamma);
            }
        }
        if was_linear {
            out = out.to_linear();
        }
        Ok(Ports::single("image", out))
    }
}

#[generator]
#[derive(Default)]
pub struct HistogramMatch;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(default)]
pub struct HistogramMatchParams {}

impl TypedGenerator for HistogramMatch {
    type Params = HistogramMatchParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("image.histogram_match", 1, "Histogram match", Category::Utility)
            .description("Matches the per-channel value distribution of an image to a reference image (e.g. to unify textures from different photos).")
            .input(PortSpec::image("image").required())
            .input(PortSpec::image("reference").required())
            .output(PortSpec::image("image").required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, _p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let reference = inputs.image("reference")?;
        Ok(Ports::single("image", imgproc::histogram_match(img, reference)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct UpscaleParams {
    /// Upscale factor.
    #[schemars(range(min = 1.0, max = 8.0))]
    pub factor: f32,
    /// Local AI upscaler model (e.g. "realesrgan-x4plus"). Empty = bicubic.
    #[schemars(extend("x-ui" = {"widget": "model", "task": "upscale", "group": "AI"}))]
    pub ai_model: String,
    pub tileable: bool,
}

impl Default for UpscaleParams {
    fn default() -> Self {
        Self { factor: 2.0, ai_model: String::new(), tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct Upscale;

impl TypedGenerator for Upscale {
    type Params = UpscaleParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("image.upscale", 1, "Upscale", Category::Utility)
            .description("Upscales a texture with bicubic filtering or a local AI super-resolution model (Real-ESRGAN, BSD-3).")
            .alias("upscale")
            .input(PortSpec::image("image").required())
            .output(PortSpec::image("image").required())
            .tiling()
            .example("AI 4x upscale", "sigmaray upscale small.png --factor 4 --ai-model realesrgan-x4plus -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let (tw, th) = ((img.width() as f32 * p.factor).round() as u32, (img.height() as f32 * p.factor).round() as u32);
        let wrap = wrap_of(p.tileable);
        if !p.ai_model.is_empty() {
            let out = ctx.call("ai.upscale", Ports::single("image", img.clone()), serde_json::json!({ "model": p.ai_model, "tileable": p.tileable }))?;
            let up = out.image("image")?;
            return Ok(Ports::single("image", imgproc::resize(up, tw, th, Filter::Auto, wrap)));
        }
        Ok(Ports::single("image", imgproc::resize(img, tw, th, Filter::Auto, wrap)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ChannelParams {
    /// Channel index (0 = R, 1 = G, 2 = B, 3 = A) or -1 for luminance.
    #[schemars(range(min = -1, max = 3))]
    pub channel: i32,
    /// Map kind assigned to the output.
    pub kind: MapKind,
}

impl Default for ChannelParams {
    fn default() -> Self {
        Self { channel: -1, kind: MapKind::Mask }
    }
}

#[generator]
#[derive(Default)]
pub struct ExtractChannel;

impl TypedGenerator for ExtractChannel {
    type Params = ChannelParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("image.channel", 1, "Extract channel", Category::Utility)
            .description("Extracts one channel (or luminance) as a grayscale map, e.g. to unpack ORM textures.")
            .alias("channel")
            .input(PortSpec::image("image").required())
            .output(PortSpec::image("image").required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let out = if p.channel < 0 { img.luminance() } else { img.channel(p.channel as usize) };
        Ok(Ports::single("image", out.with_kind(p.kind)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop(img: Image, params: serde_json::Value, preview: bool) -> Image {
        let g = sigmaray_sdk::Typed::new(Crop);
        let inputs = Ports::new().with("image", img);
        let out = if preview {
            sigmaray_sdk::Generator::preview(&g, &mut RunContext::new(), inputs, params)
        } else {
            sigmaray_sdk::Generator::run(&g, &mut RunContext::new(), inputs, params)
        };
        out.unwrap().image("image").unwrap().as_ref().clone()
    }

    #[test]
    fn fractions_round_trip_to_exact_pixels() {
        let (w, h) = (4000u32, 3000u32);
        let p = CropParams { x: 640.0 / w as f64, y: 37.0 / h as f64, width: 2048.0 / w as f64, height: 1024.0 / h as f64, ..Default::default() };
        assert_eq!(crop_rect((w, h), &p), (640, 37, 2048, 1024));
        assert_eq!(crop_rect((w, h), &CropParams::default()), (0, 0, w, h));
        let outside = CropParams { x: 0.9, y: 0.0, width: 0.5, height: 1e-9, ..Default::default() };
        assert_eq!(crop_rect((10, 10), &outside), (9, 0, 1, 1));
    }

    #[test]
    fn crops_and_resamples() {
        let img = Image::from_fn_gray(8, 4, |x, y| (y * 8 + x) as f32 / 32.0);
        let out = crop(img.clone(), serde_json::json!({ "x": 0.25, "y": 0.5, "width": 0.5, "height": 0.5 }), false);
        assert_eq!(out.dims(), (4, 2));
        assert_eq!(out.get(0, 0, 0), img.get(2, 2, 0));
        let up = crop(img.clone(), serde_json::json!({ "width": 0.5, "output_width": 16 }), false);
        assert_eq!(up.dims(), (16, 16));
        let preview = crop(img, serde_json::json!({ "width": 0.5, "output_width": 16 }), true);
        assert_eq!(preview.dims(), (8, 8));
        assert!(
            sigmaray_sdk::Generator::run(
                &sigmaray_sdk::Typed::new(Crop),
                &mut RunContext::new(),
                Ports::new().with("image", Image::new(2, 2, 1)),
                serde_json::json!({ "width": 0.0 })
            )
            .is_err()
        );
    }
}
