use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::color::{linear_to_srgb, luminance, srgb_to_linear};
use crate::{ColorSpace, Error, MapKind, Result};

/// Storage precision used when encoding an image to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum BitDepth {
    #[serde(rename = "8")]
    U8,
    #[serde(rename = "16")]
    U16,
    #[serde(rename = "32")]
    F32,
}

impl std::str::FromStr for BitDepth {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "8" | "u8" => Ok(BitDepth::U8),
            "16" | "u16" => Ok(BitDepth::U16),
            "32" | "f32" => Ok(BitDepth::F32),
            _ => Err(format!("unknown bit depth '{s}' (expected 8, 16 or 32)")),
        }
    }
}

/// Edge handling when sampling outside the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum Wrap {
    /// Tileable textures: coordinates wrap around.
    #[default]
    Repeat,
    /// Coordinates are clamped to the border.
    Clamp,
}

/// An interleaved f32 image with 1, 2, 3 or 4 channels.
#[derive(Clone, PartialEq)]
pub struct Image {
    width: u32,
    height: u32,
    channels: u8,
    data: Vec<f32>,
    pub color_space: ColorSpace,
    pub kind: MapKind,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Image")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("channels", &self.channels)
            .field("color_space", &self.color_space)
            .field("kind", &self.kind)
            .finish()
    }
}

impl Image {
    pub fn new(width: u32, height: u32, channels: u8) -> Self {
        assert!((1..=4).contains(&channels), "channels must be 1..=4");
        Self { width, height, channels, data: vec![0.0; width as usize * height as usize * channels as usize], color_space: ColorSpace::NonColor, kind: MapKind::Generic }
    }

    pub fn filled(width: u32, height: u32, channels: u8, value: &[f32]) -> Self {
        let mut img = Self::new(width, height, channels);
        for px in img.data.chunks_exact_mut(channels as usize) {
            px.copy_from_slice(&value[..channels as usize]);
        }
        img
    }

    pub fn from_vec(width: u32, height: u32, channels: u8, data: Vec<f32>) -> Result<Self> {
        if !(1..=4).contains(&channels) {
            return Err(Error::input(format!("unsupported channel count {channels}")));
        }
        if data.len() != width as usize * height as usize * channels as usize {
            return Err(Error::input("pixel buffer length does not match dimensions"));
        }
        Ok(Self { width, height, channels, data, color_space: ColorSpace::NonColor, kind: MapKind::Generic })
    }

    /// Build a single channel image by evaluating `f(x, y)` for every pixel in parallel.
    pub fn from_fn_gray(width: u32, height: u32, f: impl Fn(u32, u32) -> f32 + Sync) -> Self {
        let mut img = Self::new(width, height, 1);
        img.data.par_chunks_mut(width as usize).enumerate().for_each(|(y, row)| {
            for (x, v) in row.iter_mut().enumerate() {
                *v = f(x as u32, y as u32);
            }
        });
        img
    }

    /// Build an image by evaluating `f(x, y, out)` for every pixel in parallel.
    pub fn from_fn(width: u32, height: u32, channels: u8, f: impl Fn(u32, u32, &mut [f32]) + Sync) -> Self {
        let mut img = Self::new(width, height, channels);
        let c = channels as usize;
        img.data.par_chunks_mut(width as usize * c).enumerate().for_each(|(y, row)| {
            for (x, px) in row.chunks_exact_mut(c).enumerate() {
                f(x as u32, y as u32, px);
            }
        });
        img
    }

    pub fn with_kind(mut self, kind: MapKind) -> Self {
        self.kind = kind;
        self.color_space = kind.color_space();
        self
    }

