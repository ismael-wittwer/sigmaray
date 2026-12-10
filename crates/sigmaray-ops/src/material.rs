//! Material maps derived from color: roughness, metallic, specular and delit albedo.

use sigmaray_core::color::{luminance, rgb_to_hsv};
use sigmaray_core::imgproc::{self, gaussian_blur};
use sigmaray_sdk::ImageEditRequest;
use sigmaray_sdk::prelude::*;

use crate::common::{res_scale, wrap_of};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RoughnessParams {
    /// Average roughness of the material.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub base: f32,
    /// How strongly brightness variations modulate roughness.
    #[schemars(range(min = 0.0, max = 2.0))]
    pub variation: f32,
    /// Bright areas become rougher instead of smoother.
    pub invert: bool,
    /// Saturated areas become smoother (paint, varnish).
    #[schemars(range(min = 0.0, max = 1.0))]
    pub saturation_influence: f32,
    /// Roughness of metal regions when a metallic mask is connected.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub metal_roughness: f32,
    /// Fine-detail filter radius (pixels at 1024 px).
    #[schemars(range(min = 0.0, max = 16.0))]
    pub detail_radius: f32,
    pub tileable: bool,
}

impl Default for RoughnessParams {
    fn default() -> Self {
        Self { base: 0.6, variation: 0.6, invert: false, saturation_influence: 0.2, metal_roughness: 0.3, detail_radius: 8.0, tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct RoughnessFromColor;

impl TypedGenerator for RoughnessFromColor {
    type Params = RoughnessParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("roughness.from_color", 1, "Roughness from color", Category::Material)
            .description("Estimates roughness from local brightness and saturation, optionally using a metallic mask for metal regions.")
            .alias("roughness")
            .input(PortSpec::image("image").kind(MapKind::BaseColor).required())
            .input(PortSpec::image("metallic").kind(MapKind::Metallic).doc("Optional metal mask"))
            .output(PortSpec::image("roughness").kind(MapKind::Roughness).required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let color = inputs.image("image")?.to_linear().to_channels(3);
        let wrap = wrap_of(p.tileable);
        let lum = color.luminance();
        let local = gaussian_blur(&lum, (p.detail_radius * res_scale(&lum)).max(0.5), wrap);
        let mean = lum.mean().max(1e-4);
        let metal = inputs.opt_image("metallic").map(|m| m.to_channels(1));
        if let Some(m) = &metal {
            m.ensure_same_size(&lum)?;
        }
        let sign = if p.invert { 1.0 } else { -1.0 };
        let out = Image::from_fn_gray(color.width(), color.height(), |x, y| {
            let px = color.pixel(x, y);
            let (_, s, _) = rgb_to_hsv(px[0], px[1], px[2]);
            let l = lum.get(x, y, 0);
            // Relative brightness against the material average and the local neighbourhood.
            let rel = ((l - mean) / mean).clamp(-1.0, 1.0) * 0.5 + (l - local.get(x, y, 0)) * 2.0;
            let mut r = p.base + sign * rel * p.variation * 0.5 - s * p.saturation_influence * 0.3;
            if let Some(m) = &metal {
                let mv = m.get(x, y, 0);
                r = r * (1.0 - mv) + p.metal_roughness * mv;
            }
            r.clamp(0.02, 1.0)
        })
        .with_kind(MapKind::Roughness);
        Ok(Ports::single("roughness", out))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MetallicParams {
    /// Brightness above which low-saturation pixels may count as metal.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub value_threshold: f32,
    /// Maximum saturation of bare metal (raise for gold/copper).
    #[schemars(range(min = 0.0, max = 1.0))]
    pub saturation_max: f32,
    /// Width of the soft transition.
    #[schemars(range(min = 0.0, max = 0.5))]
    pub softness: f32,
    /// Constant metallic value. Set to -1 to detect metal with the brightness/saturation heuristic.
    #[schemars(range(min = -1.0, max = 1.0))]
    pub constant: f32,
    /// Base color pixels close to `select_color` become metal (overrides the constant and the heuristic).
    #[schemars(extend("x-ui" = {"group": "Color selection"}))]
    pub color_select: bool,
    /// Color of the metal regions, as #RRGGBB.
    #[schemars(extend("x-ui" = {"widget": "color", "group": "Color selection"}))]
    pub select_color: String,
    /// Maximum RGB distance to `select_color` (0 = exact match, 1 = everything); `softness` widens the edge.
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "Color selection"}))]
    pub tolerance: f32,
    /// Swap metal and non-metal in the result.
    pub invert: bool,
}

impl Default for MetallicParams {
    fn default() -> Self {
        Self {
            value_threshold: 0.75,
            saturation_max: 0.25,
            softness: 0.08,
            constant: 0.0,
            color_select: false,
            select_color: "#C0C0C0".into(),
            tolerance: 0.15,
            invert: false,
        }
    }
}

fn parse_hex(s: &str) -> Option<[f32; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0])
}

