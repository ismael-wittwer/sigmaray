//! CPU image processing primitives shared by generators, the baker and AI pre/post-processing.

use rayon::prelude::*;

use crate::{Image, Wrap};

/// Separable gaussian blur. `sigma` is in pixels.
pub fn gaussian_blur(img: &Image, sigma: f32, wrap: Wrap) -> Image {
    if sigma <= 0.05 {
        return img.clone();
    }
    let radius = (sigma * 3.0).ceil() as i64;
    let mut kernel: Vec<f32> = (-radius..=radius).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);
    let h = convolve_1d(img, &kernel, true, wrap);
    convolve_1d(&h, &kernel, false, wrap)
}

fn convolve_1d(img: &Image, kernel: &[f32], horizontal: bool, wrap: Wrap) -> Image {
    let w = img.width();
    let ch = img.channels() as usize;
    let r = (kernel.len() / 2) as i64;
    let mut out = img.clone();
    out.data_mut().par_chunks_mut(w as usize * ch).enumerate().for_each(|(y, row)| {
        for x in 0..w as i64 {
            for c in 0..ch {
                let mut acc = 0.0;
                for (k, kv) in kernel.iter().enumerate() {
                    let o = k as i64 - r;
                    let v = if horizontal { img.fetch(x + o, y as i64, c, wrap) } else { img.fetch(x, y as i64 + o, c, wrap) };
                    acc += v * kv;
                }
                row[x as usize * ch + c] = acc;
            }
        }
    });
    out
}

/// Fast box blur using running sums (O(1) per pixel regardless of radius).
pub fn box_blur(img: &Image, radius: u32, wrap: Wrap) -> Image {
    if radius == 0 {
        return img.clone();
    }
    let pass = |src: &Image, horizontal: bool| -> Image {
        let (w, h) = src.dims();
        let ch = src.channels() as usize;
        let r = radius as i64;
        let norm = 1.0 / (2 * r + 1) as f32;
        let mut out = src.clone();
        let lines = if horizontal { h } else { w };
        let len = if horizontal { w } else { h } as i64;
        let results: Vec<Vec<f32>> = (0..lines)
            .into_par_iter()
            .map(|line| {
                let get = |i: i64, c: usize| {
                    if horizontal { src.fetch(i, line as i64, c, wrap) } else { src.fetch(line as i64, i, c, wrap) }
                };
                let mut res = vec![0.0f32; len as usize * ch];
                for c in 0..ch {
                    let mut acc: f32 = (-r..=r).map(|i| get(i, c)).sum();
                    for i in 0..len {
                        res[i as usize * ch + c] = acc * norm;
                        acc += get(i + r + 1, c) - get(i - r, c);
                    }
                }
                res
            })
            .collect();
        for (line, res) in results.into_iter().enumerate() {
            for i in 0..len as usize {
                let (x, y) = if horizontal { (i as u32, line as u32) } else { (line as u32, i as u32) };
                out.pixel_mut(x, y).copy_from_slice(&res[i * ch..(i + 1) * ch]);
            }
        }
        out
    };
    let h = pass(img, true);
    pass(&h, false)
}

/// Resampling filter for [`resize`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Bilinear,
    /// Area-averaging when downscaling, bicubic (Catmull-Rom) when upscaling.
    Auto,
}

pub fn resize(img: &Image, width: u32, height: u32, filter: Filter, wrap: Wrap) -> Image {
    if img.dims() == (width, height) {
        return img.clone();
    }
    let (sw, sh) = img.dims();
    let ch = img.channels() as usize;
    let downscale = width < sw || height < sh;
    let mut out = if filter == Filter::Auto && downscale {
        // Pre-blur to avoid aliasing, then sample bilinearly.
        let sigma = ((sw as f32 / width as f32).max(sh as f32 / height as f32) - 1.0) * 0.5;
        let src = gaussian_blur(img, sigma, wrap);
        Image::from_fn(width, height, img.channels(), |x, y, px| {
            let u = (x as f32 + 0.5) / width as f32;
            let v = (y as f32 + 0.5) / height as f32;
            for (c, p) in px.iter_mut().enumerate().take(ch) {
                *p = src.sample_bilinear(u, v, c, wrap);
            }
        })
    } else if filter == Filter::Auto {
        Image::from_fn(width, height, img.channels(), |x, y, px| {
            let fx = (x as f32 + 0.5) / width as f32 * sw as f32 - 0.5;
            let fy = (y as f32 + 0.5) / height as f32 * sh as f32 - 0.5;
            let (ix, iy) = (fx.floor() as i64, fy.floor() as i64);
            let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
            let wx = catmull_rom_weights(tx);
            let wy = catmull_rom_weights(ty);
            for (c, p) in px.iter_mut().enumerate().take(ch) {
                let mut acc = 0.0;
                for (j, wyj) in wy.iter().enumerate() {
                    for (i, wxi) in wx.iter().enumerate() {
                        acc += img.fetch(ix + i as i64 - 1, iy + j as i64 - 1, c, wrap) * wxi * wyj;
                    }
                }
                *p = acc;
            }
        })
    } else {
        Image::from_fn(width, height, img.channels(), |x, y, px| {
            let u = (x as f32 + 0.5) / width as f32;
            let v = (y as f32 + 0.5) / height as f32;
            for (c, p) in px.iter_mut().enumerate().take(ch) {
                *p = img.sample_bilinear(u, v, c, wrap);
            }
        })
    };
    out.color_space = img.color_space;
    out.kind = img.kind;
    out
}

