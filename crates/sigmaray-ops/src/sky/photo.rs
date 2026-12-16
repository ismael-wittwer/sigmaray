//! A full sky from an ordinary photo, without AI.
//!
//! The photo is laid on a cylinder around the horizon (`fov` wide, centred at `pitch`). The rest
//! of that band is synthesised from patches of the photo (PatchMatch, wrapping around 360
//! degrees) or filled with mirrored copies, and continued a little above and below. Beyond
//! that the top and bottom rows fade into ever wider horizontal blurs until each pole is a
//! single colour, so the result has no seam and no pinched poles.

use std::f32::consts::PI;

use rayon::prelude::*;
use sigmaray_core::imgproc::{self, Filter};
use sigmaray_core::Wrap;

use super::fill::patch_fill;
use super::projection::bilinear;
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhotoMethod {
    /// Continue the photo with patches of itself (PatchMatch): natural, no mirror symmetry.
    #[default]
    Synthesize,
    /// Alternate the photo with mirrored copies around the horizon: fastest, but symmetric.
    Mirror,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FromPhotoParams {
    /// How the part of the sphere outside the photo is made.
    pub method: PhotoMethod,
    /// Horizontal field of view of the photo in degrees (a phone's main camera is about 70).
    #[schemars(range(min = 10.0, max = 270.0))]
    pub fov: f32,
    /// Camera tilt in degrees; positive when the photo looks up.
    #[schemars(range(min = -60.0, max = 60.0))]
    pub pitch: f32,
    /// Where the photo lands, in degrees around from the panorama centre.
    #[schemars(range(min = -180.0, max = 180.0))]
    pub yaw: f32,
    /// How far the photo is continued above and below before fading out, as a fraction of its height.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub extend: f32,
    /// Output width in pixels (the height is half). 0 = match the photo's detail.
    #[schemars(range(min = 0, max = 16384))]
    pub width: u32,
}

impl Default for FromPhotoParams {
    fn default() -> Self {
        Self { method: PhotoMethod::Synthesize, fov: 70.0, pitch: 0.0, yaw: 0.0, extend: 0.35, width: 0 }
    }
}

/// Working width of the PatchMatch search over the horizon band.
const SEARCH_SIZE: u32 = 1024;

/// Equirect width that keeps the photo's detail.
pub fn auto_width(photo_w: u32, fov_deg: f32) -> u32 {
    (((photo_w as f32 * 360.0 / fov_deg.clamp(10.0, 270.0)) / 8.0).round() as u32 * 8).clamp(512, 8192)
}

/// Equirect panorama and synthesised-area mask (white = not from the photo).
pub fn photo_to_equirect(ctx: &RunContext, photo: &Image, p: &FromPhotoParams) -> Result<(Image, Image)> {
    let (pw, ph) = photo.dims();
    if pw < 4 || ph < 4 {
        return Err(Error::input("the photo must be at least 4x4 pixels"));
    }
    let fov = p.fov.clamp(10.0, 270.0).to_radians();
    let width = if p.width == 0 { auto_width(pw, p.fov) } else { (p.width.max(16) / 2) * 2 };
    let height = width / 2;
    let rho = width as f32 / (2.0 * PI);
    let ch = photo.channels() as usize;

    // Horizon band ("strip"): x is longitude like the equirect, y is rho * tan(latitude).
    let copy_w = match p.method {
        // An even number of alternating copies, so the last mirrored copy meets the first.
        PhotoMethod::Mirror => width as f32 / (((2.0 * PI / fov) / 2.0).round() as u32 * 2).max(2) as f32,
        PhotoMethod::Synthesize => fov * rho,
    };
    let photo_w = (copy_w.round() as u32).clamp(4, width);
    let photo_h = ((ph as f32 * copy_w / pw as f32).round() as u32).max(4);
    let scaled = imgproc::resize(photo, photo_w, photo_h, Filter::Auto, Wrap::Clamp);
    let max_half = rho * 75f32.to_radians().tan();
    let ext = ((photo_h as f32 * p.extend).round() as u32).min((max_half - photo_h as f32 * 0.5).max(0.0) as u32);
    let sh = photo_h + 2 * ext;
    ctx.progress(0.1, "laying out the photo");

    let mut known = vec![0.0f32; (width * sh) as usize];
    let (strip, centre) = match p.method {
        PhotoMethod::Mirror => {
            let mut strip = Image::from_fn(width, sh, ch as u8, |x, y, px| {
                let c = (x as f32 / copy_w).floor();
                let mut local = (x as f32 + 0.5) - c * copy_w;
                if c as u32 % 2 == 1 {
                    local = copy_w - local;
                }
                let row = y as i64 - ext as i64;
                let row = if row < 0 { -row - 1 } else if row >= photo_h as i64 { 2 * photo_h as i64 - row - 1 } else { row };
                let row = row.clamp(0, photo_h as i64 - 1) as f32 + 0.5;
                bilinear(&scaled, local / copy_w * photo_w as f32, row, false, px);
            });
            strip.color_space = photo.color_space;
            for y in ext..ext + photo_h {
                for x in 0..(copy_w as u32).min(width) {
                    known[(y * width + x) as usize] = 1.0;
                }
            }
            (strip, copy_w * 0.5)
        }
        PhotoMethod::Synthesize => {
            let x0 = (width - photo_w) / 2;
            let mut strip = Image::new(width, sh, ch as u8);
            strip.color_space = photo.color_space;
            for y in 0..photo_h {
                for x in 0..photo_w {
                    strip.pixel_mut(x0 + x, ext + y).copy_from_slice(scaled.pixel(x, y));
                    known[((ext + y) * width + x0 + x) as usize] = 1.0;
                }
            }
            let hole: Vec<bool> = known.iter().map(|k| *k < 0.5).collect();
            ctx.progress(0.2, "synthesising the horizon");
            (patch_fill(&strip, &hole, SEARCH_SIZE, ctx)?, x0 as f32 + photo_w as f32 * 0.5)
        }
    };
    ctx.check_cancelled()?;
    ctx.progress(0.8, "projecting");
    let known_img = Image::from_vec(width, sh, 1, known)?;

    // Strip row for each equirect row (None above and below the band).
    let pitch = p.pitch.to_radians();
    let row_of = |y: u32| -> Option<f32> {
        let rel = (0.5 - (y as f32 + 0.5) / height as f32) * PI - pitch;
        if rel.abs() >= 85f32.to_radians() {
            return None;
        }
        let sy = sh as f32 * 0.5 - rho * rel.tan();
        (0.0..=sh as f32).contains(&sy).then_some(sy)
    };
    let shift = p.yaw / 360.0 * width as f32;
    let mut pano = Image::new(width, height, ch as u8);
    let mut mask = vec![1.0f32; (width * height) as usize];
    let rows: Vec<Option<(Vec<f32>, Vec<f32>)>> = (0..height)
        .into_par_iter()
        .map(|y| {
            let sy = row_of(y)?;
            let mut row = vec![0.0f32; width as usize * ch];
            let mut m = vec![0.0f32; width as usize];
            let mut k = [0.0f32];
            for x in 0..width {
                let sx = x as f32 + 0.5 - width as f32 * 0.5 - shift + centre;
                bilinear(&strip, sx, sy, true, &mut row[x as usize * ch..(x as usize + 1) * ch]);
                bilinear(&known_img, sx, sy, true, &mut k);
                m[x as usize] = 1.0 - k[0];
            }
            Some((row, m))
        })
        .collect();
    let mut band: Option<(u32, u32)> = None;
    for (y, r) in rows.into_iter().enumerate() {
        let Some((row, m)) = r else { continue };
        let y = y as u32;
        let off = (y * width) as usize;
        pano.data_mut()[off * ch..(off + width as usize) * ch].copy_from_slice(&row);
        mask[off..off + width as usize].copy_from_slice(&m);
        band = Some(band.map_or((y, y), |(a, _)| (a, y)));
    }
    let (top, bottom) = band.ok_or_else(|| Error::params("the photo does not reach the visible band; reduce `pitch`"))?;
    extend_to_poles(&mut pano, top, bottom);
    pano.color_space = photo.color_space;
    ctx.progress(1.0, "done");
    Ok((env(pano), mask_image(width, height, mask)))
}

/// Continue rows `top` (upwards) and `bottom` (downwards) to the poles with horizontal blurs
/// that widen until each pole row is the mean colour of its edge row.
fn extend_to_poles(pano: &mut Image, top: u32, bottom: u32) {
    let (w, h) = pano.dims();
    let ch = pano.channels() as usize;
    let row = |y: u32| pano.data()[(y * w) as usize * ch..((y + 1) * w) as usize * ch].to_vec();
    let mean = |r: &[f32]| (0..ch).map(|c| r.iter().skip(c).step_by(ch).sum::<f32>() / w as f32).collect::<Vec<f32>>();
    let (top_row, bottom_row) = (row(top), row(bottom));
    let (top_mean, bottom_mean) = (mean(&top_row), mean(&bottom_row));
    let below = h - 1 - bottom;
    let results: Vec<(u32, Vec<f32>)> = (0..h)
        .into_par_iter()
        .filter(|y| *y < top || *y > bottom)
        .map(|y| {
            let (base, avg, t) = if y < top { (&top_row, &top_mean, (top - y) as f32 / top as f32) } else { (&bottom_row, &bottom_mean, (y - bottom) as f32 / below as f32) };
            let r = (t * t * w as f32 * 0.5) as usize;
            let mut v = box_row(&box_row(base, ch, r), ch, r);
            let s = ((t - 0.5) / 0.5).clamp(0.0, 1.0);
            let fade = s * s * (3.0 - 2.0 * s);
            for (i, x) in v.iter_mut().enumerate() {
                *x += (avg[i % ch] - *x) * fade;
            }
            (y, v)
        })
        .collect();
    for (y, v) in results {
        let off = (y * w) as usize * ch;
        pano.data_mut()[off..off + v.len()].copy_from_slice(&v);
    }
}

/// Cyclic box blur of one row of `ch`-channel pixels.
fn box_row(row: &[f32], ch: usize, r: usize) -> Vec<f32> {
    let w = row.len() / ch;
    if r == 0 || w == 0 {
        return row.to_vec();
    }
    let r = r.min(w / 2);
    let n = (2 * r + 1) as f32;
    let mut out = vec![0.0; row.len()];
    for c in 0..ch {
        let at = |i: i64| row[i.rem_euclid(w as i64) as usize * ch + c];
        let mut acc: f32 = (-(r as i64)..=r as i64).map(at).sum();
        for x in 0..w as i64 {
            out[x as usize * ch + c] = acc / n;
            acc += at(x + r as i64 + 1) - at(x - r as i64);
        }
    }
    out
}

#[generator]
#[derive(Default)]
pub struct FromPhoto;

impl TypedGenerator for FromPhoto {
    type Params = FromPhotoParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("sky.from_photo", 1, "Sky: from photo", Category::Sky)
            .description(
                "Turns an ordinary photo into a seamless 360 degree equirect sky without AI: the photo is placed around the horizon, the rest of the ring is synthesised from its own patches (or mirrored), and the top and bottom fade into smooth, pinch-free poles. For painted completions use sky.cloud.",
            )
            .input(PortSpec::image("image").kind(MapKind::BaseColor).required().doc("Photo"))
            .output(PortSpec::image("image").kind(MapKind::Environment).required().doc("Equirect panorama (2:1)"))
            .output(PortSpec::image("mask").kind(MapKind::Mask).required().doc("Area not taken from the photo"))
            .example("Sky panorama from a landscape photo", "sigmaray sky.from_photo landscape.jpg --fov 75 -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let (pano, mask) = photo_to_equirect(ctx, inputs.image("image")?, &p)?;
        Ok(Ports::single("image", pano).with("mask", mask))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seamless::seam_ratios;

    fn photo() -> Image {
        Image::from_fn(96, 64, 3, |x, y, px| {
            let sky = y < 32;
            let n = ((x * 31 + y * 17) % 13) as f32 / 13.0 * 0.2;
            px.copy_from_slice(&if sky { [0.3 + n, 0.5 + n, 0.9] } else { [0.3, 0.25 + n, 0.1 + n] });
        })
    }

    #[test]
    fn photo_becomes_a_seamless_equirect() {
        for method in [PhotoMethod::Synthesize, PhotoMethod::Mirror] {
            let p = FromPhotoParams { method, width: 512, ..Default::default() };
            let (pano, mask) = photo_to_equirect(&RunContext::new(), &photo(), &p).unwrap();
            assert_eq!(pano.dims(), (512, 256));
            assert_eq!(pano.kind, MapKind::Environment);
            let (rx, _) = seam_ratios(&pano);
            assert!(rx < 1.6, "{method:?}: 360 seam ratio {rx}");
            // Pole rows are a single colour.
            let top: Vec<f32> = (0..512).map(|x| pano.get(x, 0, 2)).collect();
            assert!(top.iter().all(|v| (v - top[0]).abs() < 1e-3), "{method:?}: pinched pole");
            // The photo sits in the middle and is marked as known.
            assert!(mask.get(256, 128, 0) < 0.5);
            assert!(pano.get(256, 120, 2) > 0.7, "{method:?}: sky above the horizon");
            assert!(mask.get(10, 128, 0) > 0.5);
        }
    }
}
