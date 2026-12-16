//! Bring-your-own-key cloud calls, shared by every generator that sends pixels to a provider.
//!
//! [`CloudCall`] is the one way generators talk to [`crate::ProviderHub`]: it refuses to run without
//! an explicitly chosen provider, keeps a call budget, reports progress, checks cancellation
//! before each call and builds the `usage` report users see before and after they pay. Seamless
//! textures, inpainting, delighting and sky outpainting all go through it, and plugins can too.

use serde_json::{Value as Json, json};
use sigmaray_core::imgproc::{self, Filter};
use sigmaray_core::{Error, Image, Result, Wrap};

use crate::{ImageEditRequest, ProviderInfo, RunContext};

/// Error for a missing `provider` param, listing what the host offers.
pub fn provider_param_error(ctx: &RunContext) -> Error {
    let list: Vec<String> = ctx.providers().list_providers().iter().map(|p| format!("{}{}", p.id, if p.has_key { " (key set)" } else { "" })).collect();
    if list.is_empty() {
        Error::params("set `provider`; no BYOK providers are available in this host")
    } else {
        Error::params(format!("set `provider` to one of: {} (cloud calls are never made implicitly)", list.join(", ")))
    }
}

/// A run's connection to one BYOK provider.
pub struct CloudCall<'a> {
    ctx: &'a RunContext,
    provider: String,
    model: String,
    max_calls: u32,
    calls: u32,
}

impl<'a> CloudCall<'a> {
    /// `model` may be empty for the provider's default. Fails when `provider` is empty.
    pub fn new(ctx: &'a RunContext, provider: &str, model: &str) -> Result<Self> {
        let provider = provider.trim();
        if provider.is_empty() {
            return Err(provider_param_error(ctx));
        }
        Ok(Self { ctx, provider: provider.to_string(), model: model.trim().to_string(), max_calls: 1, calls: 0 })
    }

    /// Allow up to `max_calls` provider calls in this run (default 1).
    pub fn with_budget(mut self, max_calls: u32) -> Self {
        self.max_calls = max_calls.max(1);
        self
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn calls(&self) -> u32 {
        self.calls
    }

    pub fn max_calls(&self) -> u32 {
        self.max_calls
    }

    /// Fail before spending anything when a run plans more calls than its budget allows.
    pub fn reserve(&self, planned: u32) -> Result<()> {
        if self.calls + planned > self.max_calls {
            return Err(Error::params(format!(
                "this run needs {} provider calls but max_calls is {}; raise max_calls or reduce the work (each call is billed by {})",
                self.calls + planned,
                self.max_calls,
                self.provider
            )));
        }
        Ok(())
    }

    /// One image edit. White in `mask` is repainted; everything outside it comes back unchanged.
    pub fn edit(&mut self, image: &Image, mask: Option<&Image>, prompt: &str) -> Result<Image> {
        self.ctx.check_cancelled()?;
        self.reserve(1)?;
        let label = if self.max_calls > 1 { format!("calling {} ({} of up to {})", self.provider, self.calls + 1, self.max_calls) } else { format!("calling {}", self.provider) };
        self.ctx.progress(self.calls as f32 / self.max_calls as f32, &label);
        let req = ImageEditRequest {
            image: image.clone(),
            mask: mask.cloned(),
            prompt: prompt.to_string(),
            model: (!self.model.is_empty()).then(|| self.model.clone()),
        };
        self.calls += 1;
        let mut out = self.ctx.providers().edit_image(&self.provider, &req)?;
        out.kind = image.kind;
        Ok(out)
    }

    /// [`CloudCall::edit`] with the request scaled to at most `max_side` pixels. The answer is
    /// scaled back and only the masked area (softened by `feather` pixels) replaces `image`, so
    /// the rest keeps its full resolution.
    pub fn edit_bounded(&mut self, image: &Image, mask: &Image, prompt: &str, max_side: u32, feather: f32) -> Result<Image> {
        let (w, h) = image.dims();
        let scale = (max_side.max(64) as f32 / w.max(h) as f32).min(1.0);
        if scale >= 1.0 {
            return self.edit(image, Some(mask), prompt);
        }
        let (sw, sh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
        let small = imgproc::resize(image, sw, sh, Filter::Auto, Wrap::Clamp);
        let small_mask = imgproc::resize(&mask.to_channels(1), sw, sh, Filter::Auto, Wrap::Clamp).map(|v| if v > 0.5 { 1.0 } else { 0.0 });
        let edited = self.edit(&small, Some(&small_mask), prompt)?;
        let up = imgproc::resize(&edited, w, h, Filter::Auto, Wrap::Clamp);
        let mut out = image.clone();
        blend_masked(&mut out, &up, mask, feather);
        Ok(out)
    }

    /// Provider, resolved model, number of calls and the estimated cost in USD.
    pub fn usage(&self) -> Json {
        let info: Option<ProviderInfo> = self.ctx.providers().list_providers().into_iter().find(|p| p.id == self.provider);
        let model = if self.model.is_empty() { info.as_ref().map(|i| i.default_model.clone()).unwrap_or_default() } else { self.model.clone() };
        let cost = info.and_then(|i| i.estimated_cost_usd).map(|c| c * self.calls as f64);
        json!({ "provider": self.provider, "model": model, "calls": self.calls, "estimated_cost_usd": cost })
    }
}

/// Replace `dst` with `src` where `mask` is white, with a soft edge of `feather` pixels that
/// stays inside the mask.
pub fn blend_masked(dst: &mut Image, src: &Image, mask: &Image, feather: f32) {
    let (w, h) = dst.dims();
    let mask = mask.to_channels(1);
    let mask = if mask.dims() != (w, h) { imgproc::resize(&mask, w, h, Filter::Auto, Wrap::Clamp) } else { mask };
    let soft = if feather > 0.0 { imgproc::gaussian_blur(&mask, feather * 0.5, Wrap::Clamp) } else { mask.clone() };
    let src = src.to_channels(dst.channels().max(3)).to_channels(dst.channels());
    let ch = dst.channels() as usize;
    let color = if ch == 2 || ch == 4 { ch - 1 } else { ch };
    for y in 0..h {
        for x in 0..w {
            let a = (soft.pixel(x, y)[0] * mask.pixel(x, y)[0]).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let s = src.pixel(x, y);
            let o = dst.pixel_mut(x, y);
            for c in 0..color {
                o[c] += (s[c] - o[c]) * a;
            }
        }
    }
}
