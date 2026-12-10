//! The bake pipeline: rasterise the low-poly mesh in UV space, cast rays from the low-poly surface
//! (or the cage) to the high-poly mesh and accumulate every requested map. Work streams in bands
//! of rows, so memory stays bounded at any resolution and supersampling level.

use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

use glam::{Mat3, Vec2, Vec3};
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sigmaray_core::{Error, Image, MapKind, Mesh, Result};
use sigmaray_gpu::GpuContext;
use sigmaray_gpu::kernels::OcclusionParams;

use crate::bvh::{Bvh, Ray};
use crate::tangents::corner_tangents;
use crate::tracer::{OccSample, Tracer};

/// Samples (supersampled texels) per band.
const BAND_SAMPLES: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BakeMap {
    /// Tangent-space normal (MikkTSpace).
    Normal,
    /// Object-space normal. Loaders apply node transforms, so this is also the world-space normal.
    ObjectNormal,
    /// Ambient occlusion of the high-poly mesh.
    Ao,
    /// Average unoccluded direction, in tangent space.
    BentNormal,
    /// Convex (bright) and concave (dark) detail of the high-poly mesh.
    Curvature,
    /// Distance through the high-poly mesh (bright = thick).
    Thickness,
    /// High-poly position, normalised to its bounding box.
    Position,
    /// Distance between the low- and high-poly surfaces (0.5 = on the low-poly surface).
    Height,
    /// High-poly materials as flat colours.
    MaterialId,
    /// High-poly vertex colours.
    VertexColor,
    /// Texels covered by the low-poly UVs.
    Mask,
    /// Covered texels whose rays missed the high-poly mesh.
    RayMiss,
}

impl BakeMap {
    pub const ALL: [BakeMap; 12] = [
        BakeMap::Normal,
        BakeMap::ObjectNormal,
        BakeMap::Ao,
        BakeMap::BentNormal,
        BakeMap::Curvature,
        BakeMap::Thickness,
        BakeMap::Position,
        BakeMap::Height,
        BakeMap::MaterialId,
        BakeMap::VertexColor,
        BakeMap::Mask,
        BakeMap::RayMiss,
    ];

    pub fn port(self) -> &'static str {
        match self {
            BakeMap::Normal => "normal",
            BakeMap::ObjectNormal => "object_normal",
            BakeMap::Ao => "ao",
            BakeMap::BentNormal => "bent_normal",
            BakeMap::Curvature => "curvature",
            BakeMap::Thickness => "thickness",
            BakeMap::Position => "position",
            BakeMap::Height => "height",
            BakeMap::MaterialId => "material_id",
            BakeMap::VertexColor => "vertex_color",
            BakeMap::Mask => "mask",
            BakeMap::RayMiss => "ray_miss",
        }
    }

    pub fn kind(self) -> MapKind {
        match self {
            BakeMap::Normal => MapKind::Normal,
            BakeMap::ObjectNormal => MapKind::ObjectNormal,
            BakeMap::Ao => MapKind::AmbientOcclusion,
            BakeMap::BentNormal => MapKind::BentNormal,
            BakeMap::Curvature => MapKind::Curvature,
            BakeMap::Thickness => MapKind::Thickness,
            BakeMap::Position => MapKind::Position,
            BakeMap::Height => MapKind::Height,
            BakeMap::MaterialId => MapKind::MaterialId,
            BakeMap::VertexColor => MapKind::VertexColor,
            BakeMap::Mask | BakeMap::RayMiss => MapKind::Mask,
        }
    }

    fn channels(self) -> usize {
        match self {
            BakeMap::Normal | BakeMap::ObjectNormal | BakeMap::BentNormal | BakeMap::Position | BakeMap::MaterialId | BakeMap::VertexColor => 3,
            _ => 1,
        }
    }

    /// Value outside the dilated UV islands.
    fn background(self) -> [f32; 3] {
        match self {
            BakeMap::Normal | BakeMap::BentNormal => [0.5, 0.5, 1.0],
            BakeMap::ObjectNormal => [0.5, 0.5, 0.5],
            BakeMap::Ao | BakeMap::Thickness => [1.0; 3],
            BakeMap::Curvature | BakeMap::Height => [0.5; 3],
            _ => [0.0; 3],
        }
    }

    fn is_normal(self) -> bool {
        matches!(self, BakeMap::Normal | BakeMap::ObjectNormal | BakeMap::BentNormal)
    }
}

