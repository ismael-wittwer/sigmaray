//! Height and displacement generators.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use sigmaray_core::imgproc::{self, frequency_bands, gaussian_blur};
use sigmaray_sdk::prelude::*;

use crate::common::{NormalFormat, decode_normal, percentile_normalize, res_scale, wrap_of};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct HeightFromColorParams {
    /// Local AI depth model id (e.g. "depth-anything-v2-small"). Empty = algorithm only.
    #[schemars(extend("x-ui" = {"widget": "model", "task": "depth", "group": "AI"}))]
    pub ai_model: String,
    /// How much of the large-scale shape comes from the AI depth estimate (0..1).
    #[schemars(range(min = 0.0, max = 1.0), extend("x-ui" = {"group": "AI"}))]
    pub ai_weight: f32,
    /// Weight of fine surface detail (pores, grain).
    #[schemars(range(min = 0.0, max = 2.0), extend("x-ui" = {"group": "Detail"}))]
    pub fine: f32,
    /// Weight of medium detail (cracks, stones).
    #[schemars(range(min = 0.0, max = 2.0), extend("x-ui" = {"group": "Detail"}))]
    pub medium: f32,
    /// Weight of large forms.
    #[schemars(range(min = 0.0, max = 2.0), extend("x-ui" = {"group": "Detail"}))]
    pub large: f32,
    /// Remove baked-in lighting gradients from the color before deriving height.
    pub delight: bool,
    /// Invert the result (dark = high).
    pub invert: bool,
    /// Contrast adjustment of the final height (-1..1).
    #[schemars(range(min = -1.0, max = 1.0))]
    pub contrast: f32,
    /// Final smoothing in pixels at 1024 px.
    #[schemars(range(min = 0.0, max = 8.0))]
    pub blur: f32,
    /// Treat the texture as tileable (wrap-around filtering).
    pub tileable: bool,
}

