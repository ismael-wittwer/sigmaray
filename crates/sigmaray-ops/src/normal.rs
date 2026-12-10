//! Normal map generators.

use glam::Vec3;
use sigmaray_core::imgproc::{gaussian_blur, gradient};
use sigmaray_sdk::prelude::*;

use crate::common::{Kernel, NormalFormat, decode_normal, encode_normal, normals_from_gradients, res_scale, wrap_of};
use crate::height::{HeightFromColorParams, algorithmic_height};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct NormalFromHeightParams {
    /// Overall bump strength.
    #[schemars(range(min = 0.0, max = 20.0))]
    pub strength: f32,
    /// Weight of fine detail (full resolution gradients).
    #[schemars(range(min = 0.0, max = 2.0), extend("x-ui" = {"group": "Detail"}))]
    pub fine: f32,
    /// Weight of medium-scale gradients.
    #[schemars(range(min = 0.0, max = 2.0), extend("x-ui" = {"group": "Detail"}))]
    pub medium: f32,
    /// Weight of large-scale gradients.
    #[schemars(range(min = 0.0, max = 2.0), extend("x-ui" = {"group": "Detail"}))]
    pub large: f32,
    pub kernel: Kernel,
    pub format: NormalFormat,
    pub invert_height: bool,
    pub tileable: bool,
}

impl Default for NormalFromHeightParams {
    fn default() -> Self {
        Self { strength: 1.0, fine: 1.0, medium: 0.0, large: 0.0, kernel: Kernel::Sobel, format: NormalFormat::Opengl, invert_height: false, tileable: true }
    }
}

/// Multi-scale normals from height. Uses the GPU for the single-scale case when available.
pub fn normal_from_height(ctx: &RunContext, height: &Image, p: &NormalFromHeightParams) -> Image {
    let wrap = wrap_of(p.tileable);
    let mut h = height.to_channels(1);
    if p.invert_height {
        h.map_inplace(|v| 1.0 - v);
    }
    let strength = p.strength * 32.0 * res_scale(&h);
    let single_scale = p.medium == 0.0 && p.large == 0.0;
    if single_scale && let Some(gpu) = ctx.gpu() {
        match sigmaray_gpu::kernels::normal_from_height(gpu, &h, strength * p.fine, p.kernel.gpu_index(), p.format.y_sign(), wrap) {
            Ok(n) => return n,
            Err(e) => tracing::warn!("GPU normal generation failed, falling back to CPU: {e}"),
        }
    }
    let (w, hh) = h.dims();
    let mut gx = Image::new(w, hh, 1);
    let mut gy = Image::new(w, hh, 1);
    let scales = [(p.fine, 0.0f32), (p.medium, 2.0), (p.large, 6.0)];
    for (weight, sigma) in scales {
        if weight == 0.0 {
            continue;
        }
        let src = if sigma > 0.0 { gaussian_blur(&h, sigma * res_scale(&h).max(0.25), wrap) } else { h.clone() };
        let (dx, dy) = gradient(&src, p.kernel.gradient(), wrap);
        // Blurred gradients are weaker; compensate so weights stay comparable.
        let comp = 1.0 + sigma * 0.5;
        gx = gx.zip_map(&dx, |a, b| a + b * weight * comp).expect("same size");
        gy = gy.zip_map(&dy, |a, b| a + b * weight * comp).expect("same size");
    }
    normals_from_gradients(&gx, &gy, strength, p.format.y_sign())
}

#[generator]
#[derive(Default)]
pub struct NormalFromHeight;

