//! Seamless / tileable texture generators.
//!
//! Every method derives one plan from `image` (blend weights, cut paths or a pixel source map)
//! and applies that plan to all connected maps of the material, so they stay aligned.

use rayon::prelude::*;
use sigmaray_core::{Image, MapKind};
use sigmaray_sdk::prelude::*;

use crate::common::{decode_normal, encode_normal};

/// Material maps that can ride along with `image`.
pub const MAPS: [(&str, MapKind); 5] =
    [("normal", MapKind::Normal), ("height", MapKind::Height), ("roughness", MapKind::Roughness), ("metallic", MapKind::Metallic), ("ao", MapKind::AmbientOcclusion)];

/// Adds the optional companion map inputs and outputs of [`MAPS`].
pub fn with_map_ports(mut d: GeneratorDescriptor) -> GeneratorDescriptor {
    for (name, kind) in MAPS {
        d = d.input(PortSpec::image(name).kind(kind).doc("Processed with the same seams as `image`"));
    }
    for (name, kind) in MAPS {
        d = d.output(PortSpec::image(name).kind(kind));
    }
    d
}

/// `image` plus every connected map, checked for matching size.
pub fn collect_maps(inputs: &Ports) -> Result<Vec<(&'static str, Image)>> {
    let img = inputs.image("image")?;
    let mut v = vec![("image", img.as_ref().clone())];
    for (name, _) in MAPS {
        if let Some(m) = inputs.opt_image(name) {
            if m.dims() != img.dims() {
                return Err(Error::input(format!("map '{name}' is {}x{}, but image is {}x{}", m.width(), m.height(), img.width(), img.height())));
            }
            v.push((name, m.as_ref().clone()));
        }
    }
    Ok(v)
}

