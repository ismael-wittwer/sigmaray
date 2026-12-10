//! Ambient occlusion, cavity and curvature from height.

use rayon::prelude::*;
use sigmaray_core::imgproc::gaussian_blur;
use sigmaray_sdk::prelude::*;

use crate::common::{res_scale, wrap_of};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AoParams {
    /// Search radius in pixels at 1024 px.
    #[schemars(range(min = 1.0, max = 128.0))]
    pub radius: f32,
    /// Height range expressed in pixels at 1024 px (how tall the surface is).
    #[schemars(range(min = 1.0, max = 256.0))]
    pub depth: f32,
    /// Number of horizon directions.
    #[schemars(range(min = 4, max = 32))]
    pub directions: u32,
    /// Samples per direction.
    #[schemars(range(min = 2, max = 64))]
    pub steps: u32,
    /// Contrast exponent applied to the result.
    #[schemars(range(min = 0.1, max = 4.0))]
    pub power: f32,
    pub tileable: bool,
}

impl Default for AoParams {
    fn default() -> Self {
        Self { radius: 24.0, depth: 24.0, directions: 12, steps: 12, power: 1.0, tileable: true }
    }
}

/// CPU horizon-based AO, mirrors `horizon_ao.wgsl`.
pub fn horizon_ao_cpu(h: &Image, radius: f32, dirs: u32, steps: u32, depth: f32, wrap: Wrap) -> Image {
    let (w, hh) = h.dims();
    let sample = |x: f32, y: f32| -> f32 {
        let (fx, fy) = (x.floor(), y.floor());
        let (tx, ty) = (x - fx, y - fy);
        let (ix, iy) = (fx as i64, fy as i64);
        let a = h.fetch(ix, iy, 0, wrap) * (1.0 - tx) + h.fetch(ix + 1, iy, 0, wrap) * tx;
        let b = h.fetch(ix, iy + 1, 0, wrap) * (1.0 - tx) + h.fetch(ix + 1, iy + 1, 0, wrap) * tx;
        a * (1.0 - ty) + b * ty
    };
    let hash = |x: u32, y: u32| -> f32 {
        let mut v = x.wrapping_mul(374761393).wrapping_add(y.wrapping_mul(668265263));
        v = (v ^ (v >> 13)).wrapping_mul(1274126177);
        (v & 0xffff) as f32 / 65535.0
    };
    let mut out = Image::new(w, hh, 1);
    out.data_mut().par_chunks_mut(w as usize).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let h0 = h.get(x as u32, y as u32, 0) * depth;
            let jitter = hash(x as u32, y as u32);
            let mut occ = 0.0;
            for d in 0..dirs {
                let a = (d as f32 + jitter) / dirs as f32 * std::f32::consts::TAU;
                let (dx, dy) = (a.cos(), a.sin());
                let mut max_sin: f32 = 0.0;
                for s in 1..=steps {
                    let dist = radius * s as f32 / steps as f32;
                    let hs = sample(x as f32 + dx * dist, y as f32 + dy * dist) * depth;
                    let dh = hs - h0;
                    let sin_e = dh / (dh * dh + dist * dist).sqrt();
                    let falloff = 1.0 - (dist / radius).powi(2) * 0.5;
                    max_sin = max_sin.max(sin_e * falloff);
                }
                occ += max_sin;
            }
            *o = (1.0 - occ / dirs as f32).clamp(0.0, 1.0);
        }
    });
    out
}

#[generator]
#[derive(Default)]
pub struct AoFromHeight;