#[derive(Debug, Clone)]
pub struct BakeSettings {
    pub width: u32,
    pub height: u32,
    /// Samples per texel along each axis (1 to 4, i.e. 1 to 16 samples per texel).
    pub supersample: u32,
    pub maps: Vec<BakeMap>,
    /// Ray start above the low-poly surface, in mesh units (unused where a cage is given).
    pub front: f32,
    /// How far rays continue below the low-poly surface, in mesh units.
    pub back: f32,
    /// +1 OpenGL (green up), -1 DirectX.
    pub y_sign: f32,
    pub ao_rays: u32,
    pub ao_distance: f32,
    pub ao_ground: bool,
    pub thickness_rays: u32,
    pub thickness_distance: f32,
    pub curvature_strength: f32,
    /// UV-island padding in texels.
    pub dilation: u32,
    /// Material name -> sRGB colour for the material ID map.
    pub id_colors: BTreeMap<String, [f32; 3]>,
    pub seed: u32,
}

pub struct BakeResult {
    pub maps: Vec<(BakeMap, Image)>,
    pub report: serde_json::Value,
}

/// Progress callback; returning an error (e.g. `Cancelled`) stops the bake.
pub type Progress<'a> = &'a (dyn Fn(f32, &str) -> Result<()> + Sync);

fn pcg(v: u32) -> u32 {
    let s = v.wrapping_mul(747796405).wrapping_add(2891336453);
    let w = ((s >> ((s >> 28) + 4)) ^ s).wrapping_mul(277803737);
    (w >> 22) ^ w
}

/// Stable, well-separated colour for a material name.
fn palette(name: &str) -> [f32; 3] {
    let h = name.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let hue = (pcg(h) as f32 / u32::MAX as f32) * 6.0;
    let (s, v) = (0.65, 0.95);
    let c = v * s;
    let x = c * (1.0 - ((hue % 2.0) - 1.0).abs());
    let (r, g, b) = match hue as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + v - c, g + v - c, b + v - c]
}

/// Per-vertex mean curvature of `mesh`, welded by position so hard edges count, mapped to -1..1.
fn vertex_curvature(mesh: &Mesh, strength: f32) -> Vec<f32> {
    let (lo, hi) = mesh.bounds();
    let q = ((hi - lo).length() * 1e-5).max(1e-12);
    let mut weld: HashMap<(i64, i64, i64), u32> = HashMap::new();
    let ids: Vec<u32> = mesh
        .positions
        .iter()
        .map(|p| {
            let key = ((p[0] / q).round() as i64, (p[1] / q).round() as i64, (p[2] / q).round() as i64);
            let next = weld.len() as u32;
            *weld.entry(key).or_insert(next)
        })
        .collect();
    let n = weld.len();
    let mut pos = vec![Vec3::ZERO; n];
    let mut nrm = vec![Vec3::ZERO; n];
    for (i, p) in mesh.positions.iter().enumerate() {
        pos[ids[i] as usize] = Vec3::from(*p);
    }
    for t in &mesh.triangles {
        let [a, b, c] = t.map(|i| ids[i as usize] as usize);
        let fnrm = (pos[b] - pos[a]).cross(pos[c] - pos[a]);
        nrm[a] += fnrm;
        nrm[b] += fnrm;
        nrm[c] += fnrm;
    }
    nrm.iter_mut().for_each(|v| *v = v.normalize_or(Vec3::Z));
    let mut acc = vec![(0.0f32, 0u32); n];
    for t in &mesh.triangles {
        let w = t.map(|i| ids[i as usize] as usize);
        for (a, b) in [(w[0], w[1]), (w[1], w[2]), (w[2], w[0])] {
            if a == b {
                continue;
            }
            let e = pos[b] - pos[a];
            let k = (nrm[b] - nrm[a]).dot(e) / e.length_squared().max(1e-20);
            acc[a].0 += k;
            acc[a].1 += 1;
            acc[b].0 += k;
            acc[b].1 += 1;
        }
    }
    let k: Vec<f32> = acc.iter().map(|(s, c)| if *c > 0 { s / *c as f32 } else { 0.0 }).collect();
    let mut mags: Vec<f32> = k.iter().map(|v| v.abs()).filter(|v| *v > 0.0).collect();
    let scale = if mags.is_empty() {
        0.0
    } else {
        let i = ((mags.len() - 1) as f32 * 0.95) as usize;
        let p95 = *mags.select_nth_unstable_by(i, f32::total_cmp).1;
        if p95 > 0.0 { strength / p95 } else { 0.0 }
    };
    ids.iter().map(|&w| (k[w as usize] * scale).clamp(-1.0, 1.0)).collect()
}

