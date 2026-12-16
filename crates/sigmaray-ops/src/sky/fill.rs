//! Hole filling for sky maps: a smooth membrane fill and PatchMatch synthesis.

use rayon::prelude::*;
use sigmaray_core::imgproc::{self, Filter};
use sigmaray_core::{ColorSpace, Image, Wrap};
use sigmaray_sdk::prelude::*;

use crate::seamless::{patchmatch_fill_holes, remap};

struct Level {
    w: usize,
    h: usize,
    ch: usize,
    data: Vec<f32>,
    weight: Vec<f32>,
}

impl Level {
    fn idx(&self, x: i64, y: i64, wrap_x: bool) -> usize {
        let x = if wrap_x { x.rem_euclid(self.w as i64) } else { x.clamp(0, self.w as i64 - 1) };
        (y.clamp(0, self.h as i64 - 1) as usize) * self.w + x as usize
    }

    /// Pull: average the known children (weighted) into a half-size level.
    fn down(&self) -> Level {
        let (w, h, ch) = (self.w.div_ceil(2), self.h.div_ceil(2), self.ch);
        let mut data = vec![0.0; w * h * ch];
        let mut weight = vec![0.0; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut ws = 0.0;
                let o = y * w + x;
                for (sx, sy) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                    if sx >= self.w || sy >= self.h {
                        continue;
                    }
                    let i = sy * self.w + sx;
                    let wt = self.weight[i];
                    ws += wt;
                    for c in 0..ch {
                        data[o * ch + c] += self.data[i * ch + c] * wt;
                    }
                }
                if ws > 0.0 {
                    for c in 0..ch {
                        data[o * ch + c] /= ws;
                    }
                }
                weight[o] = ws.min(1.0);
            }
        }
        Level { w, h, ch, data, weight }
    }
}

/// Fill `hole` pixels with a smooth membrane interpolated from the known pixels around them
/// (pull-push followed by relaxation). With `wrap_x` the left and right edges are neighbours.
pub fn smooth_fill(img: &Image, hole: &[bool], wrap_x: bool) -> Image {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let ch = img.channels() as usize;
    if !hole.iter().any(|b| *b) || hole.iter().all(|b| *b) {
        return img.clone();
    }
    let mut levels = vec![Level { w, h, ch, data: img.data().to_vec(), weight: hole.iter().map(|b| if *b { 0.0 } else { 1.0 }).collect() }];
    while levels.last().unwrap().weight.iter().any(|w| *w < 1.0) && levels.last().unwrap().w.max(levels.last().unwrap().h) > 1 {
        let next = levels.last().unwrap().down();
        levels.push(next);
    }
    // Push: blend each level's unknown share with the upsampled coarser level, then relax.
    for li in (0..levels.len() - 1).rev() {
        let (coarse, fine) = {
            let (a, b) = levels.split_at_mut(li + 1);
            (&b[0], &mut a[li])
        };
        let (fw, fh) = (fine.w, fine.h);
        let mut tmp = vec![0.0f32; ch];
        for y in 0..fh {
            for x in 0..fw {
                let i = y * fw + x;
                let wt = fine.weight[i];
                if wt >= 1.0 {
                    continue;
                }
                let (cx, cy) = ((x as f32 + 0.5) * 0.5, (y as f32 + 0.5) * 0.5);
                sample(coarse, cx, cy, wrap_x, &mut tmp);
                for c in 0..ch {
                    fine.data[i * ch + c] = fine.data[i * ch + c] * wt + tmp[c] * (1.0 - wt);
                }
            }
        }
        relax(fine, wrap_x, if li == 0 { 24 } else { 8 });
    }
    let mut out = img.clone();
    let l0 = &levels[0];
    for (i, &is_hole) in hole.iter().enumerate() {
        if is_hole {
            out.data_mut()[i * ch..(i + 1) * ch].copy_from_slice(&l0.data[i * ch..(i + 1) * ch]);
        }
    }
    out
}

fn sample(l: &Level, fx: f32, fy: f32, wrap_x: bool, out: &mut [f32]) {
    let (x, y) = (fx - 0.5, fy - 0.5);
    let (x0, y0) = (x.floor() as i64, y.floor() as i64);
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let ch = l.ch;
    let (a, b, c, d) = (l.idx(x0, y0, wrap_x), l.idx(x0 + 1, y0, wrap_x), l.idx(x0, y0 + 1, wrap_x), l.idx(x0 + 1, y0 + 1, wrap_x));
    for k in 0..ch {
        let top = l.data[a * ch + k] * (1.0 - tx) + l.data[b * ch + k] * tx;
        let bot = l.data[c * ch + k] * (1.0 - tx) + l.data[d * ch + k] * tx;
        out[k] = top * (1.0 - ty) + bot * ty;
    }
}