    pub fn with_color_space(mut self, cs: ColorSpace) -> Self {
        self.color_space = cs;
        self
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }
    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }
    #[inline]
    pub fn channels(&self) -> u8 {
        self.channels
    }
    #[inline]
    pub fn dims(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    #[inline]
    pub fn data(&self) -> &[f32] {
        &self.data
    }
    #[inline]
    pub fn data_mut(&mut self) -> &mut [f32] {
        &mut self.data
    }
    pub fn into_vec(self) -> Vec<f32> {
        self.data
    }
    pub fn pixel_count(&self) -> usize {
        self.width as usize * self.height as usize
    }

    #[inline]
    pub fn index(&self, x: u32, y: u32) -> usize {
        (y as usize * self.width as usize + x as usize) * self.channels as usize
    }

    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> &[f32] {
        let i = self.index(x, y);
        &self.data[i..i + self.channels as usize]
    }

    #[inline]
    pub fn pixel_mut(&mut self, x: u32, y: u32) -> &mut [f32] {
        let i = self.index(x, y);
        let c = self.channels as usize;
        &mut self.data[i..i + c]
    }

    #[inline]
    pub fn get(&self, x: u32, y: u32, c: usize) -> f32 {
        self.data[self.index(x, y) + c]
    }

    /// Integer-coordinate fetch with wrap handling.
    #[inline]
    pub fn fetch(&self, x: i64, y: i64, c: usize, wrap: Wrap) -> f32 {
        let (w, h) = (self.width as i64, self.height as i64);
        let (x, y) = match wrap {
            Wrap::Repeat => (x.rem_euclid(w), y.rem_euclid(h)),
            Wrap::Clamp => (x.clamp(0, w - 1), y.clamp(0, h - 1)),
        };
        self.data[(y as usize * self.width as usize + x as usize) * self.channels as usize + c]
    }

    /// Bilinear sample with pixel-center convention (u, v in 0..1).
    pub fn sample_bilinear(&self, u: f32, v: f32, c: usize, wrap: Wrap) -> f32 {
        let fx = u * self.width as f32 - 0.5;
        let fy = v * self.height as f32 - 0.5;
        let x0 = fx.floor();
        let y0 = fy.floor();
        let tx = fx - x0;
        let ty = fy - y0;
        let (x0, y0) = (x0 as i64, y0 as i64);
        let a = self.fetch(x0, y0, c, wrap);
        let b = self.fetch(x0 + 1, y0, c, wrap);
        let cc = self.fetch(x0, y0 + 1, c, wrap);
        let d = self.fetch(x0 + 1, y0 + 1, c, wrap);
        let top = a + (b - a) * tx;
        let bot = cc + (d - cc) * tx;
        top + (bot - top) * ty
    }

    /// A sub-rectangle, clamped to the image bounds.
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Image {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        let w = width.min(self.width - x).max(1);
        let h = height.min(self.height - y).max(1);
        let ch = self.channels as usize;
        let mut data = Vec::with_capacity(w as usize * h as usize * ch);
        for row in y..y + h {
            let start = (row as usize * self.width as usize + x as usize) * ch;
            data.extend_from_slice(&self.data[start..start + w as usize * ch]);
        }
        Image { width: w, height: h, channels: self.channels, data, color_space: self.color_space, kind: self.kind }
    }

    /// The RGB channels of `self` with `alpha` (same size, first channel) as a fourth channel.
    pub fn with_alpha(&self, alpha: &Image) -> Result<Image> {
        self.ensure_same_size(alpha)?;
        let rgb = self.to_channels(3);
        let mut out = Image::new(self.width, self.height, 4);
        out.color_space = self.color_space;
        out.kind = self.kind;
        let a_ch = alpha.channels as usize;
        out.data.par_chunks_exact_mut(4).zip(rgb.data.par_chunks_exact(3)).zip(alpha.data.par_chunks_exact(a_ch)).for_each(|((o, c), a)| {
            o[..3].copy_from_slice(c);
            o[3] = a[0];
        });
        Ok(out)
    }

    /// Extract one channel as a single-channel image.
    pub fn channel(&self, c: usize) -> Image {
        let ch = self.channels as usize;
        let c = c.min(ch - 1);
        let data = self.data.par_chunks_exact(ch).map(|p| p[c]).collect();
        Image { width: self.width, height: self.height, channels: 1, data, color_space: ColorSpace::NonColor, kind: MapKind::Generic }
    }

    /// Luminance (linear) as a single-channel image.
    pub fn luminance(&self) -> Image {
        let lin = self.to_linear();
        let ch = lin.channels as usize;
        let data = lin
            .data
            .par_chunks_exact(ch)
            .map(|p| match ch {
                1 | 2 => p[0],
                _ => luminance(p[0], p[1], p[2]),
            })
            .collect();
        Image { width: self.width, height: self.height, channels: 1, data, color_space: ColorSpace::NonColor, kind: MapKind::Generic }
    }

    /// Return a copy whose color data is linear. Non-color data is returned unchanged.
    pub fn to_linear(&self) -> Image {
        if self.color_space != ColorSpace::Srgb {
            return self.clone();
        }
        let mut out = self.clone();
        let ch = self.channels as usize;
        let color_ch = if ch == 2 || ch == 4 { ch - 1 } else { ch };
        out.data.par_chunks_exact_mut(ch).for_each(|p| {
            for v in p.iter_mut().take(color_ch) {
                *v = srgb_to_linear(*v);
            }
        });
        out.color_space = ColorSpace::Linear;
        out
    }

    /// Return a copy encoded as sRGB (only color images are converted).
    pub fn to_srgb(&self) -> Image {
        if self.color_space != ColorSpace::Linear {
            return self.clone();
        }
        let mut out = self.clone();
        let ch = self.channels as usize;
        let color_ch = if ch == 2 || ch == 4 { ch - 1 } else { ch };
        out.data.par_chunks_exact_mut(ch).for_each(|p| {
            for v in p.iter_mut().take(color_ch) {
                *v = linear_to_srgb(*v);
            }
        });
        out.color_space = ColorSpace::Srgb;
        out
    }

    /// Convert to a given channel count (gray <-> rgb <-> rgba).
    pub fn to_channels(&self, channels: u8) -> Image {
        if channels == self.channels {
            return self.clone();
        }
        let src = self.channels as usize;
        let dst = channels as usize;
        let mut out = Image::new(self.width, self.height, channels);
        out.color_space = self.color_space;
        out.kind = self.kind;
        out.data.par_chunks_exact_mut(dst).zip(self.data.par_chunks_exact(src)).for_each(|(o, i)| {
            let (r, g, b, a) = match src {
                1 => (i[0], i[0], i[0], 1.0),
                2 => (i[0], i[0], i[0], i[1]),
                3 => (i[0], i[1], i[2], 1.0),
                _ => (i[0], i[1], i[2], i[3]),
            };
            match dst {
                1 => o[0] = if src >= 3 { luminance(r, g, b) } else { r },
                2 => {
                    o[0] = if src >= 3 { luminance(r, g, b) } else { r };
                    o[1] = a;
                }
                3 => o.copy_from_slice(&[r, g, b]),
                _ => o.copy_from_slice(&[r, g, b, a]),
            }
        });
        out
    }

    pub fn map_inplace(&mut self, f: impl Fn(f32) -> f32 + Sync) {
        self.data.par_iter_mut().for_each(|v| *v = f(*v));
    }

    pub fn map(&self, f: impl Fn(f32) -> f32 + Sync) -> Image {
        let mut out = self.clone();
        out.map_inplace(f);
        out
    }

    /// Combine two same-sized images value by value.
    pub fn zip_map(&self, other: &Image, f: impl Fn(f32, f32) -> f32 + Sync) -> Result<Image> {
        self.ensure_same_size(other)?;
        let other = other.to_channels(self.channels);
        let mut out = self.clone();
        out.data.par_iter_mut().zip(other.data.par_iter()).for_each(|(a, b)| *a = f(*a, *b));
        Ok(out)
    }

    pub fn ensure_same_size(&self, other: &Image) -> Result<()> {
        if self.dims() != other.dims() {
            return Err(Error::input(format!("image sizes differ: {}x{} vs {}x{}", self.width, self.height, other.width, other.height)));
        }
        Ok(())
    }

    /// Min and max over all values.
    pub fn min_max(&self) -> (f32, f32) {
        self.data
            .par_iter()
            .fold(|| (f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v)))
            .reduce(|| (f32::INFINITY, f32::NEG_INFINITY), |a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    pub fn mean(&self) -> f32 {
        if self.data.is_empty() {
            return 0.0;
        }
        (self.data.par_iter().map(|&v| v as f64).sum::<f64>() / self.data.len() as f64) as f32
    }

    /// Remap values to 0..1 using the image's own min/max.
    pub fn normalized(&self) -> Image {
        let (lo, hi) = self.min_max();
        let range = (hi - lo).max(1e-8);
        self.map(|v| (v - lo) / range)
    }

    pub fn clamp01(&mut self) {
        self.map_inplace(|v| v.clamp(0.0, 1.0));
    }

    /// Stable content hash, used for graph caching and output manifests.
    pub fn content_hash(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.width.to_le_bytes());
        h.update(self.height.to_le_bytes());
        h.update([self.channels]);
        h.update(format!("{:?}{:?}", self.color_space, self.kind).as_bytes());
        h.update(bytemuck::cast_slice::<f32, u8>(&self.data));
        hex::encode(h.finalize())
    }

    /// Stack single-channel images into one multi-channel image.
    pub fn stack(channels: &[&Image]) -> Result<Image> {
        let first = channels.first().ok_or_else(|| Error::input("no channels to stack"))?;
        let n = channels.len();
        if n > 4 {
            return Err(Error::input("at most 4 channels can be stacked"));
        }
        for c in channels {
            first.ensure_same_size(c)?;
        }
        let gray: Vec<Image> = channels.iter().map(|c| c.to_channels(1)).collect();
        let mut out = Image::new(first.width, first.height, n as u8);
        out.data.par_chunks_exact_mut(n).enumerate().for_each(|(i, px)| {
            for (c, v) in px.iter_mut().enumerate() {
                *v = gray[c].data[i];
            }
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_fetch() {
        let img = Image::from_fn_gray(4, 4, |x, y| (x + y * 4) as f32);
        assert_eq!(img.fetch(-1, 0, 0, Wrap::Repeat), 3.0);
        assert_eq!(img.fetch(-1, 0, 0, Wrap::Clamp), 0.0);
        assert_eq!(img.fetch(4, 4, 0, Wrap::Repeat), 0.0);
    }

    #[test]
    fn channel_conversion() {
        let img = Image::filled(2, 2, 3, &[1.0, 0.0, 0.0]);
        let g = img.to_channels(1);
        assert!((g.get(0, 0, 0) - 0.2126).abs() < 1e-6);
        let rgba = img.to_channels(4);
        assert_eq!(rgba.pixel(1, 1), &[1.0, 0.0, 0.0, 1.0]);
    }
}