fn catmull_rom_weights(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [-0.5 * t3 + t2 - 0.5 * t, 1.5 * t3 - 2.5 * t2 + 1.0, -1.5 * t3 + 2.0 * t2 + 0.5 * t, 0.5 * t3 - 0.5 * t2]
}

/// Resize so the longest side is at most `max_side` (no-op if already smaller).
pub fn fit_within(img: &Image, max_side: u32, wrap: Wrap) -> Image {
    let (w, h) = img.dims();
    let longest = w.max(h);
    if longest <= max_side {
        return img.clone();
    }
    let s = max_side as f32 / longest as f32;
    resize(img, ((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1), Filter::Auto, wrap)
}

/// Gradient kernel used for normal map generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientKernel {
    Sobel,
    Scharr,
    CentralDifference,
}

/// Image gradients (dx, dy) of channel 0 in units of value per pixel.
pub fn gradient(img: &Image, kernel: GradientKernel, wrap: Wrap) -> (Image, Image) {
    let (w, h) = img.dims();
    let f = |x: i64, y: i64| img.fetch(x, y, 0, wrap);
    let (a, b, norm) = match kernel {
        GradientKernel::Sobel => (1.0, 2.0, 8.0),
        GradientKernel::Scharr => (3.0, 10.0, 32.0),
        GradientKernel::CentralDifference => (0.0, 1.0, 2.0),
    };
    let dx = Image::from_fn_gray(w, h, |x, y| {
        let (x, y) = (x as i64, y as i64);
        (a * (f(x + 1, y - 1) - f(x - 1, y - 1)) + b * (f(x + 1, y) - f(x - 1, y)) + a * (f(x + 1, y + 1) - f(x - 1, y + 1))) / norm
    });
    let dy = Image::from_fn_gray(w, h, |x, y| {
        let (x, y) = (x as i64, y as i64);
        (a * (f(x - 1, y + 1) - f(x - 1, y - 1)) + b * (f(x, y + 1) - f(x, y - 1)) + a * (f(x + 1, y + 1) - f(x + 1, y - 1))) / norm
    });
    (dx, dy)
}

/// Gaussian pyramid band decomposition: returns `levels` band-pass layers plus a low-pass residual.
/// Summing all returned images reconstructs the input.
pub fn frequency_bands(img: &Image, levels: usize, wrap: Wrap) -> Vec<Image> {
    let mut bands = Vec::with_capacity(levels + 1);
    let mut current = img.clone();
    let mut sigma = 1.0;
    for _ in 0..levels {
        let blurred = gaussian_blur(&current, sigma, wrap);
        bands.push(current.zip_map(&blurred, |a, b| a - b).expect("same size"));
        current = blurred;
        sigma *= 2.0;
    }
    bands.push(current);
    bands
}

/// Levels adjustment: remap [in_lo, in_hi] to [0,1] with gamma, then to [out_lo, out_hi].
pub fn levels(v: f32, in_lo: f32, in_hi: f32, gamma: f32, out_lo: f32, out_hi: f32) -> f32 {
    let t = ((v - in_lo) / (in_hi - in_lo).max(1e-6)).clamp(0.0, 1.0);
    let t = t.powf(1.0 / gamma.max(1e-3));
    out_lo + t * (out_hi - out_lo)
}

/// Smooth contrast curve centered on `pivot`; `amount` in -1..1.
pub fn contrast(v: f32, amount: f32, pivot: f32) -> f32 {
    let k = (1.0 + amount.clamp(-0.99, 0.99)) / (1.0 - amount.clamp(-0.99, 0.99));
    (v - pivot) * k + pivot
}