impl Default for HeightFromColorParams {
    fn default() -> Self {
        Self { ai_model: String::new(), ai_weight: 0.6, fine: 0.6, medium: 1.0, large: 0.8, delight: true, invert: false, contrast: 0.0, blur: 0.0, tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct HeightFromColor;

impl HeightFromColor {
    pub const ID: &'static str = "height.from_color";
}

/// Luminance-based height (frequency-weighted), shared by several generators.
pub fn algorithmic_height(color: &Image, p: &HeightFromColorParams) -> Image {
    let wrap = wrap_of(p.tileable);
    let mut lum = color.luminance();
    if p.delight {
        lum = delight_luminance(&lum, wrap);
    }
    let levels = ((color.width().max(color.height()) as f32).log2() as usize).clamp(4, 8) - 2;
    let bands = frequency_bands(&lum, levels, wrap);
    let n = bands.len();
    let weight = |i: usize| -> f32 {
        let t = i as f32 / (n - 1).max(1) as f32;
        if t < 0.34 {
            p.fine
        } else if t < 0.67 {
            p.medium
        } else {
            p.large
        }
    };
    let mut h = Image::new(color.width(), color.height(), 1);
    for (i, b) in bands.iter().enumerate() {
        let w = weight(i);
        if w != 0.0 {
            h = h.zip_map(b, |a, b| a + b * w).expect("same size");
        }
    }
    h
}

/// Divide out low-frequency lighting variation while keeping the average brightness.
pub fn delight_luminance(lum: &Image, wrap: Wrap) -> Image {
    let sigma = lum.width().max(lum.height()) as f32 / 16.0;
    let low = gaussian_blur(lum, sigma, wrap);
    let mean = lum.mean().max(1e-4);
    lum.zip_map(&low, |v, l| v / l.max(1e-3) * mean).expect("same size")
}

fn finish_height(mut h: Image, p: &HeightFromColorParams, wrap: Wrap) -> Image {
    if p.invert {
        h.map_inplace(|v| -v);
    }
    let mut h = percentile_normalize(&h, 0.005, 0.995);
    if p.contrast != 0.0 {
        h.map_inplace(|v| imgproc::contrast(v, p.contrast, 0.5).clamp(0.0, 1.0));
    }
    if p.blur > 0.0 {
        h = gaussian_blur(&h, p.blur * res_scale(&h), wrap);
    }
    h.with_kind(MapKind::Height)
}

impl TypedGenerator for HeightFromColor {
    type Params = HeightFromColorParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new(Self::ID, 1, "Height from color", Category::Height)
            .description(
                "Derives a height map from a color/albedo texture by frequency-weighted luminance analysis, optionally guided by a local AI depth model for large-scale shape.",
            )
            .alias("height")
            .input(PortSpec::image("image").kind(MapKind::BaseColor).required().doc("Color texture"))
            .output(PortSpec::image("height").kind(MapKind::Height).required())
            .tiling()
            .example("Height from a photo", "sigmaray height brick.jpg -o out/")
            .example("Height with AI depth", "sigmaray height brick.jpg --ai-model depth-anything-v2-small -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let color = inputs.image("image")?;
        let wrap = wrap_of(p.tileable);
        ctx.progress(0.1, "analysing luminance");
        let mut h = algorithmic_height(color, &p);
        ctx.check_cancelled()?;

        if !p.ai_model.is_empty() && p.ai_weight > 0.0 {
            ctx.progress(0.4, "estimating depth");
            let out = ctx.call("ai.depth", Ports::single("image", color.clone()), serde_json::json!({ "model": p.ai_model, "tileable": p.tileable }))?;
            let depth = out.image("depth")?;
            let depth = imgproc::resize(depth, color.width(), color.height(), imgproc::Filter::Auto, wrap).normalized();
            // Large-scale shape from depth, detail from luminance.
            let sigma = color.width().max(color.height()) as f32 / 64.0;
            let depth_low = gaussian_blur(&depth, sigma, wrap);
            let detail_norm = percentile_normalize(&h, 0.005, 0.995).map(|v| v - 0.5);
            let w = p.ai_weight;
            h = depth_low.zip_map(&detail_norm, |d, l| d * w * 2.0 + l * (1.0 - w * 0.5)).expect("same size");
        }
        ctx.progress(0.9, "finishing");
        Ok(Ports::single("height", finish_height(h, &p, wrap)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct HeightFromNormalParams {
    /// Convention of the input normal map.
    pub format: NormalFormat,
    /// Height range scale before normalization.
    #[schemars(range(min = 0.01, max = 10.0))]
    pub strength: f32,
    /// Normalize the output to 0..1.
    pub normalize: bool,
}

impl Default for HeightFromNormalParams {
    fn default() -> Self {
        Self { format: NormalFormat::Opengl, strength: 1.0, normalize: true }
    }
}

#[generator]
#[derive(Default)]
pub struct HeightFromNormal;

/// Integrate a tangent-space normal map into a height field by solving the Poisson equation in
/// the Fourier domain (periodic boundaries, ideal for tileable textures).
pub fn integrate_normals(normal: &Image, y_sign: f32) -> Image {
    let (w, h) = normal.dims();
    let (wu, hu) = (w as usize, h as usize);
    let mut gx = vec![Complex32::new(0.0, 0.0); wu * hu];
    let mut gy = vec![Complex32::new(0.0, 0.0); wu * hu];
    for y in 0..h {
        for x in 0..w {
            let n = decode_normal(normal.pixel(x, y));
            let nz = n.z.max(0.05);
            let i = y as usize * wu + x as usize;
            gx[i].re = -n.x / nz;
            gy[i].re = n.y / nz * y_sign;
        }
    }
    let mut planner = FftPlanner::<f32>::new();
    fft2d(&mut planner, &mut gx, wu, hu, false);
    fft2d(&mut planner, &mut gy, wu, hu, false);
    let mut hf = vec![Complex32::new(0.0, 0.0); wu * hu];
    let freq = |k: usize, n: usize| -> f32 {
        let k = if k <= n / 2 { k as f32 } else { k as f32 - n as f32 };
        2.0 * std::f32::consts::PI * k / n as f32
    };
    for ky in 0..hu {
        let wy = freq(ky, hu);
        for kx in 0..wu {
            let wx = freq(kx, wu);
            let d = wx * wx + wy * wy;
            let i = ky * wu + kx;
            if d < 1e-12 {
                continue;
            }
            // H = -i (wx Gx + wy Gy) / (wx^2 + wy^2)
            let num = gx[i] * wx + gy[i] * wy;
            hf[i] = Complex32::new(num.im, -num.re) / d;
        }
    }
    fft2d(&mut planner, &mut hf, wu, hu, true);
    let norm = 1.0 / (wu * hu) as f32;
    let data: Vec<f32> = hf.iter().map(|c| c.re * norm).collect();
    Image::from_vec(w, h, 1, data).expect("consistent size").with_kind(MapKind::Height)
}

fn fft2d(planner: &mut FftPlanner<f32>, data: &mut [Complex32], w: usize, h: usize, inverse: bool) {
    let row = if inverse { planner.plan_fft_inverse(w) } else { planner.plan_fft_forward(w) };
    for r in data.chunks_exact_mut(w) {
        row.process(r);
    }
    let col = if inverse { planner.plan_fft_inverse(h) } else { planner.plan_fft_forward(h) };
    let mut buf = vec![Complex32::new(0.0, 0.0); h];
    for x in 0..w {
        for y in 0..h {
            buf[y] = data[y * w + x];
        }
        col.process(&mut buf);
        for y in 0..h {
            data[y * w + x] = buf[y];
        }
    }
}

impl TypedGenerator for HeightFromNormal {
    type Params = HeightFromNormalParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("height.from_normal", 1, "Height from normal", Category::Height)
            .description("Reconstructs height from a tangent-space normal map with an FFT Poisson solver.")
            .input(PortSpec::image("normal").kind(MapKind::Normal).required())
            .output(PortSpec::image("height").kind(MapKind::Height).required())
            .tiling()
            .example("Recover height", "sigmaray height.from_normal n.png -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let n = inputs.image("normal")?.to_channels(3);
        ctx.progress(0.2, "integrating normals");
        let mut h = integrate_normals(&n, p.format.y_sign());
        h.map_inplace(|v| v * p.strength);
        if p.normalize {
            h = h.normalized().with_kind(MapKind::Height);
        }
        Ok(Ports::single("height", h))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct DisplacementParams {
    /// Height value that maps to zero displacement.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub mid_level: f32,
    /// Displacement scale in scene units for a full 0..1 height range.
    #[schemars(range(min = 0.0, max = 10.0))]
    pub scale: f32,
    /// Pre-blur to remove stair-stepping from 8-bit sources (pixels at 1024 px).
    #[schemars(range(min = 0.0, max = 8.0))]
    pub smooth: f32,
    pub tileable: bool,
}

impl Default for DisplacementParams {
    fn default() -> Self {
        Self { mid_level: 0.5, scale: 1.0, smooth: 0.5, tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct DisplacementFromHeight;

impl TypedGenerator for DisplacementFromHeight {
    type Params = DisplacementParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("displacement.from_height", 1, "Displacement from height", Category::Height)
            .description("Produces a 32-bit float displacement map (signed, in scene units) plus mid-level/scale metadata that exporters write to a sidecar JSON file.")
            .alias("displacement")
            .input(PortSpec::image("height").kind(MapKind::Height).required())
            .output(PortSpec::image("displacement").kind(MapKind::Displacement).required())
            .output(PortSpec::json("metadata").doc("{ mid_level, scale } for renderer setup"))
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let h = inputs.image("height")?.to_channels(1);
        let h = if p.smooth > 0.0 { gaussian_blur(&h, p.smooth * res_scale(&h), wrap_of(p.tileable)) } else { h };
        let d = h.map(|v| (v - p.mid_level) * p.scale).with_kind(MapKind::Displacement);
        Ok(Ports::single("displacement", d).with("metadata", serde_json::json!({ "mid_level": p.mid_level, "scale": p.scale, "encoding": "signed_scene_units" })))
    }
}
