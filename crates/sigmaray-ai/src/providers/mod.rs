//! Bring-your-own-key cloud image providers.
//!
//! Keys live in the OS keychain (Windows Credential Manager, macOS Keychain, Secret Service) and
//! `SIGMARAY_<PROVIDER>_API_KEY` overrides them for CLI and agent use. Generators only see the
//! [`ProviderHub`]; keys never reach them.

mod builtin;
mod http;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use parking_lot::RwLock;
use serde::Serialize;
use sigmaray_core::imgproc::{self, Filter};
use sigmaray_core::{ColorSpace, Error, Image, Result, Wrap};
use sigmaray_sdk::{ImageEditRequest, Provider, ProviderHub, ProviderInfo};

pub use builtin::{Fal, Gemini, OpenAi, Replicate, Stability};
pub use http::{HttpManifest, HttpProvider};

const KEYCHAIN_SERVICE: &str = "dev.sigmaray";

/// Where a provider's key comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    Env,
    Keychain,
}

enum Backend {
    Keychain,
    Memory(RwLock<HashMap<String, String>>),
}

/// API keys: environment variables first, then the OS keychain.
pub struct KeyStore {
    backend: Backend,
}

impl KeyStore {
    pub fn keychain() -> Self {
        Self { backend: Backend::Keychain }
    }

    /// Process-local store (tests, or machines without a keychain).
    pub fn memory() -> Self {
        Self { backend: Backend::Memory(RwLock::new(HashMap::new())) }
    }

    pub fn env_var(provider: &str) -> String {
        let id: String = provider.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
        format!("SIGMARAY_{id}_API_KEY")
    }

    pub fn get(&self, provider: &str) -> Option<(String, KeySource)> {
        if let Ok(k) = std::env::var(Self::env_var(provider))
            && !k.trim().is_empty()
        {
            return Some((k.trim().to_string(), KeySource::Env));
        }
        match &self.backend {
            Backend::Memory(m) => m.read().get(provider).cloned().map(|k| (k, KeySource::Keychain)),
            Backend::Keychain => keychain::get(provider).map(|k| (k, KeySource::Keychain)),
        }
    }

    pub fn source(&self, provider: &str) -> Option<KeySource> {
        self.get(provider).map(|(_, s)| s)
    }

    pub fn set(&self, provider: &str, key: &str) -> Result<()> {
        let key = key.trim();
        if key.is_empty() {
            return Err(Error::params("API key is empty"));
        }
        match &self.backend {
            Backend::Memory(m) => {
                m.write().insert(provider.to_string(), key.to_string());
                Ok(())
            }
            Backend::Keychain => keychain::set(provider, key),
        }
    }

    /// Returns whether a stored key was removed (environment variables are left alone).
    pub fn remove(&self, provider: &str) -> Result<bool> {
        match &self.backend {
            Backend::Memory(m) => Ok(m.write().remove(provider).is_some()),
            Backend::Keychain => keychain::remove(provider),
        }
    }
}

#[cfg(feature = "keychain")]
mod keychain {
    use super::*;

    fn entry(provider: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(KEYCHAIN_SERVICE, provider).map_err(|e| Error::Unavailable(format!("OS keychain unavailable: {e}")))
    }

    pub fn get(provider: &str) -> Option<String> {
        entry(provider).ok()?.get_password().ok()
    }

    pub fn set(provider: &str, key: &str) -> Result<()> {
        entry(provider)?.set_password(key).map_err(|e| Error::Unavailable(format!("could not store the key in the OS keychain: {e}")))
    }

    pub fn remove(provider: &str) -> Result<bool> {
        match entry(provider)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(e) => Err(Error::Unavailable(format!("could not remove the key from the OS keychain: {e}"))),
        }
    }
}

#[cfg(not(feature = "keychain"))]
mod keychain {
    use super::*;

    pub fn get(_: &str) -> Option<String> {
        None
    }
    pub fn set(provider: &str, _: &str) -> Result<()> {
        Err(Error::Unavailable(format!("built without OS keychain support; set {} instead", KeyStore::env_var(provider))))
    }
    pub fn remove(_: &str) -> Result<bool> {
        Ok(false)
    }
}

/// The provider registry handed to generators. It looks up keys, calls the provider and makes
/// sure only the masked area changes.
pub struct CloudProviders {
    providers: Vec<Arc<dyn Provider>>,
    keys: KeyStore,
    /// Manifests that failed to load, reported by `sigmaray keys list`.
    pub errors: Vec<String>,
}

impl CloudProviders {
    pub fn new(keys: KeyStore) -> Self {
        Self { providers: vec![], keys, errors: vec![] }
    }

    /// Built-in providers plus declarative manifests from `<config>/providers/*.toml`.
    pub fn builtin(keys: KeyStore) -> Self {
        let mut hub = Self::new(keys).with(Arc::new(OpenAi)).with(Arc::new(Stability)).with(Arc::new(Fal)).with(Arc::new(Replicate)).with(Arc::new(Gemini));
        hub.load_manifests(&config_dir().join("providers"));
        hub
    }