/// Inverse of the (unnormalised, MikkTSpace) tangent frame applied to `n`, in 0..1 encoding.
fn to_tangent(n: Vec3, frame: &Mat3, y_sign: f32) -> Vec3 {
    let det = frame.determinant();
    let ts = if det.abs() > 1e-12 { (frame.inverse() * n).normalize_or(Vec3::Z) } else { Vec3::Z };
    Vec3::new(ts.x, ts.y * y_sign, ts.z)
}

fn encode(v: Vec3) -> [f32; 3] {
    [v.x * 0.5 + 0.5, v.y * 0.5 + 0.5, v.z * 0.5 + 0.5]
}

/// Low-poly triangle in supersampled pixel space.
struct UvTri {
    a: Vec2,
    b: Vec2,
    c: Vec2,
    y0: i64,
    y1: i64,
    x0: i64,
    x1: i64,
}

/// Low-poly surface at one sample: barycentric weights into triangle `tri`.
#[derive(Clone, Copy)]
struct Cover {
    tri: u32,
    w: [f32; 3],
}

const EMPTY: u32 = u32::MAX;

#[derive(Clone, Copy, Default)]
struct SampleOut {
    hit: bool,
    frame: [Vec3; 3],
    p_high: Vec3,
    n_high: Vec3,
    tri: u32,
    w: [f32; 3],
    height: f32,
}

struct MapBuf {
    map: BakeMap,
    data: Vec<f32>,
}

