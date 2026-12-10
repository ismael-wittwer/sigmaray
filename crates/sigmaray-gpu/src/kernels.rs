//! Built-in WGSL kernels and typed wrappers around them.

use sigmaray_core::{Error, Image, MapKind, Result, Wrap};

use crate::{Dispatch, GpuBuffer, GpuContext};

pub const NORMAL_FROM_HEIGHT: &str = include_str!("../kernels/normal_from_height.wgsl");
pub const HORIZON_AO: &str = include_str!("../kernels/horizon_ao.wgsl");
pub const TRACE: &str = concat!(include_str!("../kernels/bvh_common.wgsl"), include_str!("../kernels/trace.wgsl"));
pub const OCCLUSION: &str = concat!(include_str!("../kernels/bvh_common.wgsl"), include_str!("../kernels/occlusion.wgsl"));

fn wrap_flag(w: Wrap) -> f32 {
    match w {
        Wrap::Repeat => 0.0,
        Wrap::Clamp => 1.0,
    }
}

/// Tangent-space normal map from a single-channel height map.
/// `kernel`: 0 = Sobel, 1 = Scharr, 2 = central difference. `y_sign`: +1 OpenGL, -1 DirectX.
pub fn normal_from_height(ctx: &GpuContext, height: &Image, strength: f32, kernel: u32, y_sign: f32, wrap: Wrap) -> Result<Image> {
    let h = height.to_channels(1);
    let (w, hh) = h.dims();
    let out = ctx.dispatch(&Dispatch {
        key: "builtin/normal_from_height",
        source: NORMAL_FROM_HEIGHT,
        width: w,
        height: hh,
        count: w * hh,
        extra: 0,
        params: &[strength, kernel as f32, y_sign, wrap_flag(wrap)],
        inputs: &[h.data()],
        output_len: (w * hh * 3) as usize,
    })?;
    Ok(Image::from_vec(w, hh, 3, out)?.with_kind(MapKind::Normal))
}

/// Horizon-based ambient occlusion from a height map.
/// `depth_px` is the height range expressed in pixels.
pub fn horizon_ao(ctx: &GpuContext, height: &Image, radius_px: f32, directions: u32, steps: u32, depth_px: f32, wrap: Wrap) -> Result<Image> {
    let h = height.to_channels(1);
    let (w, hh) = h.dims();
    let out = ctx.dispatch(&Dispatch {
        key: "builtin/horizon_ao",
        source: HORIZON_AO,
        width: w,
        height: hh,
        count: w * hh,
        extra: 0,
        params: &[radius_px, directions as f32, steps as f32, depth_px, wrap_flag(wrap)],
        inputs: &[h.data()],
        output_len: (w * hh) as usize,
    })?;
    Ok(Image::from_vec(w, hh, 1, out)?.with_kind(MapKind::AmbientOcclusion))
}

/// One ray-triangle intersection result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Ray parameter of the hit, or negative for a miss.
    pub t: f32,
    pub triangle: u32,
    pub u: f32,
    pub v: f32,
}

const TRACE_ROW: u32 = 2048;

/// Trace rays against a flattened BVH on the GPU.
///
/// * `nodes`: 8 floats per node (`min.xyz`, `left_or_first` bits, `max.xyz`, `count` bits).
/// * `triangles`: 9 floats per triangle, in BVH order.
/// * `rays`: 8 floats per ray (`origin.xyz`, `tmin`, `dir.xyz`, `tmax`).
pub fn trace(ctx: &GpuContext, nodes: &[f32], triangles: &[f32], rays: &[f32], any_hit: bool) -> Result<Vec<Hit>> {
    trace_resident(ctx, &ctx.upload(nodes)?, &ctx.upload(triangles)?, rays, any_hit)
}

/// [`trace`] against a BVH already uploaded with [`GpuContext::upload`].
pub fn trace_resident(ctx: &GpuContext, nodes: &GpuBuffer, triangles: &GpuBuffer, rays: &[f32], any_hit: bool) -> Result<Vec<Hit>> {
    if !rays.len().is_multiple_of(8) {
        return Err(Error::input("ray buffer must contain 8 floats per ray"));
    }
    let count = (rays.len() / 8) as u32;
    if count == 0 {
        return Ok(Vec::new());
    }
    let width = count.min(TRACE_ROW);
    let height = count.div_ceil(TRACE_ROW);
    let out = ctx.dispatch_resident(
        &Dispatch {
            key: "builtin/trace",
            source: TRACE,
            width,
            height,
            count,
            extra: 0,
            params: &[if any_hit { 1.0 } else { 0.0 }],
            inputs: &[rays],
            output_len: count as usize * 4,
        },
        &[nodes, triangles],
    )?;
    Ok(out.as_chunks::<4>().0.iter().map(|c| Hit { t: c[0], triangle: c[1].to_bits(), u: c[2], v: c[3] }).collect())
}

/// What [`occlusion`] measures per sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OcclusionParams {
    pub rays: u32,
    /// Trace into the surface (thickness) instead of away from it (ambient occlusion).
    pub thickness: bool,
    /// Treat the plane `y = ground_y` as an occluder (ambient occlusion only).
    pub ground: Option<f32>,
    /// Offset of the ray origins along the normal, against self-intersection.
    pub bias: f32,
}

/// Cosine-weighted hemisphere rays per sample against a flattened BVH.
///
/// * `samples`: 8 floats per sample (`origin.xyz`, `max_dist`, `normal.xyz`, `seed` bits).
/// * returns 4 floats per sample: ambient occlusion gives (visibility, unnormalised bent normal),
///   thickness gives (mean hit distance / `max_dist`, 0, 0, 0).
pub fn occlusion(ctx: &GpuContext, nodes: &[f32], triangles: &[f32], samples: &[f32], p: &OcclusionParams) -> Result<Vec<f32>> {
    occlusion_resident(ctx, &ctx.upload(nodes)?, &ctx.upload(triangles)?, samples, p)
}

/// [`occlusion`] against a BVH already uploaded with [`GpuContext::upload`].
pub fn occlusion_resident(ctx: &GpuContext, nodes: &GpuBuffer, triangles: &GpuBuffer, samples: &[f32], p: &OcclusionParams) -> Result<Vec<f32>> {
    if !samples.len().is_multiple_of(8) {
        return Err(Error::input("sample buffer must contain 8 floats per sample"));
    }
    let count = (samples.len() / 8) as u32;
    if count == 0 {
        return Ok(Vec::new());
    }
    ctx.dispatch_resident(
        &Dispatch {
            key: "builtin/occlusion",
            source: OCCLUSION,
            width: count.min(TRACE_ROW),
            height: count.div_ceil(TRACE_ROW),
            count,
            extra: 0,
            params: &[p.rays as f32, if p.thickness { 1.0 } else { 0.0 }, if p.ground.is_some() { 1.0 } else { 0.0 }, p.ground.unwrap_or(0.0), p.bias],
            inputs: &[samples],
            output_len: count as usize * 4,
        },
        &[nodes, triangles],
    )
}