/// Jacobi iterations on the pixels that were not fully known.
fn relax(l: &mut Level, wrap_x: bool, iters: usize) {
    let targets: Vec<usize> = (0..l.w * l.h).filter(|&i| l.weight[i] < 1.0).collect();
    let ch = l.ch;
    for _ in 0..iters {
        let snapshot = l.data.clone();
        let updates: Vec<(usize, Vec<f32>)> = targets
            .par_iter()
            .map(|&i| {
                let (x, y) = ((i % l.w) as i64, (i / l.w) as i64);
                let mut acc = vec![0.0f32; ch];
                for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                    let j = l.idx(nx, ny, wrap_x);
                    for c in 0..ch {
                        acc[c] += snapshot[j * ch + c] * 0.25;
                    }
                }
                let wt = l.weight[i];
                for c in 0..ch {
                    acc[c] = snapshot[i * ch + c] * wt + acc[c] * (1.0 - wt);
                }
                (i, acc)
            })
            .collect();
        for (i, v) in updates {
            l.data[i * ch..(i + 1) * ch].copy_from_slice(&v);
        }
    }
}

/// Colour guide for patch matching: HDR values are compressed so a bright sun does not dominate.
fn guide(img: &Image) -> Image {
    if img.color_space == ColorSpace::Linear {
        img.map(|v| {
            let v = v.max(0.0);
            (v / (1.0 + v)).sqrt()
        })
    } else {
        img.clone()
    }
}

/// Fill `hole` with patches copied from the rest of `img` (PatchMatch). The search runs at most
/// `max_side` pixels wide and the matches are scaled back up, so every filled pixel is a copy
/// of a full-resolution source pixel. Both axes wrap.
pub fn patch_fill(img: &Image, hole: &[bool], max_side: u32, ctx: &RunContext) -> Result<Image> {
    let (w, h) = img.dims();
    if !hole.iter().any(|b| *b) {
        return Ok(img.clone());
    }
    let s = (max_side.max(64) as f32 / w.max(h) as f32).min(1.0);
    if s >= 1.0 {
        let src = patchmatch_fill_holes(&guide(img), hole.to_vec(), 4, ctx)?;
        return Ok(remap(img, &src));
    }
    let (ww, wh) = (((w as f32 * s).round() as u32).max(8), ((h as f32 * s).round() as u32).max(8));
    let small = imgproc::resize(&guide(img), ww, wh, Filter::Auto, Wrap::Repeat);
    let mut small_hole = vec![false; (ww * wh) as usize];
    let (sx, sy) = (ww as f32 / w as f32, wh as f32 / h as f32);
    for y in 0..h {
        for x in 0..w {
            if hole[(y * w + x) as usize] {
                let (xs, ys) = (((x as f32 + 0.5) * sx) as u32, ((y as f32 + 0.5) * sy) as u32);
                small_hole[(ys.min(wh - 1) * ww + xs.min(ww - 1)) as usize] = true;
            }
        }
    }
    let src = patchmatch_fill_holes(&small, small_hole, 4, ctx)?;
    let full: Vec<(u32, u32)> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if !hole[i as usize] {
                return (x, y);
            }
            let (fx, fy) = ((x as f32 + 0.5) * sx, (y as f32 + 0.5) * sy);
            let (xs, ys) = ((fx as u32).min(ww - 1), (fy as u32).min(wh - 1));
            let (mx, my) = src[(ys * ww + xs) as usize];
            let ox = ((mx as f32 + fx.fract()) / sx) as i64;
            let oy = ((my as f32 + fy.fract()) / sy) as i64;
            (ox.rem_euclid(w as i64) as u32, oy.clamp(0, h as i64 - 1) as u32)
        })
        .collect();
    Ok(remap(img, &full))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_fill_interpolates_across_a_hole() {
        let img = Image::from_fn_gray(32, 8, |x, _| x as f32 / 31.0);
        let hole: Vec<bool> = (0..32 * 8).map(|i| (10..22).contains(&(i % 32))).collect();
        let mut holed = img.clone();
        for (i, h) in hole.iter().enumerate() {
            if *h {
                holed.data_mut()[i] = 5.0;
            }
        }
        let out = smooth_fill(&holed, &hole, false);
        let v = out.get(16, 4, 0);
        assert!((0.3..0.7).contains(&v), "{v}");
        assert_eq!(out.get(3, 4, 0), img.get(3, 4, 0));
    }
}