#[generator]
#[derive(Default)]
pub struct MetallicFromColor;

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl TypedGenerator for MetallicFromColor {
    type Params = MetallicParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("metallic.from_color", 1, "Metallic from color", Category::Material)
            .description("Metallic map from a constant, a bright/desaturated heuristic, a picked base color with tolerance, or an external mask (e.g. a SAM 2 segmentation).")
            .alias("metallic")
            .input(PortSpec::image("image").kind(MapKind::BaseColor).required())
            .input(PortSpec::image("mask").kind(MapKind::Mask).doc("Metal regions; overrides the heuristic"))
            .output(PortSpec::image("metallic").kind(MapKind::Metallic).required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let color = inputs.image("image")?.to_srgb().to_channels(3);
        let (w, h) = (color.width(), color.height());
        let out = if let Some(mask) = inputs.opt_image("mask") {
            let m = mask.to_channels(1);
            m.ensure_same_size(&color)?;
            m.map(|v| v.clamp(0.0, 1.0))
        } else if p.color_select {
            let target = parse_hex(&p.select_color).ok_or_else(|| Error::params(format!("select_color: expected #RRGGBB, got '{}'", p.select_color)))?;
            Image::from_fn_gray(w, h, |x, y| {
                let px = color.pixel(x, y);
                let d = (0..3).map(|c| (px[c] - target[c]).powi(2)).sum::<f32>().sqrt() / 3f32.sqrt();
                1.0 - smoothstep(p.tolerance, p.tolerance + p.softness, d)
            })
        } else if p.constant >= 0.0 {
            Image::filled(w, h, 1, &[p.constant.max(0.0)])
        } else {
            Image::from_fn_gray(w, h, |x, y| {
                let px = color.pixel(x, y);
                let (_, s, v) = rgb_to_hsv(px[0], px[1], px[2]);
                let bright = smoothstep(p.value_threshold - p.softness, p.value_threshold + p.softness, v);
                let gray = 1.0 - smoothstep(p.saturation_max - p.softness, p.saturation_max + p.softness, s);
                bright * gray
            })
        };
        let out = if p.invert { out.map(|v| 1.0 - v) } else { out };
        Ok(Ports::single("metallic", out.with_kind(MapKind::Metallic)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SpecularParams {
    /// F0 reflectance of dielectrics (0.04 = 4%, typical for most non-metals).
    #[schemars(range(min = 0.0, max = 0.16))]
    pub dielectric_f0: f32,
}

impl Default for SpecularParams {
    fn default() -> Self {
        Self { dielectric_f0: 0.04 }
    }
}

#[generator]
#[derive(Default)]
pub struct SpecularFromColor;

impl TypedGenerator for SpecularFromColor {
    type Params = SpecularParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("specular.from_color", 1, "Specular (F0) from color", Category::Material)
            .description("Specular/glossiness-workflow F0 color: dielectric F0 for non-metals, albedo for metals.")
            .alias("specular")
            .input(PortSpec::image("image").kind(MapKind::BaseColor).required())
            .input(PortSpec::image("metallic").kind(MapKind::Metallic))
            .output(PortSpec::image("specular").kind(MapKind::Specular).required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let color = inputs.image("image")?.to_linear().to_channels(3);
        let metal = inputs.opt_image("metallic").map(|m| m.to_channels(1));
        if let Some(m) = &metal {
            m.ensure_same_size(&color)?;
        }
        let mut out = Image::from_fn(color.width(), color.height(), 3, |x, y, px| {
            let m = metal.as_ref().map(|m| m.get(x, y, 0)).unwrap_or(0.0);
            for (c, v) in px.iter_mut().enumerate() {
                *v = p.dielectric_f0 * (1.0 - m) + color.get(x, y, c) * m;
            }
        });
        out.kind = MapKind::Specular;
        out.color_space = sigmaray_core::ColorSpace::Linear;
        Ok(Ports::single("specular", out))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct DelightParams {
    /// Strength of the large-scale lighting removal.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub flatten: f32,
    /// Size of the lighting gradient removed, as a fraction of the image size.
    #[schemars(range(min = 0.01, max = 0.5))]
    pub radius: f32,
    /// Brighten baked shadows.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub shadow_lift: f32,
    /// Darken baked highlights.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub highlight_compress: f32,
    /// Optional BYOK provider id ("openai", "stability", ...) for AI delighting. Empty = algorithmic.
    #[schemars(extend("x-ui" = {"widget": "provider", "group": "AI"}))]
    pub provider: String,
    pub tileable: bool,
}

impl Default for DelightParams {
    fn default() -> Self {
        Self { flatten: 0.8, radius: 0.12, shadow_lift: 0.4, highlight_compress: 0.3, provider: String::new(), tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct AlbedoDelight;

pub fn delight(color: &Image, p: &DelightParams) -> Image {
    let lin = color.to_linear().to_channels(3);
    let wrap = wrap_of(p.tileable);
    let lum = lin.luminance();
    let sigma = (lin.width().max(lin.height()) as f32 * p.radius).max(1.0);
    let low = gaussian_blur(&lum, sigma, wrap);
    let mean = lum.mean().max(1e-4);
    let mut out = Image::from_fn(lin.width(), lin.height(), 3, |x, y, px| {
        let l = lum.get(x, y, 0).max(1e-5);
        let gain_flat = mean / low.get(x, y, 0).max(1e-4);
        let mut gain = 1.0 + (gain_flat - 1.0) * p.flatten;
        let nl = l * gain / mean;
        // Tone curve around the mean: lift darks, compress brights.
        let tone = if nl < 1.0 { 1.0 + (1.0 / nl.max(0.05) - 1.0) * p.shadow_lift * 0.5 * (1.0 - nl) } else { 1.0 / (1.0 + (nl - 1.0) * p.highlight_compress) };
        gain *= tone;
        for (c, v) in px.iter_mut().enumerate() {
            *v = (lin.get(x, y, c) * gain).clamp(0.0, 1.0);
        }
    });
    out.kind = MapKind::Albedo;
    out.color_space = sigmaray_core::ColorSpace::Linear;
    // Keep the overall brightness of the source.
    let ratio = mean / luminance_mean(&out).max(1e-5);
    out.map_inplace(|v| (v * ratio).clamp(0.0, 1.0));
    out
}

fn luminance_mean(img: &Image) -> f32 {
    let n = img.pixel_count().max(1) as f64;
    let mut s = 0.0f64;
    for px in img.data().chunks_exact(img.channels() as usize) {
        s += luminance(px[0], px[1], px[2]) as f64;
    }
    (s / n) as f32
}

impl TypedGenerator for AlbedoDelight {
    type Params = DelightParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("albedo.delight", 1, "Delight albedo", Category::Material)
            .description(
                "Removes baked lighting from a photo texture: flattens large-scale shading, lifts shadows and compresses highlights. Optional AI delighting via a BYOK provider.",
            )
            .alias("delight")
            .alias("albedo")
            .input(PortSpec::image("image").kind(MapKind::BaseColor).required())
            .output(PortSpec::image("albedo").kind(MapKind::Albedo).required())
            .tiling()
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let color = inputs.image("image")?;
        if !p.provider.is_empty() {
            ctx.progress(0.2, "requesting AI delighting");
            let req = ImageEditRequest {
                image: color.as_ref().clone(),
                mask: None,
                prompt: "Remove all lighting, shadows and highlights from this texture. Output a flat, evenly lit albedo/base color texture with identical layout, detail and colors. No perspective change.".into(),
                model: None,
            };
            let out = ctx.providers().edit_image(&p.provider, &req)?;
            let out = imgproc::resize(&out, color.width(), color.height(), imgproc::Filter::Auto, Wrap::Clamp);
            return Ok(Ports::single("albedo", out.with_kind(MapKind::Albedo).with_color_space(sigmaray_core::ColorSpace::Srgb)));
        }
        Ok(Ports::single("albedo", delight(color, &p)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metallic(img: Image, params: serde_json::Value) -> Vec<f32> {
        let g = sigmaray_sdk::Typed::new(MetallicFromColor);
        let out = sigmaray_sdk::Generator::run(&g, &mut RunContext::new(), Ports::single("image", img), params).unwrap();
        let m = out.image("metallic").unwrap();
        (0..m.width()).map(|x| m.get(x, 0, 0)).collect()
    }

    #[test]
    fn color_select_with_tolerance_and_invert() {
        let colors = [[1.0, 0.0, 0.0], [0.95, 0.05, 0.0], [0.0, 0.0, 1.0]];
        let img = Image::from_fn(3, 1, 3, |x, _, px| px.copy_from_slice(&colors[x as usize])).with_color_space(sigmaray_core::ColorSpace::Srgb);
        let p = serde_json::json!({ "color_select": true, "select_color": "#FF0000", "tolerance": 0.1, "softness": 0.0 });
        assert_eq!(metallic(img.clone(), p.clone()), vec![1.0, 1.0, 0.0]);
        let mut inv = p;
        inv["invert"] = true.into();
        assert_eq!(metallic(img, inv), vec![0.0, 0.0, 1.0]);
    }
}