impl TypedGenerator for AoFromHeight {
    type Params = AoParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("ao.from_height", 1, "Ambient occlusion from height", Category::Occlusion)
            .description("Horizon-based ambient occlusion ray-marched over the height field (GPU accelerated).")
            .alias("ao")
            .input(PortSpec::image("height").kind(MapKind::Height).required())
            .output(PortSpec::image("ao").kind(MapKind::AmbientOcclusion).required())
            .capability(Capability::Gpu)
            .tiling()
            .example("AO from height", "sigmaray ao height.png -o out/")
            .example("Wider, softer AO", "sigmaray ao height.png --radius 64 --power 0.8 -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let h = inputs.image("height")?.to_channels(1).normalized();
        let s = res_scale(&h);
        let (radius, depth) = ((p.radius * s).max(1.0), (p.depth * s).max(0.5));
        let (dirs, steps) = if ctx.is_preview() { (p.directions.min(8), p.steps.min(8)) } else { (p.directions, p.steps) };
        let wrap = wrap_of(p.tileable);
        let mut ao = match ctx.gpu().map(|g| sigmaray_gpu::kernels::horizon_ao(g, &h, radius, dirs, steps, depth, wrap)) {
            Some(Ok(ao)) => ao,
            other => {
                if let Some(Err(e)) = other {
                    tracing::warn!("GPU AO failed, falling back to CPU: {e}");
                }
                horizon_ao_cpu(&h, radius, dirs, steps, depth, wrap)
            }
        };
        if p.power != 1.0 {
            ao.map_inplace(|v| v.powf(p.power));
        }
        Ok(Ports::single("ao", ao.with_kind(MapKind::AmbientOcclusion)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CavityParams {
    /// Size of the features considered cavities (pixels at 1024 px).
    #[schemars(range(min = 0.5, max = 32.0))]
    pub radius: f32,
    #[schemars(range(min = 0.0, max = 10.0))]
    pub strength: f32,
    pub tileable: bool,
}

impl Default for CavityParams {
    fn default() -> Self {
        Self { radius: 4.0, strength: 4.0, tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct CavityFromHeight;

impl TypedGenerator for CavityFromHeight {
    type Params = CavityParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("cavity.from_height", 1, "Cavity from height", Category::Occlusion)
            .description("Small-scale cavity map (high-pass of height). 0.5 = flat, darker = recessed, brighter = raised.")
            .alias("cavity")
            .input(PortSpec::image("height").kind(MapKind::Height).required())
            .output(PortSpec::image("cavity").kind(MapKind::Cavity).required())
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let h = inputs.image("height")?.to_channels(1).normalized();
        let low = gaussian_blur(&h, p.radius * res_scale(&h).max(0.25), wrap_of(p.tileable));
        let c = h.zip_map(&low, |a, b| (0.5 + (a - b) * p.strength).clamp(0.0, 1.0))?.with_kind(MapKind::Cavity);
        Ok(Ports::single("cavity", c))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CurvatureParams {
    /// Scale of the curvature features (pixels at 1024 px).
    #[schemars(range(min = 0.5, max = 16.0))]
    pub radius: f32,
    #[schemars(range(min = 0.0, max = 50.0))]
    pub strength: f32,
    pub tileable: bool,
}

impl Default for CurvatureParams {
    fn default() -> Self {
        Self { radius: 1.5, strength: 12.0, tileable: true }
    }
}

#[generator]
#[derive(Default)]
pub struct CurvatureFromHeight;

impl TypedGenerator for CurvatureFromHeight {
    type Params = CurvatureParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("curvature.from_height", 1, "Curvature from height", Category::Occlusion)
            .description("Mean curvature (negative Laplacian of height). Outputs a combined map (0.5 = flat) and separate convex/concave masks for edge wear and dirt.")
            .alias("curvature")
            .input(PortSpec::image("height").kind(MapKind::Height).required())
            .output(PortSpec::image("curvature").kind(MapKind::Curvature).required())
            .output(PortSpec::image("convex").kind(MapKind::Mask))
            .output(PortSpec::image("concave").kind(MapKind::Mask))
            .tiling()
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let wrap = wrap_of(p.tileable);
        let h = inputs.image("height")?.to_channels(1).normalized();
        let h = gaussian_blur(&h, p.radius * res_scale(&h).max(0.25), wrap);
        let s = p.strength * res_scale(&h).max(0.25) * 10.0;
        let lap = Image::from_fn_gray(h.width(), h.height(), |x, y| {
            let (x, y) = (x as i64, y as i64);
            let c = h.fetch(x, y, 0, wrap);
            h.fetch(x - 1, y, 0, wrap) + h.fetch(x + 1, y, 0, wrap) + h.fetch(x, y - 1, 0, wrap) + h.fetch(x, y + 1, 0, wrap) - 4.0 * c
        });
        let curv = lap.map(|v| (0.5 - v * s).clamp(0.0, 1.0)).with_kind(MapKind::Curvature);
        let convex = curv.map(|v| ((v - 0.5) * 2.0).max(0.0)).with_kind(MapKind::Mask);
        let concave = curv.map(|v| ((0.5 - v) * 2.0).max(0.0)).with_kind(MapKind::Mask);
        Ok(Ports::single("curvature", curv).with("convex", convex).with("concave", concave))
    }
}
