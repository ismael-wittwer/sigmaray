use glam::Vec3;
use rayon::prelude::*;

use super::convert::convert_sky;
use super::fill::{patch_fill, smooth_fill};
use super::projection::{View, bilinear, dir_face, equirect_dir, equirect_uv, face_dir, render_view};
use super::*;
use crate::seamless::shift;

/// Projection of a map to repair or check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum MapProjection {
    /// Cube layouts (cross, strip, 3x2 grid) are cube maps; anything else is equirect.
    #[default]
    Auto,
    Equirect,
    Cube,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum SeamFix {
    /// Spread the colour and detail step across a band on both sides; content stays in place.
    #[default]
    Blend,
    /// Re-synthesise the band from patches of the panorama (equirect only; cube maps blend).
    Patchmatch,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum PoleFix {
    /// Replace each pole cap with a smooth fill from its rim: removes pinching and smearing.
    #[default]
    Smooth,
    /// Re-synthesise the caps from nearby patches: keeps texture, removes tripods and logos.
    Patchmatch,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum HoleFill {
    /// Copy patches from the rest of the sky.
    #[default]
    Patchmatch,
    /// Smooth fill from the hole's border.
    Smooth,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RepairParams {
    /// Projection of `image`.
    pub projection: MapProjection,
    /// Cube layout of `image` when it is a cube map.
    pub layout: LayoutChoice,
    /// How the 360 degree seam (equirect) or the face edges (cube map) are made continuous.
    pub seam: SeamFix,
    /// Width of the repaired seam band: fraction of the panorama width, or of a cube face.
    #[schemars(range(min = 0.005, max = 0.25))]
    pub band: f32,
    /// How the poles of an equirect are cleaned up. Cube maps have no poles.
    pub poles: PoleFix,
    /// Radius of each pole cap in degrees.
    #[schemars(range(min = 1.0, max = 45.0))]
    pub pole_size: f32,
    /// How the white area of `mask` is filled (blind spots, missing faces, tripods).
    pub holes: HoleFill,
}

impl Default for RepairParams {
    fn default() -> Self {
        Self { projection: MapProjection::Auto, layout: LayoutChoice::Auto, seam: SeamFix::Blend, band: 0.03, poles: PoleFix::Smooth, pole_size: 6.0, holes: HoleFill::Patchmatch }
    }
}

/// Working resolution of PatchMatch searches.
const SEARCH_SIZE: u32 = 1536;

pub(super) fn is_cube(img: &Image, projection: MapProjection, layout: LayoutChoice) -> bool {
    match projection {
        MapProjection::Cube => true,
        MapProjection::Equirect => false,
        MapProjection::Auto => img.width() != 2 * img.height() && (layout != LayoutChoice::Auto || CubeLayout::detect(img.width(), img.height()).is_some()),
    }
}

pub(super) fn cube_layout(img: &Image, layout: LayoutChoice) -> Result<CubeLayout> {
    layout
        .get()
        .or_else(|| CubeLayout::detect(img.width(), img.height()).map(|d| d.0))
        .ok_or_else(|| Error::input(format!("{}x{} is not a cube map layout (4:3 or 3:4 cross, 6:1 or 1:6 strip, 3:2 grid)", img.width(), img.height())))
}

/// `1 -> 0` falloff over `t` in [0, 1].
fn falloff(t: f32) -> f32 {
    if t >= 1.0 {
        return 0.0;
    }
    let s = 1.0 - t.max(0.0);
    s * s * (3.0 - 2.0 * s)
}

/// Gaussian smoothing of `len` samples of `ch` channels, clamped at the ends.
pub(super) fn smooth_1d(v: &[f32], ch: usize, sigma: f32, cyclic: bool) -> Vec<f32> {
    let len = v.len() / ch;
    let r = (sigma * 3.0).ceil() as i64;
    let k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let ks: f32 = k.iter().sum();
    let mut out = vec![0.0; v.len()];
    for i in 0..len as i64 {
        for c in 0..ch {
            let mut acc = 0.0;
            for (j, kv) in k.iter().enumerate() {
                let idx = i + j as i64 - r;
                let idx = if cyclic { idx.rem_euclid(len as i64) } else { idx.clamp(0, len as i64 - 1) };
                acc += v[idx as usize * ch + c] * kv;
            }
            out[i as usize * ch + c] = acc / ks;
        }
    }
    out
}

/// Two-band seam correction: the smoothed step spreads over `band` pixels, the remaining
/// detail step over a few pixels. Returns the correction for depth `k` from the seam.
fn corrections(d: &[f32], ch: usize, band: usize, sigma: f32, cyclic: bool) -> impl Fn(usize, usize, usize) -> f32 {
    let low = smooth_1d(d, ch, sigma, cyclic);
    let high: Vec<f32> = d.iter().zip(&low).map(|(a, b)| a - b).collect();
    let fine = (band / 6).clamp(1, 4);
    move |i, c, k| 0.5 * (low[i * ch + c] * falloff(k as f32 / band as f32) + high[i * ch + c] * falloff(k as f32 / fine as f32))
}

/// Make the left and right edges of an equirect meet without moving any content.
pub fn blend_equirect_seam(img: &mut Image, band: usize) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let ch = img.channels() as usize;
    let band = band.clamp(1, (w / 2).saturating_sub(1).max(1));
    let floor = if img.data().iter().all(|v| *v >= 0.0) { 0.0 } else { f32::MIN };
    let d: Vec<f32> = (0..h).flat_map(|y| (0..ch).map(move |c| (y, c))).map(|(y, c)| img.get(0, y as u32, c) - img.get(w as u32 - 1, y as u32, c)).collect();
    let corr = corrections(&d, ch, band, (h as f32 / 128.0).max(1.5), false);
    let data = img.data_mut();
    for y in 0..h {
        for k in 0..band {
            for c in 0..ch {
                let v = corr(y, c, k);
                let l = (y * w + k) * ch + c;
                let r = (y * w + w - 1 - k) * ch + c;
                data[l] = (data[l] - v).max(floor);
                data[r] = (data[r] + v).max(floor);
            }
        }
    }
}

/// A face, the texels along one of its edges, the inward step and, per texel, the
/// neighbouring face's texel just across the edge.
pub(super) type CubeEdge = (usize, Vec<(u32, u32)>, (i32, i32), Vec<(usize, u32, u32)>);

/// Every face edge (top, bottom, left, right of each face).
pub(super) fn cube_edges(n: u32) -> Vec<CubeEdge> {
    let nf = n as f32;
    let mut out = Vec::with_capacity(24);
    for f in 0..6 {
        for e in 0..4 {
            let mut texels = Vec::with_capacity(n as usize);
            let mut across = Vec::with_capacity(n as usize);
            for i in 0..n {
                let a = (i as f32 + 0.5) / nf;
                let (tx, ty, s, t) = match e {
                    0 => (i, 0, a, -0.5 / nf),
                    1 => (i, n - 1, a, 1.0 + 0.5 / nf),
                    2 => (0, i, -0.5 / nf, a),
                    _ => (n - 1, i, 1.0 + 0.5 / nf, a),
                };
                let (g, gs, gt) = dir_face(face_dir(f, s, t).normalize());
                texels.push((tx, ty));
                across.push((g, ((gs * nf) as u32).min(n - 1), ((gt * nf) as u32).min(n - 1)));
            }
            let inward = match e {
                0 => (0, 1),
                1 => (0, -1),
                2 => (1, 0),
                _ => (-1, 0),
            };
            out.push((f, texels, inward, across));
        }
    }
    out
}

/// Make the twelve cube edges continuous without moving content.
pub fn blend_cube_edges(faces: &mut [Image], band: usize) {
    let n = faces[0].width();
    let ch = faces[0].channels() as usize;
    let band = band.clamp(1, (n as usize / 2).max(1));
    let floor = if faces.iter().all(|f| f.data().iter().all(|v| *v >= 0.0)) { 0.0 } else { f32::MIN };
    let mut delta: Vec<Vec<f32>> = faces.iter().map(|f| vec![0.0; f.data().len()]).collect();
    for (f, texels, (ix, iy), across) in cube_edges(n) {
        let d: Vec<f32> = texels.iter().zip(&across).flat_map(|(&(x, y), &(g, gx, gy))| (0..ch).map(move |c| (x, y, g, gx, gy, c))).map(|(x, y, g, gx, gy, c)| faces[f].get(x, y, c) - faces[g].get(gx, gy, c)).collect();
        let corr = corrections(&d, ch, band, (n as f32 / 128.0).max(1.5), false);
        for (i, &(x, y)) in texels.iter().enumerate() {
            for k in 0..band {
                let (px, py) = (x as i64 + ix as i64 * k as i64, y as i64 + iy as i64 * k as i64);
                if px < 0 || py < 0 || px >= n as i64 || py >= n as i64 {
                    break;
                }
                for c in 0..ch {
                    delta[f][(py as usize * n as usize + px as usize) * ch + c] -= corr(i, c, k);
                }
            }
        }
    }
    for (face, d) in faces.iter_mut().zip(delta) {
        for (v, dv) in face.data_mut().iter_mut().zip(d) {
            *v = (*v + dv).max(floor);
        }
    }
}

/// Replace the cap within `size_deg` of a pole (`up` = zenith) by a fill from its rim. Returns
/// the blend weight written to each equirect pixel.
pub fn fix_pole(img: &mut Image, up: bool, size_deg: f32, fix: PoleFix, ctx: &RunContext) -> Result<Vec<f32>> {
    let (w, h) = img.dims();
    let cap = size_deg.to_radians();
    let view_half = (cap * 1.6).min(1.4);
    let fov = (view_half * 2.0).to_degrees();
    let rho = w as f32 / (2.0 * std::f32::consts::PI);
    let size = ((2.0 * view_half.tan() * rho).round() as u32).clamp(32, 2048);
    let view = View::new(0.0, if up { 90.0 } else { -90.0 }, fov, 1.0);
    let shot = render_view(img, &view, size, size);
    let angle = |d: Vec3| d.dot(view.fwd).clamp(-1.0, 1.0).acos();
    let hole: Vec<bool> = (0..size * size).map(|i| angle(view.dir(((i % size) as f32 + 0.5) / size as f32, ((i / size) as f32 + 0.5) / size as f32)) < cap).collect();
    let filled = match fix {
        PoleFix::None => return Ok(vec![0.0; (w * h) as usize]),
        PoleFix::Smooth => smooth_fill(&shot, &hole, false),
        PoleFix::Patchmatch => patch_fill(&shot, &hole, 1024, ctx)?,
    };
    let inner = if fix == PoleFix::Smooth { 0.5 } else { 0.85 };
    let rows = if up { 0..((cap / std::f32::consts::PI * h as f32).ceil() as u32 + 1).min(h) } else { h.saturating_sub((cap / std::f32::consts::PI * h as f32).ceil() as u32 + 1)..h };
    let ch = img.channels() as usize;
    let mut weights = vec![0.0f32; (w * h) as usize];
    let updates: Vec<(usize, f32, Vec<f32>)> = rows
        .into_par_iter()
        .flat_map_iter(|y| (0..w).map(move |x| (x, y)))
        .filter_map(|(x, y)| {
            let d = equirect_dir((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let a = angle(d);
            let wt = 1.0 - smooth(inner * cap, cap, a);
            if wt <= 0.0 {
                return None;
            }
            let (u, v) = view.uv(d)?;
            let mut px = vec![0.0; ch];
            bilinear(&filled, u * size as f32, v * size as f32, false, &mut px);
            Some(((y * w + x) as usize, wt, px))
        })
        .collect();
    let data = img.data_mut();
    for (i, wt, px) in updates {
        for c in 0..ch {
            data[i * ch + c] += (px[c] - data[i * ch + c]) * wt;
        }
        weights[i] = wt;
    }
    Ok(weights)
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Seam, pole and hole repair of an equirect. Returns the image and the changed area.
pub fn repair_equirect(ctx: &RunContext, img: &Image, hole: Option<&[bool]>, p: &RepairParams) -> Result<(Image, Vec<f32>)> {
    let (w, h) = img.dims();
    let mut out = img.clone();
    let mut changed = vec![0.0f32; (w * h) as usize];
    if let Some(hole) = hole.filter(|h| h.iter().any(|b| *b)) {
        ctx.progress(0.1, "filling holes");
        out = match p.holes {
            HoleFill::Patchmatch => patch_fill(&out, hole, SEARCH_SIZE, ctx)?,
            HoleFill::Smooth => smooth_fill(&out, hole, true),
        };
        hole.iter().zip(changed.iter_mut()).for_each(|(h, c)| *c = if *h { 1.0 } else { *c });
    }
    ctx.check_cancelled()?;
    let band = ((p.band * w as f32).round() as usize).max(2);
    match p.seam {
        SeamFix::None => {}
        SeamFix::Blend => {
            ctx.progress(0.4, "blending the seam");
            blend_equirect_seam(&mut out, band);
        }
        SeamFix::Patchmatch => {
            ctx.progress(0.4, "re-synthesising the seam");
            let half = w / 2;
            let shifted = shift(&out, half, 0);
            let r = (band / 2).max(2) as i64;
            let seam_hole: Vec<bool> = (0..w * h).map(|i| ((i % w) as i64 - half as i64).abs() < r).collect();
            out = shift(&patch_fill(&shifted, &seam_hole, SEARCH_SIZE, ctx)?, w - half, 0);
        }
    }
    if p.seam != SeamFix::None {
        for y in 0..h as usize {
            for k in 0..band.min(w as usize / 2) {
                let wt = falloff(k as f32 / band as f32);
                for x in [k, w as usize - 1 - k] {
                    let c = &mut changed[y * w as usize + x];
                    *c = c.max(wt);
                }
            }
        }
    }
    if p.poles != PoleFix::None {
        for (i, up) in [true, false].into_iter().enumerate() {
            ctx.check_cancelled()?;
            ctx.progress(0.6 + 0.2 * i as f32, "cleaning the poles");
            let wts = fix_pole(&mut out, up, p.pole_size, p.poles, ctx)?;
            changed.iter_mut().zip(wts).for_each(|(c, w)| *c = c.max(w));
        }
    }
    Ok((out, changed))
}

/// Seam and hole repair of cube faces. Holes are filled on an equirect copy and written back.
pub fn repair_cube(ctx: &RunContext, faces: &mut [Image], hole_faces: Option<Vec<Image>>, p: &RepairParams) -> Result<Vec<Image>> {
    let n = faces[0].width();
    let mut changed: Vec<Image> = (0..6).map(|_| Image::new(n, n, 1)).collect();
    if let Some(masks) = hole_faces.filter(|m| m.iter().any(|f| f.data().iter().any(|v| *v > 0.5))) {
        ctx.progress(0.1, "filling holes");
        let sky = Sky::Cube(faces.iter().cloned().map(Some).collect());
        let pano = convert_sky(ctx, &sky, Projection::Equirect, CubeLayout::default(), 4 * n, 0.0, 1, 0.0)?.image;
        let msky = Sky::Cube(masks.iter().cloned().map(Some).collect());
        let mpano = convert_sky(ctx, &msky, Projection::Equirect, CubeLayout::default(), 4 * n, 0.0, 1, 0.0)?.image;
        let hole: Vec<bool> = mpano.data().iter().map(|v| *v > 0.25).collect();
        let filled = match p.holes {
            HoleFill::Patchmatch => patch_fill(&pano, &hole, SEARCH_SIZE, ctx)?,
            HoleFill::Smooth => smooth_fill(&pano, &hole, true),
        };
        let (pw, ph) = filled.dims();
        for (f, face) in faces.iter_mut().enumerate() {
            let ch = face.channels() as usize;
            for y in 0..n {
                for x in 0..n {
                    let m = masks[f].get(x, y, 0).clamp(0.0, 1.0);
                    if m <= 0.0 {
                        continue;
                    }
                    let d = face_dir(f, (x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32).normalize();
                    let (u, v) = equirect_uv(d);
                    let mut px = vec![0.0; ch];
                    bilinear(&filled, u * pw as f32, v * ph as f32, true, &mut px);
                    let o = face.pixel_mut(x, y);
                    for c in 0..ch {
                        o[c] += (px[c] - o[c]) * m;
                    }
                    changed[f].pixel_mut(x, y)[0] = m;
                }
            }
        }
    }
    if p.seam != SeamFix::None {
        ctx.progress(0.6, "blending the cube edges");
        let band = ((p.band * n as f32).round() as usize).max(2);
        blend_cube_edges(faces, band);
        for c in &mut changed {
            for y in 0..n {
                for x in 0..n {
                    let k = x.min(y).min(n - 1 - x).min(n - 1 - y) as f32;
                    let v = &mut c.pixel_mut(x, y)[0];
                    *v = v.max(falloff(k / band as f32));
                }
            }
        }
    }
    Ok(changed)
}

#[generator]
#[derive(Default)]
pub struct Repair;

impl TypedGenerator for Repair {
    type Params = RepairParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("sky.seamless", 1, "Sky: repair seams and poles", Category::Sky)
            .description(
                "Makes an equirect or cube map sky seamless: blends or re-synthesises the 360 degree seam (or the twelve cube edges), cleans pinched or smeared poles, and fills the white area of an optional mask (mirror ball blind spot, tripod, missing faces).",
            )
            .alias("sky-seamless")
            .input(PortSpec::image("image").kind(MapKind::Environment).required().doc("Equirect (2:1) or cube map layout"))
            .input(PortSpec::image("mask").kind(MapKind::Mask).doc("White = fill (same size as image)"))
            .output(PortSpec::image("image").kind(MapKind::Environment).required())
            .output(PortSpec::image("mask").kind(MapKind::Mask).required().doc("Changed area"))
            .example("Fix the seam and poles of a stitched panorama", "sigmaray sky.seamless pano.hdr -o out/")
            .example("Remove a tripod at the nadir", "sigmaray sky.seamless pano.jpg --poles patchmatch --pole-size 15 -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let img = inputs.image("image")?;
        let mask = inputs.opt_image("mask");
        if let Some(m) = mask
            && m.dims() != img.dims()
        {
            return Err(Error::input(format!("mask is {}x{}, but image is {}x{}", m.width(), m.height(), img.width(), img.height())));
        }
        let (image, changed) = if is_cube(img, p.projection, p.layout) {
            let layout = cube_layout(img, p.layout)?;
            let mut faces = layout.split(img)?;
            let masks = mask.map(|m| layout.split(&m.to_channels(1))).transpose()?;
            let changed = repair_cube(ctx, &mut faces, masks, &p)?;
            (layout.assemble(&faces), layout.assemble(&changed))
        } else {
            let hole = mask.map(|m| m.to_channels(1).data().iter().map(|v| *v > 0.5).collect::<Vec<bool>>());
            let (out, changed) = repair_equirect(ctx, img, hole.as_deref(), &p)?;
            let (w, h) = out.dims();
            (out, mask_image(w, h, changed))
        };
        ctx.progress(1.0, "done");
        Ok(Ports::single("image", env(image)).with("mask", changed.with_kind(MapKind::Mask)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seamless::seam_ratios;

    fn noisy_pano(w: u32) -> Image {
        let h = w / 2;
        Image::from_fn(w, h, 3, |x, y, px| {
            let d = equirect_dir((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let n = ((x * 7919 + y * 104729) % 97) as f32 / 97.0 * 0.05;
            px.copy_from_slice(&[d.x * 0.3 + 0.5 + n, d.y * 0.3 + 0.5, 0.5 + n]);
        })
        .with_kind(MapKind::Environment)
    }

    #[test]
    fn blend_removes_an_exposure_step_at_the_seam() {
        let mut pano = noisy_pano(256);
        // Brighten the right half: a stitching exposure step at u = 0 / 1.
        for y in 0..128 {
            for x in 128..256 {
                pano.pixel_mut(x, y).iter_mut().for_each(|v| *v += 0.2);
            }
        }
        let before = seam_ratios(&pano).0;
        let (out, changed) = repair_equirect(&RunContext::new(), &pano, None, &RepairParams { poles: PoleFix::None, ..Default::default() }).unwrap();
        let after = seam_ratios(&out).0;
        assert!(after < 1.5 && after < before / 4.0, "{before} -> {after}");
        assert_eq!(out.pixel(128, 64), pano.pixel(128, 64), "content away from the seam is untouched");
        assert!(changed[64 * 256] > 0.9);
    }

    #[test]
    fn poles_become_uniform() {
        let w = 256;
        let pano = Image::from_fn(w, w / 2, 3, |x, y, px| {
            let v = if y < 6 { (x % 16) as f32 / 16.0 } else { 0.5 };
            px.copy_from_slice(&[v, v, v]);
        });
        let (out, _) = repair_equirect(&RunContext::new(), &pano, None, &RepairParams { seam: SeamFix::None, pole_size: 10.0, ..Default::default() }).unwrap();
        let row: Vec<f32> = (0..w).map(|x| out.get(x, 0, 0)).collect();
        let (lo, hi) = row.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(hi - lo < 0.1, "top row spread {}", hi - lo);
    }

    #[test]
    fn cube_edges_meet_after_blending() {
        let n = 32;
        let mut faces: Vec<Image> = (0..6).map(|f| Image::filled(n, n, 3, &[f as f32 * 0.15; 4])).collect();
        let err = |faces: &[Image]| cube_edges(n).iter().map(|(f, t, _, a)| t.iter().zip(a).map(|(&(x, y), &(g, gx, gy))| (faces[*f].get(x, y, 0) - faces[g].get(gx, gy, 0)).abs()).sum::<f32>()).sum::<f32>();
        let before = err(&faces);
        blend_cube_edges(&mut faces, 6);
        // Edges meet exactly; only the texels near the eight corners keep part of the step.
        assert!(err(&faces) < before * 0.4, "{} -> {}", before, err(&faces));
        assert!((faces[4].get(16, 16, 0) - 0.6).abs() < 1e-6, "face centres keep their value");
    }
}