pub fn bake(low: &Mesh, high: &Mesh, cage: Option<&Mesh>, s: &BakeSettings, gpu: Option<&GpuContext>, progress: Progress) -> Result<BakeResult> {
    let started = Instant::now();
    if s.width == 0 || s.height == 0 || s.width > 32768 || s.height > 32768 {
        return Err(Error::params("resolution must be between 1 and 32768"));
    }
    if !(1..=4).contains(&s.supersample) {
        return Err(Error::params("supersample must be 1, 4, 9 or 16 samples per texel"));
    }
    let low_uvs = low.uvs.as_deref().ok_or_else(|| Error::input("the low-poly mesh has no UVs; unwrap it before baking"))?;
    if low.triangles.is_empty() || high.triangles.is_empty() {
        return Err(Error::input("both meshes need triangles"));
    }
    let mut low_owned;
    let low = if low.normals.is_none() {
        low_owned = low.clone();
        low_owned.compute_normals();
        &low_owned
    } else {
        low
    };
    let mut high_owned;
    let high = if high.normals.is_none() {
        high_owned = high.clone();
        high_owned.compute_normals();
        &high_owned
    } else {
        high
    };
    if let Some(c) = cage
        && (c.positions.len() != low.positions.len() || c.triangles != low.triangles)
    {
        return Err(Error::input(format!(
            "the cage must have the low-poly mesh's topology ({} vertices, {} triangles); it has {} and {}",
            low.positions.len(),
            low.triangles.len(),
            c.positions.len(),
            c.triangles.len()
        )));
    }

    let want = |m: BakeMap| s.maps.contains(&m);
    let mut warnings: Vec<String> = vec![];
    let low_n = low.normals.as_deref().unwrap_or_default();
    let high_n = high.normals.as_deref().unwrap_or_default();
    let tangents = if want(BakeMap::Normal) || want(BakeMap::BentNormal) { Some(corner_tangents(low)?) } else { None };
    let curvature = want(BakeMap::Curvature).then(|| vertex_curvature(high, s.curvature_strength));
    let high_colors = high.colors.as_deref();
    if want(BakeMap::VertexColor) && high_colors.is_none() {
        warnings.push("the high-poly mesh has no vertex colours; vertex_color is white".into());
    }
    let mat_colors: Vec<[f32; 3]> = if high.material_names.is_empty() {
        vec![s.id_colors.get("default").copied().unwrap_or_else(|| palette("default"))]
    } else {
        high.material_names.iter().map(|n| s.id_colors.get(n).copied().unwrap_or_else(|| palette(n))).collect()
    };
    if want(BakeMap::MaterialId) && high.material_ids.is_none() {
        warnings.push("the high-poly mesh has a single material; material_id is one flat colour".into());
    }
    let (hlo, hhi) = high.bounds();
    let hext = (hhi - hlo).max(Vec3::splat(1e-12));
    let (llo, lhi) = low.bounds();
    let diag = (lhi - llo).length().max((hhi - hlo).length()).max(1e-6);
    let bias = diag * 1e-5;

    progress(0.0, "building BVH")?;
    let bvh = Bvh::build(&high.positions, &high.triangles);
    let tracer = Tracer::new(&bvh, gpu);

    let (w, h, ss) = (s.width as usize, s.height as usize, s.supersample as usize);
    let (sw, sh) = (w * ss, h * ss);
    let uv_tris: Vec<UvTri> = low
        .triangles
        .iter()
        .map(|t| {
            let p = t.map(|i| Vec2::new(low_uvs[i as usize][0] * sw as f32, (1.0 - low_uvs[i as usize][1]) * sh as f32));
            let (mn, mx) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
            UvTri { a: p[0], b: p[1], c: p[2], y0: (mn.y - 0.5).floor() as i64, y1: (mx.y - 0.5).ceil() as i64, x0: (mn.x - 0.5).floor() as i64, x1: (mx.x - 0.5).ceil() as i64 }
        })
        .collect();

    let rows_per_band = (BAND_SAMPLES / (sw * ss)).clamp(1, h);
    let bands = h.div_ceil(rows_per_band);
    let mut buckets: Vec<Vec<u32>> = vec![vec![]; bands];
    for (i, t) in uv_tris.iter().enumerate() {
        let area = (t.b - t.a).perp_dot(t.c - t.a);
        if area.abs() < 1e-12 || t.y1 < 0 || t.y0 >= sh as i64 {
            continue;
        }
        let b0 = (t.y0.max(0) as usize / ss) / rows_per_band;
        let b1 = ((t.y1.min(sh as i64 - 1)) as usize / ss) / rows_per_band;
        for b in buckets.iter_mut().take(b1.min(bands - 1) + 1).skip(b0) {
            b.push(i as u32);
        }
    }

    let mut bufs: Vec<MapBuf> = s.maps.iter().map(|&m| MapBuf { map: m, data: vec![0.0; w * h * m.channels()] }).collect();
    let mut valid = vec![false; w * h];
    let mut covered = vec![false; w * h];
    let mut height_raw = vec![0.0f32; if want(BakeMap::Height) { w * h } else { 0 }];
    let (mut covered_samples, mut missed_samples) = (0u64, 0u64);

    for (band, bucket) in buckets.iter().enumerate().take(bands) {
        progress(band as f32 / bands as f32 * 0.98, "baking")?;
        let r0 = band * rows_per_band;
        let r1 = (r0 + rows_per_band).min(h);
        let sub0 = r0 * ss;
        let sub_rows = (r1 - r0) * ss;

        // 1. Rasterise the low-poly UVs at the supersampled resolution.
        let mut cover = vec![Cover { tri: EMPTY, w: [0.0; 3] }; sw * sub_rows];
        cover.par_chunks_mut(sw).enumerate().for_each(|(ry, row)| {
            let y = (sub0 + ry) as i64;
            let py = y as f32 + 0.5;
            for &ti in bucket {
                let t = &uv_tris[ti as usize];
                if y < t.y0 || y > t.y1 {
                    continue;
                }
                let v0 = t.b - t.a;
                let v1 = t.c - t.a;
                let d = v0.perp_dot(v1);
                for x in t.x0.max(0)..=t.x1.min(sw as i64 - 1) {
                    let v2 = Vec2::new(x as f32 + 0.5, py) - t.a;
                    let beta = v2.perp_dot(v1) / d;
                    let gamma = v0.perp_dot(v2) / d;
                    let alpha = 1.0 - beta - gamma;
                    if alpha >= -1e-5 && beta >= -1e-5 && gamma >= -1e-5 {
                        row[x as usize] = Cover { tri: ti, w: [alpha, beta, gamma] };
                    }
                }
            }
        });

        // 2. One ray per covered sample, from the cage or from above the low-poly surface.
        let idx: Vec<u32> = (0..cover.len() as u32).filter(|&i| cover[i as usize].tri != EMPTY).collect();
        if idx.is_empty() {
            continue;
        }
        let rays: Vec<(Ray, Vec3, [Vec3; 3])> = idx
            .par_iter()
            .map(|&i| {
                let c = cover[i as usize];
                let t = low.triangles[c.tri as usize];
                let lerp3 = |a: &[[f32; 3]]| t.iter().zip(c.w).fold(Vec3::ZERO, |acc, (&vi, wt)| acc + Vec3::from(a[vi as usize]) * wt);
                let p = lerp3(&low.positions);
                let n_raw = lerp3(low_n);
                let n = n_raw.normalize_or(Vec3::Z);
                let frame = match &tangents {
                    Some(tg) => {
                        let base = c.tri as usize * 3;
                        let tv = (0..3).fold(Vec3::ZERO, |acc, k| acc + Vec3::new(tg[base + k][0], tg[base + k][1], tg[base + k][2]) * c.w[k]);
                        let sign = tg[base][3];
                        [tv, n_raw.cross(tv) * sign, n_raw]
                    }
                    None => [Vec3::X, Vec3::Y, n],
                };
                let default = Ray { origin: p + n * s.front, tmin: 0.0, dir: -n, tmax: s.front + s.back };
                let ray = match cage {
                    Some(cm) => {
                        let cp = lerp3(&cm.positions);
                        let d = p - cp;
                        let len = d.length();
                        if len > diag * 1e-7 { Ray { origin: cp, tmin: 0.0, dir: d / len, tmax: len + s.back } } else { default }
                    }
                    None => default,
                };
                (ray, p, frame)
            })
            .collect();
        let ray_list: Vec<Ray> = rays.iter().map(|r| r.0).collect();
        let hits = tracer.trace(&ray_list)?;

        // 3. High-poly surface at each hit.
        let mut samples = vec![SampleOut::default(); cover.len()];
        let outs: Vec<(usize, SampleOut)> = idx
            .par_iter()
            .zip(rays.par_iter())
            .zip(hits.par_iter())
            .map(|((&i, (ray, p_low, frame)), hit)| {
                let n_low = frame[2].normalize_or(Vec3::Z);
                let mut o = SampleOut { frame: *frame, ..Default::default() };
                if let Some(hh) = hit {
                    let t = high.triangles[hh.tri as usize];
                    let wts = [1.0 - hh.u - hh.v, hh.u, hh.v];
                    let lerp3 = |a: &[[f32; 3]]| t.iter().zip(wts).fold(Vec3::ZERO, |acc, (&vi, wt)| acc + Vec3::from(a[vi as usize]) * wt);
                    let p_high = ray.origin + ray.dir * hh.t;
                    o.hit = true;
                    o.p_high = p_high;
                    o.n_high = lerp3(high_n).normalize_or(n_low);
                    o.tri = hh.tri;
                    o.w = wts;
                    o.height = (p_high - *p_low).dot(n_low);
                }
                (i as usize, o)
            })
            .collect();
        for (i, o) in outs {
            samples[i] = o;
        }
        covered_samples += idx.len() as u64;
        missed_samples += hits.iter().filter(|h| h.is_none()).count() as u64;

        // 4. Average the supersamples of each texel; keep the first hit for hemisphere rays.
        let band_texels = (r1 - r0) * w;
        let reps: Vec<Option<(usize, usize)>> = (0..band_texels)
            .into_par_iter()
            .map(|ti| {
                let (ty, tx) = (ti / w, ti % w);
                (0..ss * ss).map(|k| (ty * ss + k / ss) * sw + tx * ss + k % ss).find(|&si| samples[si].hit).map(|si| (ti, si))
            })
            .collect();
        let texel_cover: Vec<(u32, u32)> = (0..band_texels)
            .into_par_iter()
            .map(|ti| {
                let (ty, tx) = (ti / w, ti % w);
                (0..ss * ss).fold((0, 0), |(c, hcount), k| {
                    let si = (ty * ss + k / ss) * sw + tx * ss + k % ss;
                    (c + (cover[si].tri != EMPTY) as u32, hcount + samples[si].hit as u32)
                })
            })
            .collect();

        for (ti, &(c, hcount)) in texel_cover.iter().enumerate() {
            let gi = r0 * w + ti;
            covered[gi] = c > 0;
            valid[gi] = hcount > 0;
        }

        for buf in bufs.iter_mut() {
            let m = buf.map;
            let ch = m.channels();
            let band_slice = &mut buf.data[r0 * w * ch..r1 * w * ch];
            match m {
                BakeMap::Ao | BakeMap::BentNormal | BakeMap::Thickness => {}
                BakeMap::Mask | BakeMap::RayMiss => {
                    band_slice.par_iter_mut().enumerate().for_each(|(ti, v)| {
                        let (c, hc) = texel_cover[ti];
                        let n = (ss * ss) as f32;
                        *v = if m == BakeMap::Mask {
                            c as f32 / n
                        } else if c > 0 {
                            (c - hc) as f32 / c as f32
                        } else {
                            0.0
                        };
                    });
                }
                _ => {
                    band_slice.par_chunks_mut(ch).enumerate().for_each(|(ti, px)| {
                        let (ty, tx) = (ti / w, ti % w);
                        let mut acc = [0.0f32; 3];
                        let mut n = 0.0f32;
                        let mut first: Option<&SampleOut> = None;
                        for k in 0..ss * ss {
                            let so = &samples[(ty * ss + k / ss) * sw + tx * ss + k % ss];
                            if !so.hit {
                                continue;
                            }
                            first.get_or_insert(so);
                            let v: [f32; 3] = match m {
                                BakeMap::Normal => to_tangent(so.n_high, &Mat3::from_cols(so.frame[0], so.frame[1], so.frame[2]), s.y_sign).to_array(),
                                BakeMap::ObjectNormal => so.n_high.to_array(),
                                BakeMap::Position => ((so.p_high - hlo) / hext).to_array(),
                                BakeMap::Height => [so.height, 0.0, 0.0],
                                BakeMap::Curvature => {
                                    let t = high.triangles[so.tri as usize];
                                    let cv = curvature.as_deref().unwrap_or_default();
                                    [t.iter().zip(so.w).map(|(&vi, wt)| cv[vi as usize] * wt).sum::<f32>(), 0.0, 0.0]
                                }
                                BakeMap::VertexColor => match high_colors {
                                    Some(cols) => {
                                        let t = high.triangles[so.tri as usize];
                                        let mut c = [0.0; 3];
                                        for (&vi, wt) in t.iter().zip(so.w) {
                                            for (k, cc) in c.iter_mut().enumerate() {
                                                *cc += cols[vi as usize][k] * wt;
                                            }
                                        }
                                        c
                                    }
                                    None => [1.0; 3],
                                },
                                _ => [0.0; 3],
                            };
                            for k in 0..ch {
                                acc[k] += v[k];
                            }
                            n += 1.0;
                        }
                        let Some(first) = first else { return };
                        match m {
                            BakeMap::Normal | BakeMap::ObjectNormal => px.copy_from_slice(&encode(Vec3::from(acc).normalize_or(Vec3::Z))),
                            BakeMap::Curvature => px[0] = 0.5 + 0.5 * acc[0] / n,
                            BakeMap::MaterialId => {
                                let mid = high.material_ids.as_ref().map_or(0, |ids| ids[first.tri as usize]) as usize;
                                px.copy_from_slice(&mat_colors[mid.min(mat_colors.len() - 1)]);
                            }
                            _ => {
                                for k in 0..ch {
                                    px[k] = acc[k] / n;
                                }
                            }
                        }
                    });
                }
            }
        }
        if want(BakeMap::Height) {
            let hb = bufs.iter().find(|b| b.map == BakeMap::Height).unwrap();
            height_raw[r0 * w..r1 * w].copy_from_slice(&hb.data[r0 * w..r1 * w]);
        }

        // 5. Hemisphere rays from the high-poly surface for AO, bent normals and thickness.
        let reps: Vec<(usize, usize)> = reps.into_iter().flatten().collect();
        if reps.is_empty() {
            continue;
        }
        let occ = |max_dist: f32| -> Vec<OccSample> {
            reps.iter()
                .map(|&(ti, si)| {
                    let so = &samples[si];
                    OccSample { origin: so.p_high, max_dist, normal: so.n_high, seed: pcg((r0 * w + ti) as u32 ^ s.seed.wrapping_mul(0x9e3779b9)) }
                })
                .collect()
        };
        if want(BakeMap::Ao) || want(BakeMap::BentNormal) {
            let res = tracer.occlusion(&occ(s.ao_distance), &OcclusionParams { rays: s.ao_rays, thickness: false, ground: s.ao_ground.then_some(hlo.y), bias })?;
            for buf in bufs.iter_mut() {
                match buf.map {
                    BakeMap::Ao => {
                        for (&(ti, _), r) in reps.iter().zip(&res) {
                            buf.data[r0 * w + ti] = r[0];
                        }
                    }
                    BakeMap::BentNormal => {
                        for (&(ti, si), r) in reps.iter().zip(&res) {
                            let so = &samples[si];
                            let bent = Vec3::new(r[1], r[2], r[3]).normalize_or(so.n_high);
                            let v = encode(to_tangent(bent, &Mat3::from_cols(so.frame[0], so.frame[1], so.frame[2]), s.y_sign));
                            buf.data[(r0 * w + ti) * 3..(r0 * w + ti) * 3 + 3].copy_from_slice(&v);
                        }
                    }
                    _ => {}
                }
            }
        }
        if want(BakeMap::Thickness) {
            let res = tracer.occlusion(&occ(s.thickness_distance), &OcclusionParams { rays: s.thickness_rays, thickness: true, ground: None, bias })?;
            let buf = bufs.iter_mut().find(|b| b.map == BakeMap::Thickness).unwrap();
            for (&(ti, _), r) in reps.iter().zip(&res) {
                buf.data[r0 * w + ti] = r[0];
            }
        }
    }

    progress(0.98, "padding UV islands")?;
    let height_range = if want(BakeMap::Height) {
        let r = height_raw.iter().zip(&valid).filter(|(_, v)| **v).fold(0.0f32, |m, (h, _)| m.max(h.abs()));
        // Below this the "detail" is floating-point noise from coincident surfaces.
        let r = if r > 1e-4 * (s.front + s.back).max(1e-3) { r } else { 0.0 };
        let hb = bufs.iter_mut().find(|b| b.map == BakeMap::Height).unwrap();
        hb.data.par_iter_mut().zip(valid.par_iter()).for_each(|(v, ok)| *v = if *ok && r > 0.0 { 0.5 + 0.5 * *v / r } else { 0.5 });
        r
    } else {
        0.0
    };

    let mut maps = Vec::new();
    for buf in bufs {
        let m = buf.map;
        let ch = m.channels();
        let mut data = buf.data;
        if !matches!(m, BakeMap::Mask | BakeMap::RayMiss) {
            dilate(&mut data, ch, &valid, w, h, s.dilation, m.background(), m.is_normal());
        }
        let mut img = Image::from_vec(s.width, s.height, ch as u8, data)?.with_kind(m.kind());
        if m == BakeMap::MaterialId || m == BakeMap::VertexColor {
            img.color_space = sigmaray_core::ColorSpace::Srgb;
        }
        maps.push((m, img));
    }

    let covered_texels = covered.iter().filter(|c| **c).count();
    let miss_ratio = if covered_samples > 0 { missed_samples as f64 / covered_samples as f64 } else { 0.0 };
    if covered_texels == 0 {
        warnings.push("the low-poly UVs cover no texels (are they inside 0..1?)".into());
    }
    if miss_ratio > 0.05 {
        warnings.push(format!("{:.1}% of rays missed the high-poly mesh; increase front_distance/back_distance or use a cage (see the ray_miss map)", miss_ratio * 100.0));
    }
    let report = json!({
        "backend": tracer.backend(),
        "resolution": [s.width, s.height],
        "samples_per_texel": ss * ss,
        "low": { "vertices": low.positions.len(), "triangles": low.triangles.len() },
        "high": { "vertices": high.positions.len(), "triangles": high.triangles.len() },
        "cage": cage.is_some(),
        "coverage": covered_texels as f64 / (w * h) as f64,
        "ray_miss": miss_ratio,
        "front_distance": s.front,
        "back_distance": s.back,
        "height_range": height_range,
        "displacement": { "midlevel": 0.5, "scale": 2.0 * height_range },
        "warnings": warnings,
    });
    tracing::info!(backend = tracer.backend(), ms = started.elapsed().as_millis() as u64, "bake finished");
    progress(1.0, "done")?;
    Ok(BakeResult { maps, report })
}