/// Output ports for processed maps; normal maps are renormalised.
pub fn finish(maps: Vec<(&'static str, Image)>) -> Ports {
    let mut out = Ports::new();
    for (name, mut img) in maps {
        if img.kind == MapKind::Normal {
            renormalize(&mut img);
        }
        out.insert(name, img);
    }
    out
}

fn renormalize(img: &mut Image) {
    if img.channels() < 3 {
        return;
    }
    let ch = img.channels() as usize;
    img.data_mut().par_chunks_mut(ch).for_each(|px| {
        let n = decode_normal(px);
        encode_normal(n, px);
    });
}

/// Wrap-around translation.
pub fn shift(img: &Image, dx: u32, dy: u32) -> Image {
    let (w, h) = img.dims();
    let ch = img.channels() as usize;
    let mut out = img.clone();
    out.data_mut().par_chunks_mut(w as usize * ch).enumerate().for_each(|(y, row)| {
        let sy = (y as u32 + dy) % h;
        for x in 0..w {
            let sx = (x + dx) % w;
            row[x as usize * ch..(x as usize + 1) * ch].copy_from_slice(img.pixel(sx, sy));
        }
    });
    out
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How two copies are mixed.
#[derive(Clone, Copy, PartialEq)]
enum Mix {
    Linear,
    /// Variance-preserving blend in a Gaussianised space (Heitz & Neyret 2018), so blended
    /// regions keep the contrast of the source instead of turning into a washed-out average.
    VariancePreserving,
}

pub fn transpose(img: &Image) -> Image {
    let (w, h) = img.dims();
    let mut out = Image::from_fn(h, w, img.channels(), |x, y, px| px.copy_from_slice(img.pixel(y, x)));
    out.kind = img.kind;
    out.color_space = img.color_space;
    out
}

/// One axis of an overlap tile: the first `ov` columns of the result mix the last `ov` columns
/// of the source (weight `1 - t`) with its first `ov` columns (weight `t`); `t` holds `ov`
/// values per row. The result is `ov` columns narrower and wraps without a seam, because its
/// first column continues the source's column `w - ov` and its last column is the source's `w - ov - 1`.
struct Overlap {
    ov: usize,
    t: Vec<f32>,
}

fn apply_overlap(src: &Image, o: &Overlap, mix: Mix) -> Image {
    let (w, h) = src.dims();
    let ov = o.ov;
    let nw = w - ov as u32;
    let ch = src.channels() as usize;
    let mut out = Image::from_fn(nw, h, src.channels(), |x, y, px| {
        let xi = x as usize;
        if xi >= ov {
            px.copy_from_slice(src.pixel(x, y));
            return;
        }
        let t = o.t[y as usize * ov + xi];
        let (l, r) = (src.pixel(x, y), src.pixel(w - ov as u32 + x, y));
        for c in 0..ch {
            px[c] = match mix {
                Mix::Linear => r[c] + (l[c] - r[c]) * t,
                Mix::VariancePreserving => (r[c] * (1.0 - t) + l[c] * t) / ((1.0 - t) * (1.0 - t) + t * t).sqrt(),
            };
        }
    });
    out.kind = src.kind;
    out.color_space = src.color_space;
    out
}

/// Horizontal then vertical overlap, optionally resampled back to the source size.
struct TilePlan {
    x: Overlap,
    y: Overlap,
    keep_size: bool,
}

impl TilePlan {
    fn apply(&self, img: &Image, mix: Mix) -> Image {
        let (w, h) = img.dims();
        let mix = if img.kind == MapKind::Normal { Mix::Linear } else { mix };
        let gauss = (mix == Mix::VariancePreserving).then(|| Gaussianizer::new(img));
        let work = match &gauss {
            Some(g) => g.forward(img),
            None => img.clone(),
        };
        let once = apply_overlap(&work, &self.x, mix);
        let twice = transpose(&apply_overlap(&transpose(&once), &self.y, mix));
        let mut tile = match &gauss {
            Some(g) => g.inverse(&twice),
            None => twice,
        };
        if self.keep_size && tile.dims() != (w, h) {
            let (kind, cs) = (tile.kind, tile.color_space);
            tile = sigmaray_core::imgproc::resize(&tile, w, h, sigmaray_core::imgproc::Filter::Auto, sigmaray_core::Wrap::Repeat);
            tile.kind = kind;
            tile.color_space = cs;
        }
        tile
    }
}

fn overlap_px(len: u32, fraction: f32) -> usize {
    ((len as f32 * fraction).round() as usize).clamp(2, (len / 3) as usize)
}

/// Smooth ramp from the end of the source into its start.
fn ramp(ov: usize, lines: usize) -> Overlap {
    let line: Vec<f32> = (0..ov).map(|k| smoothstep(0.0, 1.0, (k as f32 + 0.5) / ov as f32)).collect();
    Overlap { ov, t: (0..lines).flat_map(|_| line.iter().copied()).collect() }
}

fn ramp_plan(w: u32, h: u32, blend: f32, keep_size: bool) -> TilePlan {
    let ovx = overlap_px(w, blend);
    let ovy = overlap_px(h, blend);
    TilePlan { x: ramp(ovx, h as usize), y: ramp(ovy, (w as usize) - ovx), keep_size }
}

/// Per-channel histogram transform to and from a standard normal distribution.
struct Gaussianizer {
    sorted: Vec<Vec<f32>>,
}

impl Gaussianizer {
    fn new(img: &Image) -> Self {
        let ch = img.channels() as usize;
        let sorted = (0..ch)
            .into_par_iter()
            .map(|c| {
                let mut v: Vec<f32> = img.data().iter().skip(c).step_by(ch).copied().collect();
                v.par_sort_unstable_by(|a, b| a.total_cmp(b));
                v
            })
            .collect();
        Self { sorted }
    }

    fn forward(&self, img: &Image) -> Image {
        let ch = img.channels() as usize;
        let mut out = img.clone();
        out.data_mut().par_chunks_mut(ch).for_each(|px| {
            for (c, v) in px.iter_mut().enumerate() {
                let s = &self.sorted[c];
                let lo = s.partition_point(|x| *x < *v);
                let hi = s.partition_point(|x| *x <= *v);
                let u = ((lo + hi) as f32 * 0.5 + 0.5) / s.len() as f32;
                *v = inv_norm_cdf(u.clamp(1e-6, 1.0 - 1e-6));
            }
        });
        out
    }

    fn inverse(&self, img: &Image) -> Image {
        let ch = img.channels() as usize;
        let mut out = img.clone();
        out.data_mut().par_chunks_mut(ch).for_each(|px| {
            for (c, v) in px.iter_mut().enumerate() {
                let s = &self.sorted[c];
                let pos = norm_cdf(*v) * s.len() as f32 - 0.5;
                let i = (pos.floor().max(0.0) as usize).min(s.len() - 1);
                let j = (i + 1).min(s.len() - 1);
                let t = (pos - i as f32).clamp(0.0, 1.0);
                *v = s[i] + (s[j] - s[i]) * t;
            }
        });
        out
    }
}

/// Standard normal CDF (Abramowitz-Stegun 7.1.26 erf, |error| < 1.5e-7).
fn norm_cdf(z: f32) -> f32 {
    let x = (z as f64) / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    let erf = if x >= 0.0 { y } else { -y };
    (0.5 * (1.0 + erf)) as f32
}

/// Inverse standard normal CDF (Acklam's rational approximation).
fn inv_norm_cdf(p: f32) -> f32 {
    const A: [f64; 6] = [-3.969683028665376e1, 2.209460984245205e2, -2.759285104469687e2, 1.383_577_518_672_69e2, -3.066479806614716e1, 2.506628277459239];
    const B: [f64; 5] = [-5.447609879822406e1, 1.615858368580409e2, -1.556989798598866e2, 6.680131188771972e1, -1.328068155288572e1];
    const C: [f64; 6] = [-7.784894002430293e-3, -3.223964580411365e-1, -2.400758277161838, -2.549732539343734, 4.374664141464968, 2.938163982698783];
    const D: [f64; 4] = [7.784695709041462e-3, 3.224671290700398e-1, 2.445134137142996, 3.754408661907416];
    let p = p as f64;
    let lo = 0.02425;
    let z = if p < lo {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5]) / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= 1.0 - lo {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5]) / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };
    z as f32
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OffsetBlendParams {
    /// Width of the cross-fade between the texture's opposite edges (fraction of the tile).
    #[schemars(range(min = 0.02, max = 0.33))]
    pub blend: f32,
    /// Resample the tile back to the input size (the overlap makes it slightly smaller).
    pub keep_size: bool,
}

impl Default for OffsetBlendParams {
    fn default() -> Self {
        Self { blend: 0.15, keep_size: true }
    }
}

#[generator]
#[derive(Default)]
pub struct OffsetBlend;

impl TypedGenerator for OffsetBlend {
    type Params = OffsetBlendParams;

    fn describe() -> GeneratorDescriptor {
        with_map_ports(
            GeneratorDescriptor::new("seamless.offset_blend", 1, "Seamless: edge blend", Category::Seamless)
                .description("Makes a texture tile by cross-fading its opposite edges into each other. Fast and robust; may ghost on strongly structured textures (use seamless.quilt there).")
                .input(PortSpec::image("image").required())
                .output(PortSpec::image("image").required())
                .tiling()
                .example("Make a photo tileable", "sigmaray seamless.offset_blend photo.png -o out/"),
        )
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let maps = collect_maps(inputs)?;
        let (w, h) = maps[0].1.dims();
        let plan = ramp_plan(w, h, p.blend, p.keep_size);
        Ok(finish(maps.into_iter().map(|(n, m)| (n, plan.apply(&m, Mix::Linear))).collect()))
    }
}

#[generator]
#[derive(Default)]
pub struct HistogramBlend;

impl TypedGenerator for HistogramBlend {
    type Params = OffsetBlendParams;