    pub fn from_env() -> Self {
        Self::builtin(KeyStore::keychain())
    }

    pub fn with(mut self, p: Arc<dyn Provider>) -> Self {
        let id = p.info().id;
        self.providers.retain(|q| q.info().id != id);
        self.providers.push(p);
        self
    }

    pub fn load_manifests(&mut self, dir: &Path) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "toml")).collect();
        files.sort();
        for f in files {
            match HttpManifest::load(&f) {
                Ok(m) => self.providers.push(Arc::new(HttpProvider::new(m))),
                Err(e) => self.errors.push(format!("{}: {e}", f.display())),
            }
        }
    }

    pub fn keys(&self) -> &KeyStore {
        &self.keys
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn Provider>> {
        self.providers.iter().find(|p| p.info().id == id)
    }

    fn info(&self, p: &dyn Provider) -> ProviderInfo {
        let mut i = p.info();
        i.has_key = self.keys.get(&i.id).is_some();
        i
    }
}

impl ProviderHub for CloudProviders {
    fn list_providers(&self) -> Vec<ProviderInfo> {
        self.providers.iter().map(|p| self.info(p.as_ref())).collect()
    }

    fn edit_image(&self, provider_id: &str, req: &ImageEditRequest) -> Result<Image> {
        let p = self.get(provider_id).ok_or_else(|| {
            let known: Vec<String> = self.providers.iter().map(|p| p.info().id).collect();
            Error::NotFound(format!("unknown provider '{provider_id}' (known: {})", known.join(", ")))
        })?;
        let Some((key, _)) = self.keys.get(provider_id) else {
            return Err(Error::Unavailable(format!("no API key for '{provider_id}': run `sigmaray keys set {provider_id}` or set {}", KeyStore::env_var(provider_id))));
        };
        let out = p.edit_image(req, &key).map_err(|e| redact(e, &key))?;
        Ok(fit_result(req, out))
    }
}

/// Never let a key end up in an error message.
fn redact(e: Error, key: &str) -> Error {
    let msg = e.to_string();
    if key.len() >= 8 && msg.contains(key) { Error::Provider(msg.replace(key, "[redacted]")) } else { e }
}

/// Bring a provider result back to the request's size and colour space and keep every pixel
/// outside the mask untouched (the soft edge lies inside the mask).
fn fit_result(req: &ImageEditRequest, out: Image) -> Image {
    let src = &req.image;
    let (w, h) = src.dims();
    let mut out = out.to_channels(3);
    out.color_space = ColorSpace::Srgb;
    if out.dims() != (w, h) {
        out = imgproc::resize(&out, w, h, Filter::Auto, Wrap::Clamp);
        out.color_space = ColorSpace::Srgb;
    }
    let out = if src.color_space == ColorSpace::Linear { out.to_linear() } else { out };
    let Some(mask) = &req.mask else {
        let mut o = out.to_channels(src.channels());
        if src.channels() == 4 || src.channels() == 2 {
            o = o.with_alpha(&src.channel(src.channels() as usize - 1)).unwrap_or(o);
        }
        o.kind = src.kind;
        return o;
    };
    let mask = mask.to_channels(1);
    let mask = if mask.dims() != (w, h) { imgproc::resize(&mask, w, h, Filter::Auto, Wrap::Clamp) } else { mask };
    let soft = imgproc::gaussian_blur(&mask, 1.5, Wrap::Clamp);
    let ch = src.channels() as usize;
    let mut res = src.clone();
    for y in 0..h {
        for x in 0..w {
            let a = (soft.pixel(x, y)[0] * mask.pixel(x, y)[0]).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let f = out.pixel(x, y);
            let o = res.pixel_mut(x, y);
            for c in 0..ch.min(3) {
                o[c] = o[c] * (1.0 - a) + f[c] * a;
            }
            if ch < 3 {
                o[0] = o[0] * (1.0 - a) + (f[0] + f[1] + f[2]) / 3.0 * a;
            }
        }
    }
    res
}

pub fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("SIGMARAY_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    directories::ProjectDirs::from("dev", "sigmaray", "sigmaray").map(|d| d.config_dir().to_path_buf()).unwrap_or_else(|| PathBuf::from(".sigmaray"))
}

// ---------------------------------------------------------------------------------------------
// HTTP helpers shared by the providers.
// ---------------------------------------------------------------------------------------------