impl TypedGenerator for NormalFromHeight {
    type Params = NormalFromHeightParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("normal.from_height", 1, "Normal from height", Category::Normal)
            .description("Tangent-space normal map from a height map using multi-scale Sobel/Scharr gradients (GPU accelerated).")
            .alias("normal")
            .input(PortSpec::image("height").kind(MapKind::Height).required())
            .output(PortSpec::image("normal").kind(MapKind::Normal).required())
            .capability(Capability::Gpu)
            .tiling()
            .example("OpenGL normal map", "sigmaray normal height.png -o out/")
            .example("DirectX normal map for Unreal", "sigmaray normal height.png --format directx --strength 2 -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let h = inputs.image("height")?;
        Ok(Ports::single("normal", normal_from_height(ctx, h, &p)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct NormalFromColorParams {
    #[schemars(range(min = 0.0, max = 20.0))]
    pub strength: f32,
    #[schemars(range(min = 0.0, max = 2.0), extend("x-ui" = {"group": "Detail"}))]
    pub fine: f32,
    #[schemars(range(min = 0.0, max = 2.0), extend("x-ui" = {"group": "Detail"}))]
    pub medium: f32,
    #[schemars(range(min = 0.0, max = 2.0), extend("x-ui" = {"group": "Detail"}))]
    pub large: f32,
    pub format: NormalFormat,
    pub invert: bool,
    pub tileable: bool,
}

impl Default for NormalFromColorParams {
    fn default() -> Self {
        Self { strength: 1.0, fine: 0.8, medium: 1.0, large: 0.5, format: NormalFormat::Opengl, invert: false, tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct NormalFromColor;

impl TypedGenerator for NormalFromColor {
    type Params = NormalFromColorParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("normal.from_color", 1, "Normal from color", Category::Normal)
            .description("Direct color-to-normal conversion: derives an intermediate height from luminance, then computes normals.")
            .input(PortSpec::image("image").kind(MapKind::BaseColor).required())
            .output(PortSpec::image("normal").kind(MapKind::Normal).required())
            .output(PortSpec::image("height").kind(MapKind::Height))
            .capability(Capability::Gpu)
            .tiling()
            .example("Normal map straight from a photo", "sigmaray normal.from_color wood.jpg -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let color = inputs.image("image")?;
        let hp = HeightFromColorParams { fine: p.fine, medium: p.medium, large: p.large, invert: p.invert, tileable: p.tileable, ..Default::default() };
        let h = crate::common::percentile_normalize(&algorithmic_height(color, &hp), 0.005, 0.995).with_kind(MapKind::Height);
        ctx.check_cancelled()?;
        let np = NormalFromHeightParams { strength: p.strength, format: p.format, tileable: p.tileable, ..Default::default() };
        let n = normal_from_height(ctx, &h, &np);
        Ok(Ports::single("normal", n).with("height", h))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct NormalBlendParams {
    /// Strength of the detail normal.
    #[schemars(range(min = 0.0, max = 2.0))]
    pub detail_strength: f32,
}

impl Default for NormalBlendParams {
    fn default() -> Self {
        Self { detail_strength: 1.0 }
    }
}

#[generator]
#[derive(Default)]
pub struct NormalBlend;

/// Reoriented Normal Mapping blend (Barré-Brisebois & Hill).
pub fn rnm_blend(base: Vec3, detail: Vec3) -> Vec3 {
    let t = base + Vec3::Z;
    let u = detail * Vec3::new(-1.0, -1.0, 1.0);
    (t * t.dot(u) / t.z - u).normalize_or(Vec3::Z)
}

impl TypedGenerator for NormalBlend {
    type Params = NormalBlendParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("normal.blend", 1, "Blend normals", Category::Normal)
            .description("Combines a base and a detail normal map with Reoriented Normal Mapping.")
            .input(PortSpec::image("base").kind(MapKind::Normal).required())
            .input(PortSpec::image("detail").kind(MapKind::Normal).required())
            .output(PortSpec::image("normal").kind(MapKind::Normal).required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let base = inputs.image("base")?.to_channels(3);
        let detail = inputs.image("detail")?.to_channels(3);
        base.ensure_same_size(&detail)?;
        let s = p.detail_strength;
        let out = Image::from_fn(base.width(), base.height(), 3, |x, y, px| {
            let b = decode_normal(base.pixel(x, y));
            let mut d = decode_normal(detail.pixel(x, y));
            d = Vec3::new(d.x * s, d.y * s, d.z).normalize_or(Vec3::Z);
            encode_normal(rnm_blend(b, d), px);
        })
        .with_kind(MapKind::Normal);
        Ok(Ports::single("normal", out))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(default)]
pub struct NormalConvertParams {
    /// Flip the green channel (OpenGL <-> DirectX).
    pub flip_green: bool,
    /// Flip the red channel.
    pub flip_red: bool,
    /// Scale the XY tilt (1 = unchanged).
    #[schemars(range(min = 0.0, max = 4.0))]
    pub intensity: Option<f32>,
}

#[generator]
#[derive(Default)]
pub struct NormalConvert;

impl TypedGenerator for NormalConvert {
    type Params = NormalConvertParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("normal.convert", 1, "Convert normal map", Category::Normal)
            .description("Flips channels between OpenGL and DirectX conventions, rescales intensity and renormalizes.")
            .input(PortSpec::image("normal").kind(MapKind::Normal).required())
            .output(PortSpec::image("normal").kind(MapKind::Normal).required())
            .tiling()
            .example("OpenGL to DirectX", "sigmaray normal.convert n.png --flip-green -o out/")
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let n = inputs.image("normal")?.to_channels(3);
        let k = p.intensity.unwrap_or(1.0);
        let out = Image::from_fn(n.width(), n.height(), 3, |x, y, px| {
            let mut v = decode_normal(n.pixel(x, y));
            if p.flip_green {
                v.y = -v.y;
            }
            if p.flip_red {
                v.x = -v.x;
            }
            v = Vec3::new(v.x * k, v.y * k, v.z);
            encode_normal(v, px);
        })
        .with_kind(MapKind::Normal);
        Ok(Ports::single("normal", out))
    }
}