    fn describe() -> GeneratorDescriptor {
        with_map_ports(
            GeneratorDescriptor::new("seamless.histogram", 1, "Seamless: histogram-preserving blend", Category::Seamless)
                .description("Edge blend in a Gaussianised space with variance-preserving weights (Heitz & Neyret 2018). Keeps contrast and grain in the blended area, ideal for stochastic textures such as sand, grass, concrete or noise.")
                .input(PortSpec::image("image").required())
                .output(PortSpec::image("image").required())
                .tiling()
                .example("Tile a gravel photo without losing contrast", "sigmaray seamless.histogram gravel.jpg -o out/"),
        )
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let maps = collect_maps(inputs)?;
        let (w, h) = maps[0].1.dims();
        let plan = ramp_plan(w, h, p.blend, p.keep_size);
        Ok(finish(maps.into_iter().map(|(n, m)| (n, plan.apply(&m, Mix::VariancePreserving))).collect()))
    }
}

// ---------------------------------------------------------------------------------------------
// Image quilting (Efros & Freeman 2001): minimum-error boundary cuts instead of cross-fades.
// ---------------------------------------------------------------------------------------------

/// Minimum-cost path through `cost` (`len` steps across, `span` choices per step), restricted
/// to `[lo, hi)`. With `cyclic` the path's ends meet so it can continue across the tile border.
fn min_cut(cost: impl Fn(usize, usize) -> f32, len: usize, lo: usize, hi: usize, cyclic: bool) -> Vec<usize> {
    let run = |start: Option<usize>| -> (Vec<usize>, f32) {
        let n = hi - lo;
        let mut acc = vec![f32::INFINITY; n * len];
        let mut from = vec![0u32; n * len];
        for (j, a) in acc.iter_mut().enumerate().take(n) {
            if start.is_none_or(|s| s == lo + j) {
                *a = cost(0, lo + j);
            }
        }
        for i in 1..len {
            for j in 0..n {
                let mut best = (f32::INFINITY, j);
                for k in j.saturating_sub(1)..(j + 2).min(n) {
                    let v = acc[(i - 1) * n + k];
                    if v < best.0 {
                        best = (v, k);
                    }
                }
                acc[i * n + j] = best.0 + cost(i, lo + j);
                from[i * n + j] = best.1 as u32;
            }
        }
        let last = &acc[(len - 1) * n..];
        let mut j = (0..n).filter(|j| start.is_none_or(|s| (lo + j).abs_diff(s) <= 1)).min_by(|a, b| last[*a].total_cmp(&last[*b])).unwrap_or(0);
        let total = last[j];
        let mut path = vec![0; len];
        for i in (0..len).rev() {
            path[i] = lo + j;
            j = from[i * n + j] as usize;
        }
        (path, total)
    };
    let (path, _) = run(None);
    if cyclic { run(Some(path[len - 1])).0 } else { path }
}

/// Overlap weights from a minimum-error cut between the source's last and first `ov` columns:
/// the end of the source left of the cut, its start right of it. `cyclic` closes the cut
/// across the top/bottom edge (needed once the other axis already tiles).
fn cut_overlap(src: &Image, ov: usize, feather: f32, cyclic: bool) -> Overlap {
    let (w, h) = src.dims();
    let ch = src.channels().min(3) as usize;
    let cost = |y: usize, k: usize| {
        let (l, r) = (src.pixel(k as u32, y as u32), src.pixel(w - ov as u32 + k as u32, y as u32));
        (0..ch).map(|c| (l[c] - r[c]) * (l[c] - r[c])).sum::<f32>()
    };
    let path = min_cut(cost, h as usize, 0, ov, cyclic);
    let soft = feather.max(0.0);
    let t = (0..h as usize)
        .flat_map(|y| {
            let p = path[y] as f32 + 0.5;
            (0..ov).map(move |k| {
                let kf = k as f32 + 0.5;
                if soft > 0.0 {
                    smoothstep(-soft, soft, kf - p)
                } else if kf >= p {
                    1.0
                } else {
                    0.0
                }
            })
        })
        .collect();
    Overlap { ov, t }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct QuiltParams {
    /// Width of the band in which the cut is searched (fraction of the tile).
    #[schemars(range(min = 0.02, max = 0.33))]
    pub overlap: f32,
    /// Soft edge along the cuts, in pixels.
    #[schemars(range(min = 0.0, max = 32.0))]
    pub feather: f32,
    /// Resample the tile back to the input size (the overlap makes it slightly smaller).
    pub keep_size: bool,
}

impl Default for QuiltParams {
    fn default() -> Self {
        Self { overlap: 0.15, feather: 2.0, keep_size: true }
    }
}

#[generator]
#[derive(Default)]
pub struct Quilt;

impl TypedGenerator for Quilt {
    type Params = QuiltParams;

    fn describe() -> GeneratorDescriptor {
        with_map_ports(
            GeneratorDescriptor::new("seamless.quilt", 1, "Seamless: quilting cut", Category::Seamless)
                .description("Joins the texture's opposite edges along minimum-error boundary cuts (Efros & Freeman image quilting). No ghosting; best for structured textures such as bricks, tiles, planks or rock.")
                .input(PortSpec::image("image").required())
                .output(PortSpec::image("image").required())
                .tiling()
                .example("Tile a brick wall along its mortar lines", "sigmaray seamless.quilt bricks.jpg -o out/"),
        )
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let maps = collect_maps(inputs)?;
        let guide = &maps[0].1;
        let (w, h) = guide.dims();
        if w < 16 || h < 16 {
            return Err(Error::input("seamless.quilt needs at least 16x16 pixels"));
        }
        let x = cut_overlap(guide, overlap_px(w, p.overlap), p.feather, false);
        ctx.check_cancelled()?;
        let after_x = transpose(&apply_overlap(guide, &x, Mix::Linear));
        let y = cut_overlap(&after_x, overlap_px(h, p.overlap), p.feather, true);
        let plan = TilePlan { x, y, keep_size: p.keep_size };
        Ok(finish(maps.into_iter().map(|(n, m)| (n, plan.apply(&m, Mix::Linear))).collect()))
    }
}

// ---------------------------------------------------------------------------------------------
// PatchMatch seam fill: offset by half a tile, then re-synthesise the seam cross from patches
// of the texture itself (Barnes et al. 2009, Wexler et al. 2007).
// ---------------------------------------------------------------------------------------------

struct Level {
    w: usize,
    h: usize,
    /// Guide colour, 3 floats per pixel.
    img: Vec<f32>,
    hole: Vec<bool>,
}

impl Level {
    fn px(&self, x: i64, y: i64) -> &[f32] {
        let (w, h) = (self.w as i64, self.h as i64);
        let i = (y.rem_euclid(h) * w + x.rem_euclid(w)) as usize;
        &self.img[i * 3..i * 3 + 3]
    }

    fn hole_at(&self, x: i64, y: i64) -> bool {
        let (w, h) = (self.w as i64, self.h as i64);
        self.hole[(y.rem_euclid(h) * w + x.rem_euclid(w)) as usize]
    }

    fn down(&self) -> Level {
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let mut img = vec![0.0; w * h * 3];
        let mut hole = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0.0f32; 3];
                let mut n = 0.0;
                let mut any_hole = false;
                for (sx, sy) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                    let (sx, sy) = (sx.min(self.w - 1), sy.min(self.h - 1));
                    let i = sy * self.w + sx;
                    any_hole |= self.hole[i];
                    if !self.hole[i] {
                        for c in 0..3 {
                            acc[c] += self.img[i * 3 + c];
                        }
                        n += 1.0;
                    }
                }
                let o = y * w + x;
                hole[o] = any_hole;
                for c in 0..3 {
                    img[o * 3 + c] = if n > 0.0 { acc[c] / n } else { 0.0 };
                }
            }
        }
        Level { w, h, img, hole }
    }
}

