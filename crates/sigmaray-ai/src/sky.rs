//! Generative sky completion with a bring-your-own-key image model (`sky.cloud`).
//!
//! The photo (or the known part of a panorama) is placed on the sphere and the rest is painted
//! one overlapping perspective view at a time, see [`sigmaray_ops::sky::views`]. Every view is
//! one [`CloudCall`], so the run has a hard call budget and reports its cost like every other
//! cloud op.

use sigmaray_core::{ColorSpace, Image, MapKind};
use sigmaray_ops::sky::projection::{View, bilinear};
use sigmaray_ops::sky::{auto_width, env, views};
use sigmaray_sdk::CloudCall;
use sigmaray_sdk::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum CloudSkySource {
    /// 2:1 images are panoramas, anything else is a photo.
    #[default]
    Auto,
    /// A normal photo: placed with `fov`, `pitch` and `yaw`, everything around it is painted.
    Photo,
    /// An equirect panorama: the white area of `mask` is painted, or without a mask the 360 degree seam and the poles.
    Panorama,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CloudSkyParams {
    /// BYOK provider id (see `sigmaray keys list`). Required: cloud calls are never made implicitly.
    #[schemars(extend("x-ui" = {"widget": "provider"}))]
    pub provider: String,
    /// Instruction for every view. Describing the scene helps.
    #[schemars(extend("x-ui" = {"widget": "textarea"}))]
    pub prompt: String,
    /// Provider model. Empty = the provider's default.
    pub model: String,
    /// What `image` is.
    pub source: CloudSkySource,
    /// Photo: horizontal field of view in degrees.
    #[schemars(range(min = 10.0, max = 170.0), extend("x-ui" = {"group": "Photo"}))]
    pub fov: f32,
    /// Photo: camera tilt in degrees, positive when looking up.
    #[schemars(range(min = -60.0, max = 60.0), extend("x-ui" = {"group": "Photo"}))]
    pub pitch: f32,
    /// Photo: where the photo lands, in degrees around from the panorama centre.
    #[schemars(range(min = -180.0, max = 180.0), extend("x-ui" = {"group": "Photo"}))]
    pub yaw: f32,
    /// Panorama without a mask: half-width of the repainted seam band and radius of the pole caps, in degrees.
    #[schemars(range(min = 1.0, max = 45.0), extend("x-ui" = {"group": "Panorama"}))]
    pub repair: f32,
    /// Output width in pixels (the height is half). 0 = automatic.
    #[schemars(range(min = 0, max = 16384))]
    pub width: u32,
    /// Size of each request in pixels.
    #[schemars(range(min = 256, max = 2048), extend("x-ui" = {"group": "Cloud"}))]
    pub view_size: u32,
    /// Field of view of each request in degrees.
    #[schemars(range(min = 60.0, max = 120.0), extend("x-ui" = {"group": "Cloud"}))]
    pub view_fov: f32,
    /// Most provider calls this run may make; it fails before the first call if it would need more.
    #[schemars(range(min = 1, max = 32), extend("x-ui" = {"group": "Cloud"}))]
    pub max_calls: u32,
}

impl Default for CloudSkyParams {
    fn default() -> Self {
        Self {
            provider: String::new(),
            prompt: "Fill the masked area so it continues the picture seamlessly: same place, sky, lighting, weather and camera style, with a consistent horizon and perspective. No text, borders or people.".into(),
            model: String::new(),
            source: CloudSkySource::Auto,
            fov: 70.0,
            pitch: 0.0,
            yaw: 0.0,
            repair: 6.0,
            width: 0,
            view_size: 1024,
            view_fov: 90.0,
            max_calls: 12,
        }
    }
}

/// Equirect with the photo placed as a pinhole view, and its coverage.
fn place_photo(photo: &Image, fov: f32, pitch: f32, yaw: f32, width: u32) -> (Image, Vec<f32>) {
    let (pw, ph) = photo.dims();
    let view = View::new(yaw, pitch, fov, pw as f32 / ph as f32);
    let h = width / 2;
    let uvs: Vec<Option<(f32, f32)>> = views::pixel_dirs(width, h).into_iter().map(|d| view.uv(d).filter(|(u, v)| (0.0..=1.0).contains(u) && (0.0..=1.0).contains(v))).collect();
    let mut pano = Image::from_fn(width, h, photo.channels(), |x, y, px| {
        if let Some((u, v)) = uvs[(y * width + x) as usize] {
            bilinear(photo, u * pw as f32, v * ph as f32, false, px);
        }
    });
    pano.color_space = photo.color_space;
    (pano, uvs.iter().map(|uv| if uv.is_some() { 1.0 } else { 0.0 }).collect())
}

/// Known area of a panorama repaired without a mask: everything but the seam band and pole caps.
fn repair_known(w: u32, h: u32, degrees: f32) -> Vec<f32> {
    let lon = 180.0 - degrees;
    let lat = 90.0 - degrees;
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let lo = ((x as f32 + 0.5) / w as f32 - 0.5).abs() * 360.0;
            let la = (0.5 - (y as f32 + 0.5) / h as f32).abs() * 180.0;
            if lo > lon || la > lat { 0.0 } else { 1.0 }
        })
        .collect()
}