const MAX_RESPONSE: u64 = 64 << 20;

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(concat!("sigmaray/", env!("CARGO_PKG_VERSION")))
        .timeout_global(Some(Duration::from_secs(300)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Turn a provider response into bytes, mapping HTTP errors to actionable messages.
pub(crate) fn read_body(provider: &str, mut resp: ureq::http::Response<ureq::Body>) -> Result<Vec<u8>> {
    let status = resp.status().as_u16();
    let body = resp.body_mut().with_config().limit(MAX_RESPONSE).read_to_vec().map_err(|e| Error::Provider(format!("{provider}: {e}")))?;
    if (200..300).contains(&status) {
        return Ok(body);
    }
    let text = String::from_utf8_lossy(&body);
    let detail = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|j| {
            ["/error/message", "/error", "/message", "/detail", "/errors/0", "/name"]
                .iter()
                .find_map(|p| j.pointer(p).map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())))
        })
        .unwrap_or_else(|| text.chars().take(300).collect());
    Err(match status {
        401 | 403 => Error::Provider(format!("{provider}: the API key was rejected ({status}): {detail}")),
        402 | 429 => Error::Provider(format!("{provider}: quota or rate limit ({status}): {detail}")),
        400 | 404 | 413 | 415 | 422 => Error::input(format!("{provider}: request rejected ({status}): {detail}")),
        _ => Error::Provider(format!("{provider}: HTTP {status}: {detail}")),
    })
}

pub(crate) fn net_err(provider: &str) -> impl Fn(ureq::Error) -> Error + '_ {
    move |e| Error::Provider(format!("{provider}: {e}"))
}

pub(crate) fn read_json(provider: &str, resp: ureq::http::Response<ureq::Body>) -> Result<serde_json::Value> {
    let body = read_body(provider, resp)?;
    serde_json::from_slice(&body).map_err(|e| Error::Provider(format!("{provider}: invalid JSON response: {e}")))
}

/// 8-bit sRGB PNG of an image.
pub(crate) fn png(img: &Image) -> Result<Vec<u8>> {
    let mut srgb = img.to_srgb();
    srgb.clamp01();
    sigmaray_io::encode(&srgb, sigmaray_io::ImageFormat::Png, sigmaray_core::BitDepth::U8, 100)
}

/// Mask PNG: white = edit.
pub(crate) fn mask_png(mask: &Image) -> Result<Vec<u8>> {
    let mut m = mask.to_channels(1);
    m.color_space = ColorSpace::NonColor;
    m.clamp01();
    sigmaray_io::encode(&m, sigmaray_io::ImageFormat::Png, sigmaray_core::BitDepth::U8, 100)
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub(crate) fn data_uri(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", b64(png))
}

/// Decode an image returned as raw bytes, base64, a data URI or an `https://` URL.
pub(crate) fn decode_image(provider: &str, v: &str) -> Result<Image> {
    let bytes = if let Some(rest) = v.strip_prefix("data:") {
        let (_, data) = rest.split_once(',').ok_or_else(|| Error::Provider(format!("{provider}: malformed data URI")))?;
        base64::engine::general_purpose::STANDARD.decode(data.trim()).map_err(|e| Error::Provider(format!("{provider}: {e}")))?
    } else if v.starts_with("https://") || v.starts_with("http://") {
        let resp = agent().get(v).call().map_err(net_err(provider))?;
        read_body(provider, resp)?
    } else {
        base64::engine::general_purpose::STANDARD.decode(v.trim()).map_err(|e| Error::Provider(format!("{provider}: {e}")))?
    };
    image_from_bytes(provider, &bytes)
}

pub(crate) fn image_from_bytes(provider: &str, bytes: &[u8]) -> Result<Image> {
    let mut img = sigmaray_io::load_image_bytes(bytes, None).map_err(|e| Error::Provider(format!("{provider}: could not decode the returned image: {e}")))?;
    img.color_space = ColorSpace::Srgb;
    Ok(img)
}

/// `multipart/form-data` body builder.
pub(crate) struct Multipart {
    boundary: String,
    body: Vec<u8>,
}

impl Multipart {
    pub fn new() -> Self {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        Self { boundary: format!("sigmaray-{n:x}"), body: Vec::new() }
    }

    pub fn text(mut self, name: &str, value: &str) -> Self {
        self.body.extend_from_slice(format!("--{}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n", self.boundary).as_bytes());
        self
    }

    pub fn file(mut self, name: &str, filename: &str, mime: &str, data: &[u8]) -> Self {
        self.body.extend_from_slice(
            format!("--{}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n", self.boundary).as_bytes(),
        );
        self.body.extend_from_slice(data);
        self.body.extend_from_slice(b"\r\n");
        self
    }

    pub fn finish(mut self) -> (String, Vec<u8>) {
        self.body.extend_from_slice(format!("--{}--\r\n", self.boundary).as_bytes());
        (format!("multipart/form-data; boundary={}", self.boundary), self.body)
    }
}

/// Base URL for a provider, overridable with `SIGMARAY_<PROVIDER>_BASE_URL` (proxies, tests).
pub(crate) fn base_url(provider: &str, default: &str) -> String {
    let id: String = provider.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
    std::env::var(format!("SIGMARAY_{id}_BASE_URL")).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| default.to_string()).trim_end_matches('/').to_string()
}