/// Fill texels outside the UV islands from their neighbours, `passes` texels deep, then use
/// `background` beyond that.
#[allow(clippy::too_many_arguments)]
fn dilate(data: &mut [f32], ch: usize, valid: &[bool], w: usize, h: usize, passes: u32, background: [f32; 3], normal: bool) {
    let mut ok = valid.to_vec();
    for _ in 0..passes {
        let prev = data.to_vec();
        let prev_ok = ok.clone();
        let mut changed = false;
        let updates: Vec<(usize, [f32; 3])> = (0..w * h)
            .into_par_iter()
            .filter(|&i| !prev_ok[i])
            .filter_map(|i| {
                let (x, y) = ((i % w) as i64, (i / w) as i64);
                let mut acc = [0.0f32; 3];
                let mut n = 0.0;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (nx, ny) = (x + dx, y + dy);
                        if (dx, dy) == (0, 0) || nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                            continue;
                        }
                        let j = ny as usize * w + nx as usize;
                        if prev_ok[j] {
                            for k in 0..ch {
                                acc[k] += prev[j * ch + k];
                            }
                            n += 1.0;
                        }
                    }
                }
                (n > 0.0).then(|| {
                    for a in acc.iter_mut() {
                        *a /= n;
                    }
                    (i, acc)
                })
            })
            .collect();
        for (i, v) in updates {
            data[i * ch..i * ch + ch].copy_from_slice(&v[..ch]);
            ok[i] = true;
            changed = true;
        }
        if !changed {
            break;
        }
    }
    data.par_chunks_mut(ch).zip(ok.par_iter()).for_each(|(px, ok)| {
        if !*ok {
            px.copy_from_slice(&background[..ch]);
        } else if normal && ch == 3 {
            let v = Vec3::new(px[0] * 2.0 - 1.0, px[1] * 2.0 - 1.0, px[2] * 2.0 - 1.0).normalize_or(Vec3::Z);
            px.copy_from_slice(&encode(v));
        }
    });
}