const PATCH: i64 = 3; // radius: 7x7 patches

/// A source pixel `(x, y)` in the known region and the patch distance it was found with.
type Nnf = Vec<(i32, i32, f32)>;

/// Patch SSD. With `known_only`, hole pixels of the target are ignored (used before the hole
/// holds anything meaningful) and the sum is rescaled to a full patch.
fn patch_dist(l: &Level, tx: i64, ty: i64, sx: i64, sy: i64, limit: f32, known_only: bool) -> f32 {
    let mut d = 0.0;
    let mut n = 0u32;
    for dy in -PATCH..=PATCH {
        for dx in -PATCH..=PATCH {
            if known_only && l.hole_at(tx + dx, ty + dy) {
                continue;
            }
            let a = l.px(tx + dx, ty + dy);
            let b = l.px(sx + dx, sy + dy);
            d += (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
            n += 1;
        }
        if !known_only && d >= limit {
            return d;
        }
    }
    if known_only {
        let full = ((2 * PATCH + 1) * (2 * PATCH + 1)) as f32;
        return if n == 0 { f32::INFINITY } else { d * full / n as f32 };
    }
    d
}

/// Deterministic per-pixel random numbers (splitmix64).
fn rand(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Pixels whose whole patch lies outside the hole may be used as sources.
fn valid_sources(l: &Level) -> Vec<bool> {
    let mut ok = vec![true; l.w * l.h];
    ok.par_iter_mut().enumerate().for_each(|(i, v)| {
        let (x, y) = ((i % l.w) as i64, (i / l.w) as i64);
        *v = (-PATCH..=PATCH).all(|dy| (-PATCH..=PATCH).all(|dx| !l.hole_at(x + dx, y + dy)));
    });
    ok
}

/// Patch centres that touch the hole.
fn targets(l: &Level) -> Vec<bool> {
    let mut t = vec![false; l.w * l.h];
    t.par_iter_mut().enumerate().for_each(|(i, v)| {
        let (x, y) = ((i % l.w) as i64, (i / l.w) as i64);
        *v = (-PATCH..=PATCH).any(|dy| (-PATCH..=PATCH).any(|dx| l.hole_at(x + dx, y + dy)));
    });
    t
}

#[allow(clippy::too_many_arguments)]
fn patchmatch(l: &Level, nnf: &mut Nnf, is_target: &[bool], valid: &[bool], sources: &[u32], iters: usize, seed: u64, known_only: bool) {
    let (w, h) = (l.w as i64, l.h as i64);
    let fix = |x: i64, y: i64| -> Option<(i64, i64)> {
        let (x, y) = (x.rem_euclid(w), y.rem_euclid(h));
        valid[(y * w + x) as usize].then_some((x, y))
    };
    nnf.par_iter_mut().enumerate().for_each(|(i, e)| {
        if is_target[i] {
            let (x, y) = ((i as i64) % w, (i as i64) / w);
            e.2 = patch_dist(l, x, y, e.0 as i64, e.1 as i64, f32::INFINITY, known_only);
        }
    });
    for it in 0..iters {
        let prev = nnf.clone();
        let step: i64 = if it % 2 == 0 { 1 } else { -1 };
        nnf.par_iter_mut().enumerate().for_each(|(i, e)| {
            if !is_target[i] {
                return;
            }
            let (x, y) = ((i as i64) % w, (i as i64) / w);
            let mut best = *e;
            let try_src = |sx: i64, sy: i64, best: &mut (i32, i32, f32)| {
                if let Some((sx, sy)) = fix(sx, sy) {
                    let d = patch_dist(l, x, y, sx, sy, best.2, known_only);
                    if d < best.2 {
                        *best = (sx as i32, sy as i32, d);
                    }
                }
            };
            // Propagation: shift the neighbours' matches (jump-flood style, from the previous pass).
            for (nx, ny) in [(x - step, y), (x, y - step), (x + step, y), (x, y + step)] {
                let n = &prev[(ny.rem_euclid(h) * w + nx.rem_euclid(w)) as usize];
                try_src(n.0 as i64 + (x - nx), n.1 as i64 + (y - ny), &mut best);
            }
            // Random search around the current best with a shrinking radius.
            let mut r = w.max(h) as f32;
            let mut k = 0u64;
            while r >= 1.0 {
                let a = rand(seed ^ ((i as u64) << 20) ^ ((it as u64) << 8) ^ k);
                let ox = ((a & 0xFFFF) as f32 / 65535.0 * 2.0 - 1.0) * r;
                let oy = (((a >> 16) & 0xFFFF) as f32 / 65535.0 * 2.0 - 1.0) * r;
                try_src(best.0 as i64 + ox as i64, best.1 as i64 + oy as i64, &mut best);
                r *= 0.5;
                k += 1;
            }
            // An occasional jump anywhere keeps the search from settling on one region.
            let s = sources[(rand(seed ^ i as u64 ^ ((it as u64) << 40)) % sources.len() as u64) as usize] as i64;
            try_src(s % w, s / w, &mut best);
            *e = best;
        });
    }
}

/// Rebuild hole pixels from the overlapping matched patches. With `pick` each pixel takes the
/// best patch's pixel instead of the average and the chosen source coordinates are returned.
fn vote(l: &mut Level, nnf: &Nnf, is_target: &[bool], pick: bool) -> Vec<(u32, u32)> {
    let (w, h) = (l.w as i64, l.h as i64);
    let src_img = l.img.clone();
    let px = |x: i64, y: i64| -> [f32; 3] {
        let i = ((y.rem_euclid(h)) * w + x.rem_euclid(w)) as usize * 3;
        [src_img[i], src_img[i + 1], src_img[i + 2]]
    };
    type Voted = Option<([f32; 3], (u32, u32))>;
    let results: Vec<Voted> = (0..l.w * l.h)
        .into_par_iter()
        .map(|i| {
            if !l.hole[i] {
                return None;
            }
            let (x, y) = ((i as i64) % w, (i as i64) / w);
            let mut acc = [0.0f32; 3];
            let mut wsum = 0.0;
            let mut best = (f32::INFINITY, (x, y));
            for dy in -PATCH..=PATCH {
                for dx in -PATCH..=PATCH {
                    let (cx, cy) = ((x + dx).rem_euclid(w), (y + dy).rem_euclid(h));
                    let ci = (cy * w + cx) as usize;
                    if !is_target[ci] {
                        continue;
                    }
                    let (sx, sy, d) = nnf[ci];
                    let (qx, qy) = (sx as i64 - dx, sy as i64 - dy);
                    if d < best.0 {
                        best = (d, (qx.rem_euclid(w), qy.rem_euclid(h)));
                    }
                    let wgt = 1.0 / (1.0 + d);
                    let v = px(qx, qy);
                    for c in 0..3 {
                        acc[c] += v[c] * wgt;
                    }
                    wsum += wgt;
                }
            }
            let src = (best.1.0 as u32, best.1.1 as u32);
            let v = if pick || wsum == 0.0 { px(best.1.0, best.1.1) } else { [acc[0] / wsum, acc[1] / wsum, acc[2] / wsum] };
            Some((v, src))
        })
        .collect();
    let mut sources = vec![(0u32, 0u32); l.w * l.h];
    for (i, r) in results.into_iter().enumerate() {
        if let Some((v, s)) = r {
            l.img[i * 3..i * 3 + 3].copy_from_slice(&v);
            sources[i] = s;
        } else {
            sources[i] = ((i % l.w) as u32, (i / l.w) as u32);
        }
    }
    sources
}

/// Fill the hole of `level` by repeated averaging of known neighbours (coarse initial guess).
fn diffuse_fill(l: &mut Level) {
    let mut known: Vec<bool> = l.hole.iter().map(|h| !h).collect();
    let (w, h) = (l.w as i64, l.h as i64);
    while known.iter().any(|k| !k) {
        let snapshot = known.clone();
        let img = l.img.clone();
        let mut changed = false;
        for i in 0..l.w * l.h {
            if snapshot[i] {
                continue;
            }
            let (x, y) = ((i as i64) % w, (i as i64) / w);
            let mut acc = [0.0f32; 3];
            let mut n = 0.0;
            for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                let j = (ny.rem_euclid(h) * w + nx.rem_euclid(w)) as usize;
                if snapshot[j] {
                    for c in 0..3 {
                        acc[c] += img[j * 3 + c];
                    }
                    n += 1.0;
                }
            }
            if n > 0.0 {
                for c in 0..3 {
                    l.img[i * 3 + c] = acc[c] / n;
                }
                known[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Number of rows or columns that lie entirely in the hole (the width of a seam band).
fn full_band(l: &Level) -> usize {
    let hole_rows = (0..l.h).filter(|y| (0..l.w).all(|x| l.hole[y * l.w + x])).count();
    let hole_cols = (0..l.w).filter(|x| (0..l.h).all(|y| l.hole[y * l.w + x])).count();
    hole_rows.max(hole_cols)
}

/// Twice the largest distance from a hole pixel to the nearest known pixel (chessboard metric,
/// wrapping both axes), so blobs and discs coarsen like bands of the same width.
fn hole_thickness(l: &Level) -> usize {
    let (w, h) = (l.w, l.h);
    let inf = (w + h) as u32;
    let mut d: Vec<u32> = l.hole.iter().map(|&b| if b { inf } else { 0 }).collect();
    for _ in 0..2 {
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let up = ((y + h - 1) % h) * w;
                let n = [d[up + (x + w - 1) % w], d[up + x], d[up + (x + 1) % w], d[y * w + (x + w - 1) % w]];
                d[i] = d[i].min(n.iter().min().unwrap() + 1);
            }
        }
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                let i = y * w + x;
                let down = ((y + 1) % h) * w;
                let n = [d[down + (x + w - 1) % w], d[down + x], d[down + (x + 1) % w], d[y * w + (x + 1) % w]];
                d[i] = d[i].min(n.iter().min().unwrap() + 1);
            }
        }
    }
    let max = d.into_iter().max().unwrap_or(0);
    if max >= inf { usize::MAX } else { 2 * max as usize }
}

/// For every pixel, the pixel of the (offset) texture to copy. Non-hole pixels map to themselves.
fn patchmatch_fill(guide: &Image, hole: Vec<bool>, iters: usize, ctx: &RunContext) -> Result<Vec<(u32, u32)>> {
    fill_with(guide, hole, iters, ctx, full_band)
}

/// [`patchmatch_fill`] for holes of any shape (discs, blobs, partial bands). Both axes wrap.
pub(crate) fn patchmatch_fill_holes(guide: &Image, hole: Vec<bool>, iters: usize, ctx: &RunContext) -> Result<Vec<(u32, u32)>> {
    fill_with(guide, hole, iters, ctx, hole_thickness)
}

fn fill_with(guide: &Image, hole: Vec<bool>, iters: usize, ctx: &RunContext, width: fn(&Level) -> usize) -> Result<Vec<(u32, u32)>> {
    let rgb = guide.to_channels(3);
    let mut levels = vec![Level { w: rgb.width() as usize, h: rgb.height() as usize, img: rgb.data().to_vec(), hole }];
    // Coarsen until the hole is only a few patches wide.
    loop {
        let l = levels.last().unwrap();
        let band = width(l);
        if band < (2 * PATCH) as usize || l.w.min(l.h) <= 48 {
            break;
        }
        let next = l.down();
        levels.push(next);
    }
    let coarsest = levels.len() - 1;
    diffuse_fill(&mut levels[coarsest]);
    let mut nnf: Nnf = Vec::new();
    let mut result = Vec::new();
    for li in (0..levels.len()).rev() {
        ctx.check_cancelled()?;
        ctx.progress(0.1 + 0.8 * (levels.len() - li) as f32 / levels.len() as f32, "synthesising seams");
        if li < coarsest {
            // Upsample the previous fill and matches.
            let (pw, ph) = (levels[li + 1].w, levels[li + 1].h);
            let prev_img = levels[li + 1].img.clone();
            let l = &mut levels[li];
            for y in 0..l.h {
                for x in 0..l.w {
                    let i = y * l.w + x;
                    if l.hole[i] {
                        let pi = (y / 2).min(ph - 1) * pw + (x / 2).min(pw - 1);
                        l.img[i * 3..i * 3 + 3].copy_from_slice(&prev_img[pi * 3..pi * 3 + 3]);
                    }
                }
            }
            nnf = (0..l.w * l.h)
                .map(|i| {
                    let (x, y) = (i % l.w, i / l.w);
                    let pi = (y / 2).min(ph - 1) * pw + (x / 2).min(pw - 1);
                    let (sx, sy, _) = nnf[pi];
                    (((sx as usize * 2 + x % 2) % l.w) as i32, ((sy as usize * 2 + y % 2) % l.h) as i32, f32::INFINITY)
                })
                .collect();
        }
        let l = &mut levels[li];
        let valid = valid_sources(l);
        let sources: Vec<u32> = valid.iter().enumerate().filter(|(_, v)| **v).map(|(i, _)| i as u32).collect();
        if sources.is_empty() {
            return Err(Error::input("the seam band leaves no intact patches to copy from; use a smaller band"));
        }
        let is_target = targets(l);
        if li == coarsest {
            nnf = (0..l.w * l.h)
                .map(|i| {
                    let s = sources[(rand(i as u64 * 7919) % sources.len() as u64) as usize] as usize;
                    ((s % l.w) as i32, (s / l.w) as i32, f32::INFINITY)
                })
                .collect();
        } else {
            // Matches that landed on invalid sources after upsampling get a random valid one.
            for (i, e) in nnf.iter_mut().enumerate() {
                if !valid[e.1 as usize * l.w + e.0 as usize] {
                    let s = sources[(rand(i as u64 ^ 0xABCD) % sources.len() as u64) as usize] as usize;
                    *e = ((s % l.w) as i32, (s / l.w) as i32, f32::INFINITY);
                }
            }
        }
        let em_steps = if li == coarsest { iters + 2 } else { iters };
        for step in 0..em_steps {
            patchmatch(l, &mut nnf, &is_target, &valid, &sources, 3, (li as u64) << 32 | step as u64, li == coarsest && step == 0);
            // Averaged votes blur the hole, which then attracts flat source patches; only the
            // coarsest level averages, finer levels copy the best patch's pixel.
            result = vote(l, &nnf, &is_target, li < coarsest);
        }
    }
    Ok(result)
}

/// Cross-shaped seam mask around the centre lines of a half-offset tile.
pub fn cross_mask(w: u32, h: u32, band: f32) -> Vec<bool> {
    let bw = ((w as f32 * band * 0.5).round() as i64).max(2);
    let bh = ((h as f32 * band * 0.5).round() as i64).max(2);
    let (cx, cy) = (w as i64 / 2, h as i64 / 2);
    (0..h as i64).flat_map(|y| (0..w as i64).map(move |x| (x, y))).map(|(x, y)| (x - cx).abs() < bw || (y - cy).abs() < bh).collect()
}

pub(crate) fn remap(img: &Image, src: &[(u32, u32)]) -> Image {
    let ch = img.channels() as usize;
    let mut out = img.clone();
    out.data_mut().par_chunks_mut(ch).enumerate().for_each(|(i, px)| px.copy_from_slice(img.pixel(src[i].0, src[i].1)));
    out
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PatchMatchParams {
    /// Width of the re-synthesised seam band (fraction of the tile).
    #[schemars(range(min = 0.02, max = 0.4))]
    pub band: f32,
    /// Search/vote iterations per pyramid level.
    #[schemars(range(min = 1, max = 10))]
    pub iterations: u32,
    /// Shift the result back so the original centre stays in the centre.
    pub recenter: bool,
}

impl Default for PatchMatchParams {
    fn default() -> Self {
        Self { band: 0.06, iterations: 4, recenter: true }
    }
}

#[generator]
#[derive(Default)]
pub struct PatchMatch;

impl TypedGenerator for PatchMatch {
    type Params = PatchMatchParams;

    fn describe() -> GeneratorDescriptor {
        with_map_ports(
            GeneratorDescriptor::new("seamless.patchmatch", 1, "Seamless: PatchMatch seam fill", Category::Seamless)
                .description("Offsets the texture by half a tile and re-synthesises the seam cross from patches of the texture itself (PatchMatch). Every map copies the same source pixels, so material sets stay perfectly aligned.")
                .input(PortSpec::image("image").required())
                .output(PortSpec::image("image").required())
                .output(PortSpec::image("mask").kind(MapKind::Mask).doc("Re-synthesised area"))
                .tiling()
                .example("Fill the seams of a full material", "sigmaray seamless.patchmatch albedo.png --normal normal.png --height height.png -o out/"),
        )
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let maps = collect_maps(inputs)?;
        let (w, h) = maps[0].1.dims();
        if w < 32 || h < 32 {
            return Err(Error::input("seamless.patchmatch needs at least 32x32 pixels"));
        }
        let hole = cross_mask(w, h, p.band);
        let mask = Image::from_vec(w, h, 1, hole.iter().map(|b| if *b { 1.0 } else { 0.0 }).collect())?.with_kind(MapKind::Mask);
        let guide = shift(&maps[0].1.to_srgb(), w / 2, h / 2);
        let src = patchmatch_fill(&guide, hole, p.iterations.max(1) as usize, ctx)?;
        let back = |img: Image| if p.recenter { shift(&img, w - w / 2, h - h / 2) } else { img };
        let mut out = finish(maps.into_iter().map(|(n, m)| (n, back(remap(&shift(&m, w / 2, h / 2), &src)))).collect());
        out.insert("mask", back(mask));
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------
// One verb for agents and the CLI.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum SeamlessMethod {
    /// Quilting cuts: no ghosting, good default for most photos.
    #[default]
    Quilt,
    OffsetBlend,
    Histogram,
    Patchmatch,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SeamlessParams {
    pub method: SeamlessMethod,
    /// Edge overlap for `quilt`, `offset_blend` and `histogram` (fraction of the tile).
    #[schemars(range(min = 0.02, max = 0.33))]
    pub overlap: f32,
    /// Seam band for `patchmatch`.
    #[schemars(range(min = 0.02, max = 0.4))]
    pub band: f32,
}

impl Default for SeamlessParams {
    fn default() -> Self {
        Self { method: SeamlessMethod::Quilt, overlap: 0.15, band: 0.06 }
    }
}

#[generator]
#[derive(Default)]
pub struct Seamless;

impl TypedGenerator for Seamless {
    type Params = SeamlessParams;

    fn describe() -> GeneratorDescriptor {
        with_map_ports(
            GeneratorDescriptor::new("seamless.make", 1, "Make seamless", Category::Seamless)
                .description("Makes a texture (and its other maps) tile seamlessly with the chosen method. AI methods: seamless.ai_inpaint (local LaMa) and seamless.cloud (BYOK).")
                .alias("seamless")
                .input(PortSpec::image("image").required())
                .output(PortSpec::image("image").required())
                .tiling()
                .example("Make a photo tileable", "sigmaray seamless photo.jpg -o out/")
                .example("Keep a whole material aligned", "sigmaray seamless albedo.png --normal n.png --roughness r.png --method patchmatch -o out/"),
        )
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let mut out = match p.method {
            SeamlessMethod::Quilt => Quilt.run_typed(ctx, inputs, QuiltParams { overlap: p.overlap, ..Default::default() })?,
            SeamlessMethod::OffsetBlend => OffsetBlend.run_typed(ctx, inputs, OffsetBlendParams { blend: p.overlap, keep_size: true })?,
            SeamlessMethod::Histogram => HistogramBlend.run_typed(ctx, inputs, OffsetBlendParams { blend: p.overlap, keep_size: true })?,
            SeamlessMethod::Patchmatch => PatchMatch.run_typed(ctx, inputs, PatchMatchParams { band: p.band, ..Default::default() })?,
        };
        out.remove("mask");
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------
// Tiling check: 3x3 preview, seam heatmap and a score agents can act on.
// ---------------------------------------------------------------------------------------------

fn box_smooth(v: &[f32], r: usize) -> Vec<f32> {
    let n = v.len();
    (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(r), (i + r + 1).min(n));
            v[a..b].iter().sum::<f32>() / (b - a) as f32
        })
        .collect()
}

/// Mean wrap-around edge difference over the mean interior neighbour difference, per axis.
pub fn seam_ratios(img: &Image) -> (f32, f32) {
    let (w, h) = img.dims();
    let ch = img.channels() as usize;
    let d = |a: &[f32], b: &[f32]| a.iter().zip(b).take(ch.min(3)).map(|(a, b)| (a - b).abs()).sum::<f32>();
    let (mut ix, mut nx, mut iy, mut ny) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for y in 0..h {
        for x in 1..w {
            ix += d(img.pixel(x, y), img.pixel(x - 1, y));
            nx += 1.0;
        }
    }
    for y in 1..h {
        for x in 0..w {
            iy += d(img.pixel(x, y), img.pixel(x, y - 1));
            ny += 1.0;
        }
    }
    let ex: f32 = (0..h).map(|y| d(img.pixel(0, y), img.pixel(w - 1, y))).sum::<f32>() / h as f32;
    let ey: f32 = (0..w).map(|x| d(img.pixel(x, 0), img.pixel(x, h - 1))).sum::<f32>() / w as f32;
    let eps = 1e-6;
    (ex / (ix / nx.max(1.0) + eps), ey / (iy / ny.max(1.0) + eps))
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CheckParams {
    /// Longest side of the 3x3 preview.
    #[schemars(range(min = 256, max = 8192))]
    pub preview_size: u32,
}

impl Default for CheckParams {
    fn default() -> Self {
        Self { preview_size: 2048 }
    }
}

#[generator]
#[derive(Default)]
pub struct Check;

impl TypedGenerator for Check {
    type Params = CheckParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("seamless.check", 1, "Tiling check", Category::Seamless)
            .description("Measures how well a texture tiles. `score` is the seam-to-interior contrast ratio: about 1 is seamless, above 2 is a visible seam. Also renders a 3x3 tiled preview and a heatmap of the seam error along the tile borders.")
            .alias("tiling-check")
            .input(PortSpec::image("image").required())
            .output(PortSpec::image("preview").required().doc("3x3 tiled preview"))
            .output(PortSpec::image("heatmap").kind(MapKind::SeamError).required().doc("Seam error along the tile borders (0 = none, 1 = strong)"))
            .output(PortSpec::scalar("score").required().doc("Worst-axis seam ratio (1 = seamless)"))
            .output(PortSpec::json("report").required())
            .example("Is this texture tileable?", "sigmaray seamless.check tile.png --json")
    }

    fn run_typed(&self, _ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let (w, h) = img.dims();
        let (rx, ry) = seam_ratios(img);
        let score = rx.max(ry);

        let ch = img.channels() as usize;
        let d = |a: &[f32], b: &[f32]| a.iter().zip(b).take(ch.min(3)).map(|(a, b)| (a - b).abs()).sum::<f32>();
        let smooth_radius = (w.min(h) / 64).max(2) as usize;
        // Border error is averaged along the seam and scaled like `score` (ratio to the mean interior
        // difference), so ordinary detail on a seamless border stays dark and the colours match the verdict.
        let interior = {
            let n = (h as usize) * (w as usize - 1).max(1);
            let sum: f64 = (0..h).flat_map(|y| (1..w).map(move |x| (x, y))).map(|(x, y)| d(img.pixel(x, y), img.pixel(x - 1, y)) as f64).sum();
            ((sum / n as f64) as f32).max(1e-4)
        };
        let left_right = box_smooth(&(0..h).map(|y| d(img.pixel(0, y), img.pixel(w - 1, y))).collect::<Vec<_>>(), smooth_radius);
        let top_bottom = box_smooth(&(0..w).map(|x| d(img.pixel(x, 0), img.pixel(x, h - 1))).collect::<Vec<_>>(), smooth_radius);
        let band = (w.min(h) / 64).clamp(1, 8) as i64;
        let heat = |e: f32| ((e / interior - 1.3) / 1.2).clamp(0.0, 1.0);
        let heatmap = Image::from_fn_gray(w, h, |x, y| {
            let (xi, yi) = (x as i64, y as i64);
            let mut v: f32 = 0.0;
            let dx = xi.min(w as i64 - 1 - xi);
            if dx < band {
                v = v.max(heat(left_right[y as usize]) * (1.0 - dx as f32 / band as f32));
            }
            let dy = yi.min(h as i64 - 1 - yi);
            if dy < band {
                v = v.max(heat(top_bottom[x as usize]) * (1.0 - dy as f32 / band as f32));
            }
            v
        })
        .with_kind(MapKind::SeamError);

        let tile = if 3 * w.max(h) > p.preview_size {
            let s = p.preview_size as f32 / (3 * w.max(h)) as f32;
            sigmaray_core::imgproc::resize(img, ((w as f32 * s) as u32).max(1), ((h as f32 * s) as u32).max(1), sigmaray_core::imgproc::Filter::Auto, sigmaray_core::Wrap::Repeat)
        } else {
            img.as_ref().clone()
        };
        let (tw, th) = tile.dims();
        let mut preview = Image::from_fn(tw * 3, th * 3, tile.channels(), |x, y, px| px.copy_from_slice(tile.pixel(x % tw, y % th)));
        preview.kind = img.kind;
        preview.color_space = img.color_space;

        let verdict = if score < 1.5 {
            "seamless"
        } else if score < 2.5 {
            "faint seam"
        } else {
            "visible seam"
        };
        let mut out = Ports::single("preview", preview);
        out.insert("heatmap", heatmap);
        out.insert("score", Value::Scalar(score as f64));
        out.insert("report", Value::Json(serde_json::json!({ "score": score, "horizontal": rx, "vertical": ry, "verdict": verdict })));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(w: u32, h: u32) -> Image {
        Image::from_fn(w, h, 3, |x, y, px| {
            let r = rand((y as u64) << 32 | x as u64);
            px[0] = (r & 0xFF) as f32 / 255.0;
            px[1] = ((r >> 8) & 0xFF) as f32 / 255.0;
            px[2] = ((r >> 16) & 0xFF) as f32 / 255.0;
        })
    }

    #[test]
    fn patchmatch_copies_from_outside_the_hole() {
        let (w, h) = (160, 160);
        let hole = cross_mask(w, h, 0.12);
        let src = patchmatch_fill(&noise(w, h), hole.clone(), 3, &RunContext::new()).unwrap();
        let inside = hole.iter().filter(|b| **b).count();
        let from_hole = src.iter().enumerate().filter(|(i, s)| hole[*i] && hole[(s.1 * w + s.0) as usize]).count();
        assert!(inside > 0);
        assert_eq!(from_hole, 0, "{from_hole} of {inside} hole pixels copy from the hole");
    }
}
