//! Built-in BYOK providers. Costs are rough per-image estimates for the default model and are
//! shown to users before they opt in; the provider's own pricing is authoritative.

use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};
use sigmaray_core::{ColorSpace, Error, Image, Result};
use sigmaray_sdk::{ImageEditRequest, Provider, ProviderInfo};

use super::{KeyStore, Multipart, agent, base_url, data_uri, decode_image, image_from_bytes, mask_png, net_err, png, read_body, read_json};

fn info(id: &str, name: &str, model: &str, cost: f64, homepage: &str) -> ProviderInfo {
    ProviderInfo {
        id: id.into(),
        name: name.into(),
        default_model: model.into(),
        env_var: KeyStore::env_var(id),
        has_key: false,
        estimated_cost_usd: Some(cost),
        homepage: homepage.into(),
    }
}

fn first_image(provider: &str, j: &Json, pointers: &[&str]) -> Result<Image> {
    let v = pointers
        .iter()
        .find_map(|p| j.pointer(p).and_then(Json::as_str))
        .ok_or_else(|| Error::Provider(format!("{provider}: response contained no image: {}", j.to_string().chars().take(300).collect::<String>())))?;
    decode_image(provider, v)
}

/// OpenAI image edits (`gpt-image-1`). The mask is sent as a PNG whose transparent pixels are edited.
#[derive(Default)]
pub struct OpenAi;

impl Provider for OpenAi {
    fn info(&self) -> ProviderInfo {
        info("openai", "OpenAI Images", "gpt-image-1", 0.07, "https://platform.openai.com/docs/guides/image-generation")
    }

    fn edit_image(&self, req: &ImageEditRequest, api_key: &str) -> Result<Image> {
        let id = "openai";
        let model = req.model.clone().unwrap_or_else(|| self.info().default_model);
        let mut form = Multipart::new().text("model", &model).text("prompt", &req.prompt).text("n", "1").file("image", "image.png", "image/png", &png(&req.image)?);
        if let Some(mask) = &req.mask {
            let m = mask.to_channels(1);
            let (w, h) = req.image.dims();
            let m = if m.dims() != (w, h) { sigmaray_core::imgproc::resize(&m, w, h, sigmaray_core::imgproc::Filter::Auto, sigmaray_core::Wrap::Clamp) } else { m };
            let mut rgba = Image::from_fn(w, h, 4, |x, y, px| px[3] = if m.pixel(x, y)[0] > 0.5 { 0.0 } else { 1.0 });
            rgba.color_space = ColorSpace::NonColor;
            let bytes = sigmaray_io::encode(&rgba, sigmaray_io::ImageFormat::Png, sigmaray_core::BitDepth::U8, 100)?;
            form = form.file("mask", "mask.png", "image/png", &bytes);
        }
        let (ct, body) = form.finish();
        let url = format!("{}/images/edits", base_url(id, "https://api.openai.com/v1"));
        let resp = agent().post(&url).header("Authorization", format!("Bearer {api_key}")).content_type(ct).send(&body[..]).map_err(net_err(id))?;
        let j = read_json(id, resp)?;
        if let Some(b) = j.pointer("/data/0/b64_json").and_then(Json::as_str) {
            return decode_image(id, b);
        }
        first_image(id, &j, &["/data/0/url"])
    }
}

/// Stability AI inpainting (Stable Image Edit). The mask is white where the image is regenerated.
#[derive(Default)]
pub struct Stability;

impl Provider for Stability {
    fn info(&self) -> ProviderInfo {
        info("stability", "Stability AI", "stable-image-inpaint", 0.03, "https://platform.stability.ai/docs/api-reference")
    }

    fn edit_image(&self, req: &ImageEditRequest, api_key: &str) -> Result<Image> {
        let id = "stability";
        let mut form = Multipart::new().file("image", "image.png", "image/png", &png(&req.image)?).text("prompt", &req.prompt).text("output_format", "png");
        if let Some(mask) = &req.mask {
            form = form.file("mask", "mask.png", "image/png", &mask_png(mask)?);
        }
        let (ct, body) = form.finish();
        let url = format!("{}/v2beta/stable-image/edit/inpaint", base_url(id, "https://api.stability.ai"));
        let resp = agent().post(&url).header("Authorization", format!("Bearer {api_key}")).header("Accept", "image/*").content_type(ct).send(&body[..]).map_err(net_err(id))?;
        let bytes = read_body(id, resp)?;
        image_from_bytes(id, &bytes)
    }
}

/// fal.ai (default FLUX.1 Fill [pro]). Any fal image endpoint taking `image_url` and `mask_url` works as `model`.
#[derive(Default)]
pub struct Fal;

impl Provider for Fal {
    fn info(&self) -> ProviderInfo {
        info("fal", "fal.ai", "fal-ai/flux-pro/v1/fill", 0.05, "https://fal.ai/models/fal-ai/flux-pro/v1/fill")
    }