/// Piecewise-linear curve through sorted control points (x, y) in 0..1.
pub fn curve(v: f32, points: &[[f32; 2]]) -> f32 {
    if points.is_empty() {
        return v;
    }
    if v <= points[0][0] {
        return points[0][1];
    }
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if v <= b[0] {
            let t = (v - a[0]) / (b[0] - a[0]).max(1e-6);
            return a[1] + t * (b[1] - a[1]);
        }
    }
    points[points.len() - 1][1]
}

/// Histogram matching of channel values from `src` onto the distribution of `reference`.
pub fn histogram_match(src: &Image, reference: &Image) -> Image {
    const BINS: usize = 1024;
    let ch = src.channels() as usize;
    let refc = reference.to_channels(src.channels());
    let mut out = src.clone();
    for c in 0..ch {
        let cdf = |img: &Image| -> (Vec<f32>, f32, f32) {
            let vals: Vec<f32> = img.data().iter().skip(c).step_by(ch).copied().collect();
            let lo = vals.iter().cloned().fold(f32::INFINITY, f32::min);
            let hi = vals.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
            let range = (hi - lo).max(1e-8);
            let mut hist = vec![0f32; BINS];
            for v in &vals {
                hist[(((v - lo) / range) * (BINS - 1) as f32) as usize] += 1.0;
            }
            let mut acc = 0.0;
            for h in hist.iter_mut() {
                acc += *h;
                *h = acc / vals.len() as f32;
            }
            (hist, lo, range)
        };
        let (scdf, slo, srange) = cdf(src);
        let (rcdf, rlo, rrange) = cdf(&refc);
        let lut: Vec<f32> = scdf
            .iter()
            .map(|&p| {
                let idx = rcdf.partition_point(|&q| q < p).min(BINS - 1);
                rlo + idx as f32 / (BINS - 1) as f32 * rrange
            })
            .collect();
        out.data_mut().par_chunks_exact_mut(ch).for_each(|px| {
            let i = (((px[c] - slo) / srange) * (BINS - 1) as f32).clamp(0.0, (BINS - 1) as f32) as usize;
            px[c] = lut[i];
        });
    }
    out
}

/// Fill pixels where `mask` is 0 by iteratively averaging valid neighbours (UV padding / dilation).
/// `iterations` bounds how many pixels outward the fill grows.
pub fn dilate_masked(img: &mut Image, mask: &mut [bool], iterations: u32) {
    let (w, h) = img.dims();
    let ch = img.channels() as usize;
    for _ in 0..iterations {
        let src = img.clone();
        let src_mask = mask.to_vec();
        let updates: Vec<(usize, Vec<f32>)> = (0..h as usize * w as usize)
            .into_par_iter()
            .filter(|&i| !src_mask[i])
            .filter_map(|i| {
                let (x, y) = ((i % w as usize) as i64, (i / w as usize) as i64);
                let mut acc = vec![0.0; ch];
                let mut n = 0.0;
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let j = ny as usize * w as usize + nx as usize;
                    if src_mask[j] {
                        for (c, a) in acc.iter_mut().enumerate() {
                            *a += src.data()[j * ch + c];
                        }
                        n += 1.0;
                    }
                }
                (n > 0.0).then(|| (i, acc.into_iter().map(|a| a / n).collect()))
            })
            .collect();
        if updates.is_empty() {
            break;
        }
        for (i, v) in updates {
            img.data_mut()[i * ch..(i + 1) * ch].copy_from_slice(&v);
            mask[i] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_reconstruct() {
        let img = Image::from_fn_gray(32, 32, |x, y| ((x * 7 + y * 3) % 11) as f32 / 11.0);
        let bands = frequency_bands(&img, 3, Wrap::Repeat);
        let mut sum = Image::new(32, 32, 1);
        for b in &bands {
            sum = sum.zip_map(b, |a, b| a + b).unwrap();
        }
        for (a, b) in sum.data().iter().zip(img.data()) {
            assert!((a - b).abs() < 1e-4);
        }
    }

    #[test]
    fn box_blur_preserves_mean() {
        let img = Image::from_fn_gray(16, 16, |x, y| ((x ^ y) & 1) as f32);
        let b = box_blur(&img, 2, Wrap::Repeat);
        assert!((b.mean() - img.mean()).abs() < 1e-4);
    }

    #[test]
    fn gradient_of_ramp() {
        let img = Image::from_fn_gray(16, 16, |x, _| x as f32);
        let (dx, dy) = gradient(&img, GradientKernel::Sobel, Wrap::Clamp);
        assert!((dx.get(8, 8, 0) - 1.0).abs() < 1e-5);
        assert!(dy.get(8, 8, 0).abs() < 1e-5);
    }
}
