//! Helpers shared by the built-in generators.

use glam::Vec3;
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sigmaray_core::imgproc::GradientKernel;
use sigmaray_core::{Image, MapKind, Wrap};

/// Edge handling exposed to users as a boolean.
pub fn wrap_of(tileable: bool) -> Wrap {
    if tileable { Wrap::Repeat } else { Wrap::Clamp }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum NormalFormat {
    /// Green channel up (Blender, Unity, Godot, glTF).
    #[default]
    Opengl,
    /// Green channel down (Unreal, 3ds Max, Substance DirectX).
    Directx,
}

impl NormalFormat {
    pub fn y_sign(self) -> f32 {
        match self {
            NormalFormat::Opengl => 1.0,
            NormalFormat::Directx => -1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum Kernel {
    #[default]
    Sobel,
    Scharr,
    Central,
}

impl Kernel {
    pub fn gradient(self) -> GradientKernel {
        match self {
            Kernel::Sobel => GradientKernel::Sobel,
            Kernel::Scharr => GradientKernel::Scharr,
            Kernel::Central => GradientKernel::CentralDifference,
        }
    }
    pub fn gpu_index(self) -> u32 {
        match self {
            Kernel::Sobel => 0,
            Kernel::Scharr => 1,
            Kernel::Central => 2,
        }
    }
}

#[inline]
pub fn decode_normal(px: &[f32]) -> Vec3 {
    Vec3::new(px[0] * 2.0 - 1.0, px[1] * 2.0 - 1.0, px[2] * 2.0 - 1.0).normalize_or(Vec3::Z)
}

#[inline]
pub fn encode_normal(n: Vec3, out: &mut [f32]) {
    let n = n.normalize_or(Vec3::Z);
    out[0] = n.x * 0.5 + 0.5;
    out[1] = n.y * 0.5 + 0.5;
    out[2] = n.z * 0.5 + 0.5;
}

/// Normalize to 0..1 using robust percentiles instead of the absolute min/max.
pub fn percentile_normalize(img: &Image, lo_pct: f32, hi_pct: f32) -> Image {
    let mut vals: Vec<f32> = img.data().to_vec();
    if vals.is_empty() {
        return img.clone();
    }
    vals.par_sort_unstable_by(|a, b| a.total_cmp(b));
    let at = |p: f32| vals[((vals.len() - 1) as f32 * p.clamp(0.0, 1.0)) as usize];
    let (lo, hi) = (at(lo_pct), at(hi_pct));
    let range = (hi - lo).max(1e-8);
    let mut out = img.map(|v| ((v - lo) / range).clamp(0.0, 1.0));
    out.kind = img.kind;
    out.color_space = img.color_space;
    out
}

/// Normals from a height map on CPU, with the same convention as the GPU kernel.
pub fn normals_from_gradients(dx: &Image, dy: &Image, strength: f32, y_sign: f32) -> Image {
    let (w, h) = dx.dims();
    Image::from_fn(w, h, 3, |x, y, px| {
        let n = Vec3::new(-dx.get(x, y, 0) * strength, dy.get(x, y, 0) * strength * y_sign, 1.0);
        encode_normal(n, px);
    })
    .with_kind(MapKind::Normal)
}

/// Scale (in pixels) that makes generator params resolution independent: params are tuned for 1024 px.
pub fn res_scale(img: &Image) -> f32 {
    img.width().max(img.height()) as f32 / 1024.0
}