    fn edit_image(&self, req: &ImageEditRequest, api_key: &str) -> Result<Image> {
        let id = "fal";
        let model = req.model.clone().unwrap_or_else(|| self.info().default_model);
        let mut body = json!({ "prompt": req.prompt, "image_url": data_uri(&png(&req.image)?), "output_format": "png", "sync_mode": true });
        if let Some(mask) = &req.mask {
            body["mask_url"] = json!(data_uri(&mask_png(mask)?));
        }
        let url = format!("{}/{}", base_url(id, "https://fal.run"), model.trim_start_matches('/'));
        let resp = agent().post(&url).header("Authorization", format!("Key {api_key}")).send_json(&body).map_err(net_err(id))?;
        let j = read_json(id, resp)?;
        first_image(id, &j, &["/images/0/url", "/image/url"])
    }
}

/// Replicate (default FLUX.1 Fill [pro]); `model` is `owner/name` of any model with `image`, `mask` and `prompt` inputs.
#[derive(Default)]
pub struct Replicate;

impl Provider for Replicate {
    fn info(&self) -> ProviderInfo {
        info("replicate", "Replicate", "black-forest-labs/flux-fill-pro", 0.05, "https://replicate.com/black-forest-labs/flux-fill-pro")
    }

    fn edit_image(&self, req: &ImageEditRequest, api_key: &str) -> Result<Image> {
        let id = "replicate";
        let model = req.model.clone().unwrap_or_else(|| self.info().default_model);
        let mut input = json!({ "prompt": req.prompt, "image": data_uri(&png(&req.image)?), "output_format": "png" });
        if let Some(mask) = &req.mask {
            input["mask"] = json!(data_uri(&mask_png(mask)?));
        }
        let base = base_url(id, "https://api.replicate.com");
        let auth = format!("Bearer {api_key}");
        let resp = agent()
            .post(&format!("{base}/v1/models/{model}/predictions"))
            .header("Authorization", &auth)
            .header("Prefer", "wait=60")
            .send_json(json!({ "input": input }))
            .map_err(net_err(id))?;
        let mut j = read_json(id, resp)?;
        let start = Instant::now();
        loop {
            match j.get("status").and_then(Json::as_str).unwrap_or("") {
                "succeeded" => break,
                "failed" | "canceled" => {
                    let e = j.get("error").map(|e| e.to_string()).unwrap_or_default();
                    return Err(Error::Provider(format!("{id}: prediction {}: {e}", j["status"].as_str().unwrap_or(""))));
                }
                _ if start.elapsed() > Duration::from_secs(300) => return Err(Error::Provider(format!("{id}: prediction timed out"))),
                _ => {
                    let poll = j.pointer("/urls/get").and_then(Json::as_str).ok_or_else(|| Error::Provider(format!("{id}: no status URL in response")))?.to_string();
                    std::thread::sleep(Duration::from_secs(2));
                    j = read_json(id, agent().get(&poll).header("Authorization", &auth).call().map_err(net_err(id))?)?;
                }
            }
        }
        first_image(id, &j, &["/output", "/output/0"])
    }
}

/// Google Gemini image models. They take no mask, so the mask is sent as a second image and the
/// hub restores everything outside it afterwards.
#[derive(Default)]
pub struct Gemini;

impl Provider for Gemini {
    fn info(&self) -> ProviderInfo {
        info("gemini", "Google Gemini", "gemini-2.5-flash-image", 0.04, "https://ai.google.dev/gemini-api/docs/image-generation")
    }

    fn edit_image(&self, req: &ImageEditRequest, api_key: &str) -> Result<Image> {
        let id = "gemini";
        let model = req.model.clone().unwrap_or_else(|| self.info().default_model);
        let mut parts = vec![json!({ "inline_data": { "mime_type": "image/png", "data": super::b64(&png(&req.image)?) } })];
        let mut prompt = req.prompt.clone();
        if let Some(mask) = &req.mask {
            parts.push(json!({ "inline_data": { "mime_type": "image/png", "data": super::b64(&mask_png(mask)?) } }));
            prompt.push_str(" The second image is a mask: change only the white area of the first image, keep everything else identical, and return one image at the same size.");
        }
        parts.insert(0, json!({ "text": prompt }));
        let body = json!({ "contents": [{ "parts": parts }], "generationConfig": { "responseModalities": ["IMAGE"] } });
        let url = format!("{}/v1beta/models/{model}:generateContent", base_url(id, "https://generativelanguage.googleapis.com"));
        let resp = agent().post(&url).header("x-goog-api-key", api_key).send_json(&body).map_err(net_err(id))?;
        let j = read_json(id, resp)?;
        let parts = j.pointer("/candidates/0/content/parts").and_then(Json::as_array).cloned().unwrap_or_default();
        let data = parts.iter().find_map(|p| p.pointer("/inlineData/data").or_else(|| p.pointer("/inline_data/data")).and_then(Json::as_str));
        match data {
            Some(d) => decode_image(id, d),
            None => {
                let text = parts.iter().filter_map(|p| p.get("text").and_then(Json::as_str)).collect::<Vec<_>>().join(" ");
                Err(Error::Provider(format!("{id}: no image returned{}", if text.is_empty() { String::new() } else { format!(": {text}") })))
            }
        }
    }
}
