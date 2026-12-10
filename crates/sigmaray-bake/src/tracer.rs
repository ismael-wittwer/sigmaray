//! Ray casting against a [`Bvh`] on the GPU (wgpu compute) with a parallel CPU fallback.
//! Both paths use the same sampling, so results only differ by floating-point rounding.

use std::sync::atomic::{AtomicBool, Ordering};

use glam::Vec3;
use rayon::prelude::*;
use sigmaray_core::Result;
use sigmaray_gpu::kernels::{self, OcclusionParams};
use sigmaray_gpu::{GpuBuffer, GpuContext};

use crate::bvh::{Bvh, Hit, Ray};

/// Rays per GPU dispatch; bounded so a dispatch stays well below driver watchdog limits.
const GPU_RAYS_PER_DISPATCH: usize = 1 << 21;

/// A hemisphere query: origin on the surface, its normal, the ray length and a per-sample seed.
#[derive(Debug, Clone, Copy)]
pub struct OccSample {
    pub origin: Vec3,
    pub max_dist: f32,
    pub normal: Vec3,
    pub seed: u32,
}

pub struct Tracer<'a> {
    bvh: &'a Bvh,
    gpu: Option<(&'a GpuContext, GpuBuffer, GpuBuffer)>,
    gpu_failed: AtomicBool,
}

impl<'a> Tracer<'a> {
    pub fn new(bvh: &'a Bvh, gpu: Option<&'a GpuContext>) -> Self {
        let gpu = gpu.filter(|_| !bvh.is_empty()).and_then(|ctx| {
            let (nodes, tris) = bvh.flatten();
            match (ctx.upload(&nodes), ctx.upload(&tris)) {
                (Ok(n), Ok(t)) => Some((ctx, n, t)),
                (Err(e), _) | (_, Err(e)) => {
                    tracing::warn!("baking on the CPU: {e}");
                    None
                }
            }
        });
        Self { bvh, gpu, gpu_failed: AtomicBool::new(false) }
    }

    /// "gpu" or "cpu" (after a GPU failure, the remaining work runs on the CPU).
    pub fn backend(&self) -> &'static str {
        if self.gpu.is_some() && !self.gpu_failed.load(Ordering::Relaxed) { "gpu" } else { "cpu" }
    }

    fn gpu(&self) -> Option<&(&'a GpuContext, GpuBuffer, GpuBuffer)> {
        self.gpu.as_ref().filter(|_| !self.gpu_failed.load(Ordering::Relaxed))
    }

    fn gpu_error(&self, e: sigmaray_core::Error) {
        tracing::warn!("GPU ray casting failed, continuing on the CPU: {e}");
        self.gpu_failed.store(true, Ordering::Relaxed);
    }

    /// Closest hits, with mesh triangle indices.
    pub fn trace(&self, rays: &[Ray]) -> Result<Vec<Option<Hit>>> {
        if let Some((ctx, nodes, tris)) = self.gpu() {
            let mut out = Vec::with_capacity(rays.len());
            let mut ok = true;
            for chunk in rays.chunks(GPU_RAYS_PER_DISPATCH) {
                let flat: Vec<f32> = chunk.iter().flat_map(|r| [r.origin.x, r.origin.y, r.origin.z, r.tmin, r.dir.x, r.dir.y, r.dir.z, r.tmax]).collect();
                match kernels::trace_resident(ctx, nodes, tris, &flat, false) {
                    Ok(hits) => out.extend(hits.into_iter().map(|h| (h.t >= 0.0).then(|| Hit { t: h.t, tri: self.bvh.mesh_triangle(h.triangle), u: h.u, v: h.v }))),
                    Err(e) => {
                        self.gpu_error(e);
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                return Ok(out);
            }
        }
        Ok(rays.par_iter().map(|r| self.bvh.intersect(r)).collect())
    }

    /// Ambient occlusion: (visibility, unnormalised bent normal). Thickness: (mean distance / max, 0, 0, 0).
    pub fn occlusion(&self, samples: &[OccSample], p: &OcclusionParams) -> Result<Vec<[f32; 4]>> {
        if let Some((ctx, nodes, tris)) = self.gpu() {
            let per = (GPU_RAYS_PER_DISPATCH / p.rays.max(1) as usize).max(1);
            let mut out = Vec::with_capacity(samples.len());
            let mut ok = true;
            for chunk in samples.chunks(per) {
                let flat: Vec<f32> =
                    chunk.iter().flat_map(|s| [s.origin.x, s.origin.y, s.origin.z, s.max_dist, s.normal.x, s.normal.y, s.normal.z, f32::from_bits(s.seed)]).collect();
                match kernels::occlusion_resident(ctx, nodes, tris, &flat, p) {
                    Ok(v) => out.extend(v.as_chunks::<4>().0.iter().map(|c| [c[0], c[1], c[2], c[3]])),
                    Err(e) => {
                        self.gpu_error(e);
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                return Ok(out);
            }
        }
        Ok(samples.par_iter().map(|s| occlusion_cpu(self.bvh, s, p)).collect())
    }
}

fn pcg(v: u32) -> u32 {
    let s = v.wrapping_mul(747796405).wrapping_add(2891336453);
    let w = ((s >> ((s >> 28) + 4)) ^ s).wrapping_mul(277803737);
    (w >> 22) ^ w
}

/// Orthonormal basis around `n` (Duff et al. 2017), matching the GPU kernel.
fn onb(n: Vec3) -> (Vec3, Vec3) {
    let s = if n.z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    (Vec3::new(1.0 + s * n.x * n.x * a, s * b, -s * n.x), Vec3::new(b, s + n.y * n.y * a, -n.y))
}

fn occlusion_cpu(bvh: &Bvh, s: &OccSample, p: &OcclusionParams) -> [f32; 4] {
    let rays = p.rays.max(1);
    let maxd = s.max_dist.max(1e-6);
    let axis = if p.thickness { -s.normal } else { s.normal };
    let (t, b) = onb(axis);
    let r1 = (pcg(s.seed) & 0xffffff) as f32 / 16777216.0;
    let r2 = (pcg(s.seed ^ 0x9e3779b9) & 0xffffff) as f32 / 16777216.0;
    let start = s.origin + axis * p.bias;
    let (mut vis, mut bent, mut dist) = (0.0f32, Vec3::ZERO, 0.0f32);
    for i in 0..rays {
        let u1 = ((i as f32 + 0.5) / rays as f32 + r1).fract();
        let u2 = (i as f32 * 0.618034 + r2).fract();
        let r = u1.sqrt();
        let phi = std::f32::consts::TAU * u2;
        let d = t * (r * phi.cos()) + b * (r * phi.sin()) + axis * (1.0 - u1).max(0.0).sqrt();
        let ray = Ray { origin: start, tmin: 0.0, dir: d, tmax: maxd };
        if p.thickness {
            dist += bvh.intersect(&ray).map_or(maxd, |h| h.t);
        } else {
            let mut occluded = bvh.occluded(&ray);
            if !occluded
                && let Some(gy) = p.ground
                && d.y < -1e-6
            {
                let tg = (gy - start.y) / d.y;
                occluded = tg > 0.0 && tg < maxd;
            }
            if !occluded {
                vis += 1.0;
                bent += d;
            }
        }
    }
    if p.thickness { [dist / (rays as f32 * maxd), 0.0, 0.0, 0.0] } else { [vis / rays as f32, bent.x, bent.y, bent.z] }
}