/// Exposure that brings an HDR panorama into the 0..1 range image models expect.
fn exposure(pano: &Image, known: &[f32]) -> f32 {
    if pano.color_space != ColorSpace::Linear {
        return 1.0;
    }
    let ch = pano.channels().min(3) as usize;
    let mut lum: Vec<f32> = pano.data().chunks(pano.channels() as usize).zip(known).filter(|(_, k)| **k >= 0.5).map(|(px, _)| px[..ch].iter().cloned().fold(0.0, f32::max)).collect();
    if lum.is_empty() {
        return 1.0;
    }
    let i = ((lum.len() - 1) as f32 * 0.99) as usize;
    lum.select_nth_unstable_by(i, |a, b| a.total_cmp(b));
    lum[i].max(1.0)
}

#[generator]
#[derive(Default)]
pub struct CloudSky;

impl TypedGenerator for CloudSky {
    type Params = CloudSkyParams;

    fn describe() -> GeneratorDescriptor {
        GeneratorDescriptor::new("sky.cloud", 1, "Sky: cloud AI (BYOK)", Category::Sky)
            .description(
                "Paints a full 360 degree sky around a photo, or repairs a panorama, with a cloud image model using your own API key. The sphere is completed one overlapping perspective view at a time (a horizon ring, then zenith and nadir), each view one provider call within `max_calls`. Known pixels are kept exactly; see `usage` for the cost estimate.",
            )
            .input(PortSpec::image("image").kind(MapKind::Environment).required().doc("Photo or equirect panorama"))
            .input(PortSpec::image("mask").kind(MapKind::Mask).doc("Panorama: white = paint (same size as image)"))
            .output(PortSpec::image("image").kind(MapKind::Environment).required().doc("Equirect panorama (2:1)"))
            .output(PortSpec::image("mask").kind(MapKind::Mask).required().doc("Painted area"))
            .output(PortSpec::json("usage").required().doc("Provider, model, number of calls and estimated cost in USD"))
            .capability(Capability::Network)
            .nondeterministic()
            .example("Paint a sky panorama around a photo", "sigmaray sky.cloud beach.jpg --provider openai --fov 75 -o out/")
            .example("Repair the seam and poles of a panorama", "sigmaray sky.cloud pano.jpg --provider stability --source panorama -o out/")
    }

    fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: Self::Params) -> Result<Ports> {
        let mut call = CloudCall::new(ctx, &p.provider, &p.model)?.with_budget(p.max_calls);
        let img = inputs.image("image")?;
        let (iw, ih) = img.dims();
        let panorama = match p.source {
            CloudSkySource::Auto => iw == 2 * ih,
            CloudSkySource::Photo => false,
            CloudSkySource::Panorama => true,
        };
        let view_size = p.view_size.clamp(256, 2048);
        let view_fov = p.view_fov.clamp(60.0, 120.0);
        let detail_width = ((view_size as f32 * 360.0 / view_fov / 8.0).round() as u32 * 8).max(512);

        let (original, known) = if panorama {
            let width = if p.width > 0 { (p.width / 2) * 2 } else { iw };
            let pano = if width == iw { img.as_ref().clone() } else { sigmaray_core::imgproc::resize(img, width, width / 2, sigmaray_core::imgproc::Filter::Auto, sigmaray_core::Wrap::Repeat) };
            let (w, h) = pano.dims();
            let known = match inputs.opt_image("mask") {
                Some(m) => {
                    if m.dims() != (iw, ih) {
                        return Err(Error::input(format!("mask is {}x{}, but image is {iw}x{ih}", m.width(), m.height())));
                    }
                    let m = sigmaray_core::imgproc::resize(&m.to_channels(1), w, h, sigmaray_core::imgproc::Filter::Bilinear, sigmaray_core::Wrap::Repeat);
                    m.data().iter().map(|v| if *v > 0.5 { 0.0 } else { 1.0 }).collect()
                }
                None => repair_known(w, h, p.repair),
            };
            (pano, known)
        } else {
            let width = if p.width > 0 { (p.width / 2) * 2 } else { auto_width(iw, p.fov).min(detail_width) };
            place_photo(img, p.fov.clamp(10.0, 170.0), p.pitch, p.yaw, width.max(16))
        };
        let (w, h) = original.dims();

        let start = if panorama && inputs.opt_image("mask").is_none() { 180.0 } else { p.yaw };
        let candidates = views::sphere_views(start, view_fov);
        let dirs = views::pixel_dirs(w, h);
        let planned = views::plan(&dirs, &known, &candidates, ((w * h) as usize / 20000).max(16));
        if planned.is_empty() {
            ctx.progress(1.0, "nothing to paint");
            return Ok(Ports::single("image", env(original)).with("mask", Image::new(w, h, 1).with_kind(MapKind::Mask)).with("usage", call.usage()));
        }
        call.reserve(planned.len() as u32)?;

        let scale = exposure(&original, &known);
        let mut work = if scale > 1.0 { original.map(|v| v / scale) } else { original.clone() };
        let mut done = known.clone();
        views::complete(&mut work, &mut done, &planned, view_size, ctx, |_, shot, mask| call.edit(shot, Some(mask), &p.prompt))?;

        let ch = original.channels() as usize;
        let mut out = original.clone();
        for (i, k) in known.iter().enumerate() {
            if *k < 1.0 {
                for c in 0..ch {
                    out.data_mut()[i * ch + c] = work.data()[i * ch + c] * scale;
                }
            }
        }
        let mask = Image::from_vec(w, h, 1, known.iter().map(|k| 1.0 - k).collect())?.with_kind(MapKind::Mask);
        ctx.progress(1.0, "done");
        Ok(Ports::single("image", env(out)).with("mask", mask).with("usage", call.usage()))
    }
}
