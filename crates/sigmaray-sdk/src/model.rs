//! Declarative image-model pipeline: preprocessing, inference through the host's [`ModelRuntime`]
//! and postprocessing. Shared by the built-in AI generators and no-code ONNX plugins
//! (`generator.toml` with `type = "onnx"`).
//!
//! [`ModelRuntime`]: crate::ModelRuntime

use serde::{Deserialize, Serialize};
use sigmaray_core::imgproc::{Filter, resize};
use sigmaray_core::{ColorSpace, Error, Image, Result, Wrap};

use crate::{RunContext, Tensor};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ModelColor {
    #[default]
    Rgb,
    Bgr,
    Gray,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    Nchw,
    Nhwc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Normalize {
    /// Use raw values.
    #[default]
    None,
    /// Stretch to 0..1 (relative depth models).
    MinMax,
    /// Robust 1st..99th percentile stretch.
    Percentile,
    Sigmoid,
    /// Map -1..1 to 0..1.
    Tanh,
    Clamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TileSpec {
    /// Tile size in model pixels (processed at native resolution).
    pub size: u32,
    #[serde(default = "default_overlap")]
    pub overlap: u32,
}

fn default_overlap() -> u32 {
    32
}

/// How to feed an image to a model and decode its output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageModelSpec {
    /// Model id known to the model manager.
    pub model: String,
    /// Tensor input name (positional when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_name: Option<String>,
    #[serde(default)]
    pub color: ModelColor,
    #[serde(default)]
    pub layout: Layout,
    /// Size-1 dimensions before the image ones (2 for models taking [batch, views, C, H, W]).
    #[serde(default = "one")]
    pub leading_dims: u32,
    /// Fixed input size `[width, height]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// Scale so the longest side equals this (keeps aspect ratio).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_side: Option<u32>,
    /// Round model input dimensions to a multiple of this (e.g. 14 for ViT patch size).
    #[serde(default = "one")]
    pub multiple_of: u32,
    /// Values in 0..1 are multiplied by `scale`, then `(v - mean) / std`.
    #[serde(default = "one_f")]
    pub scale: f32,
    #[serde(default = "zeros")]
    pub mean: [f32; 3],
    #[serde(default = "ones")]
    pub std: [f32; 3],
    /// Feed linear values instead of sRGB-encoded ones.
    #[serde(default)]
    pub linear: bool,
    /// Which model output to decode.
    #[serde(default)]
    pub output_index: usize,
    #[serde(default)]
    pub output_layout: Layout,
    /// Output values are divided by this before normalization (e.g. 255).
    #[serde(default = "one_f")]
    pub output_scale: f32,
    #[serde(default)]
    pub normalize: Normalize,
    #[serde(default)]
    pub invert: bool,
    /// Output resolution relative to the input (e.g. 4 for a 4x upscaler).
    #[serde(default = "one")]
    pub upscale: u32,
    /// Process in overlapping tiles at native resolution instead of resizing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile: Option<TileSpec>,
}

fn one() -> u32 {
    1
}
fn one_f() -> f32 {
    1.0
}
fn zeros() -> [f32; 3] {
    [0.0; 3]
}
fn ones() -> [f32; 3] {
    [1.0; 3]
}

impl ImageModelSpec {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            input_name: None,
            color: ModelColor::Rgb,
            layout: Layout::Nchw,
            leading_dims: 1,
            size: None,
            max_side: None,
            multiple_of: 1,
            scale: 1.0,
            mean: [0.0; 3],
            std: [1.0; 3],
            linear: false,
            output_index: 0,
            output_layout: Layout::Nchw,
            output_scale: 1.0,
            normalize: Normalize::None,
            invert: false,
            upscale: 1,
            tile: None,
        }
    }

    /// ImageNet mean/std normalization.
    pub fn imagenet(mut self) -> Self {
        self.mean = [0.485, 0.456, 0.406];
        self.std = [0.229, 0.224, 0.225];
        self
    }

    fn model_dims(&self, w: u32, h: u32) -> (u32, u32) {
        let m = self.multiple_of.max(1);
        let round = |v: f32| (((v / m as f32).round() as u32).max(1)) * m;
        match (self.size, self.max_side) {
            (Some([sw, sh]), _) => (sw, sh),
            (None, Some(max)) => {
                let s = max as f32 / w.max(h) as f32;
                (round(w as f32 * s), round(h as f32 * s))
            }
            (None, None) => (round(w as f32), round(h as f32)),
        }
    }

    fn channels(&self) -> usize {
        if self.color == ModelColor::Gray { 1 } else { 3 }
    }

    /// Encode an image (already at model resolution) as a `[1, C, H, W]` / `[1, H, W, C]` tensor.
    pub fn to_tensor(&self, img: &Image) -> Result<Tensor> {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let c = self.channels();
        let src = if self.linear { img.to_linear() } else { img.to_srgb() };
        let src = src.to_channels(if c == 1 { 1 } else { 3 });
        let mut data = vec![0.0; w * h * c];
        for y in 0..h {
            for x in 0..w {
                let px = src.pixel(x as u32, y as u32);
                for ch in 0..c {
                    let srcc = if self.color == ModelColor::Bgr { 2 - ch } else { ch };
                    let v = (px[srcc] * self.scale - self.mean[ch]) / self.std[ch];
                    let i = match self.layout {
                        Layout::Nchw => ch * w * h + y * w + x,
                        Layout::Nhwc => (y * w + x) * c + ch,
                    };
                    data[i] = v;
                }
            }
        }
        let mut shape = vec![1; self.leading_dims as usize];
        shape.extend(match self.layout {
            Layout::Nchw => [c, h, w],
            Layout::Nhwc => [h, w, c],
        });
        Tensor::new(shape, data)
    }

    /// Decode a model output tensor into an image (no normalization).
    pub fn from_tensor(&self, t: &Tensor) -> Result<Image> {
        let dims: Vec<usize> = t.shape.iter().copied().filter(|d| *d != 1).collect();
        let (c, h, w) = match (self.output_layout, dims.as_slice()) {
            (_, [h, w]) => (1, *h, *w),
            (Layout::Nchw, [c, h, w]) if *c <= 4 => (*c, *h, *w),
            (Layout::Nhwc, [h, w, c]) if *c <= 4 => (*c, *h, *w),
            // Tensors with a singleton spatial dimension or batch > 1 are not images.
            _ => return Err(Error::other(format!("model output shape {:?} is not an image", t.shape))),
        };
        let mut data = vec![0.0; w * h * c];
        for y in 0..h {
            for x in 0..w {
                for ch in 0..c {
                    let i = match self.output_layout {
                        Layout::Nchw => ch * w * h + y * w + x,
                        Layout::Nhwc => (y * w + x) * c + ch,
                    };
                    data[(y * w + x) * c + ch] = t.data[i] / self.output_scale;
                }
            }
        }
        Image::from_vec(w as u32, h as u32, c as u8, data)
    }

    fn infer(&self, ctx: &RunContext, img: &Image) -> Result<Image> {
        let tensor = self.to_tensor(img)?;
        let mut outs = ctx.models().run_model(&self.model, vec![(self.input_name.clone(), tensor)])?;
        if self.output_index >= outs.len() {
            return Err(Error::other(format!("model '{}' has {} output(s), wanted index {}", self.model, outs.len(), self.output_index)));
        }
        self.from_tensor(&outs.swap_remove(self.output_index))
    }

    fn postprocess(&self, mut img: Image) -> Image {
        match self.normalize {
            Normalize::None => {}
            Normalize::MinMax => img = img.normalized(),
            Normalize::Percentile => {
                let mut v: Vec<f32> = img.data().iter().copied().filter(|x| x.is_finite()).collect();
                if !v.is_empty() {
                    v.sort_by(|a, b| a.total_cmp(b));
                    let lo = v[v.len() / 100];
                    let hi = v[(v.len() * 99 / 100).min(v.len() - 1)];
                    let span = (hi - lo).max(1e-8);
                    img.map_inplace(|x| ((x - lo) / span).clamp(0.0, 1.0));
                }
            }
            Normalize::Sigmoid => img.map_inplace(|x| 1.0 / (1.0 + (-x).exp())),
            Normalize::Tanh => img.map_inplace(|x| (x * 0.5 + 0.5).clamp(0.0, 1.0)),
            Normalize::Clamp => img.map_inplace(|x| x.clamp(0.0, 1.0)),
        }
        if self.invert {
            img.map_inplace(|x| 1.0 - x);
        }
        img
    }

    fn run_tiled(&self, ctx: &RunContext, img: &Image, tile: &TileSpec) -> Result<Image> {
        let (w, h) = img.dims();
        let up = self.upscale.max(1);
        let step = tile.size.saturating_sub(tile.overlap * 2).max(16);
        let mut acc: Option<(Vec<f32>, Vec<f32>, u8)> = None;
        let tiles_x = w.div_ceil(step);
        let tiles_y = h.div_ceil(step);
        let total = (tiles_x * tiles_y) as f32;
        let mut done = 0.0;
        for ty in 0..tiles_y {
            for tx in 0..tiles_x {
                ctx.check_cancelled()?;
                let x0 = (tx * step) as i64 - tile.overlap as i64;
                let y0 = (ty * step) as i64 - tile.overlap as i64;
                let m = self.multiple_of.max(1);
                let tw = tile.size.div_ceil(m) * m;
                let th = tw;
                let chunk = Image::from_fn(tw, th, img.channels(), |x, y, px| {
                    for (c, v) in px.iter_mut().enumerate() {
                        *v = img.fetch(x as i64 + x0, y as i64 + y0, c, Wrap::Clamp);
                    }
                })
                .with_color_space(img.color_space);
                let out = self.infer(ctx, &chunk)?;
                let (ow, oh) = (tw * up, th * up);
                let out = if out.dims() != (ow, oh) { resize(&out, ow, oh, Filter::Auto, Wrap::Clamp) } else { out };
                let oc = out.channels();
                let (data, weights, _) = acc.get_or_insert_with(|| (vec![0.0; (w * up * h * up) as usize * oc as usize], vec![0.0; (w * up * h * up) as usize], oc));
                let feather = (tile.overlap * up).max(1) as f32;
                for oy in 0..oh {
                    for ox in 0..ow {
                        let gx = (x0 * up as i64) + ox as i64;
                        let gy = (y0 * up as i64) + oy as i64;
                        if gx < 0 || gy < 0 || gx >= (w * up) as i64 || gy >= (h * up) as i64 {
                            continue;
                        }
                        let edge = (ox.min(ow - 1 - ox).min(oy).min(oh - 1 - oy)) as f32;
                        let wgt = ((edge + 1.0) / feather).min(1.0);
                        let gi = (gy as u32 * w * up + gx as u32) as usize;
                        weights[gi] += wgt;
                        let px = out.pixel(ox, oy);
                        for c in 0..oc as usize {
                            data[gi * oc as usize + c] += px[c] * wgt;
                        }
                    }
                }
                done += 1.0;
                ctx.progress(done / total, "inference");
            }
        }
        let (mut data, weights, oc) = acc.ok_or_else(|| Error::input("empty image"))?;
        for (i, wgt) in weights.iter().enumerate() {
            for c in 0..oc as usize {
                data[i * oc as usize + c] /= wgt.max(1e-6);
            }
        }
        Image::from_vec(w * up, h * up, oc, data)
    }

    /// Run the full pipeline. The result has the input's resolution times `upscale`.
    pub fn run(&self, ctx: &RunContext, img: &Image) -> Result<Image> {
        let (w, h) = img.dims();
        let raw = match &self.tile {
            Some(t) => self.run_tiled(ctx, img, t)?,
            None => {
                let (mw, mh) = self.model_dims(w, h);
                let input = resize(img, mw, mh, Filter::Auto, Wrap::Clamp);
                ctx.progress(0.1, "inference");
                let out = self.infer(ctx, &input)?;
                let (ow, oh) = (w * self.upscale.max(1), h * self.upscale.max(1));
                if out.dims() != (ow, oh) { resize(&out, ow, oh, Filter::Auto, Wrap::Clamp) } else { out }
            }
        };
        let mut out = self.postprocess(raw);
        out.color_space = if out.channels() >= 3 && !self.linear { ColorSpace::Srgb } else { ColorSpace::NonColor };
        Ok(out)
    }
}
