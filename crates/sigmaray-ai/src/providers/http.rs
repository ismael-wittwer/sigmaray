//! Declarative HTTP providers: any image-edit endpoint described by a TOML manifest in
//! `<config>/providers/<id>.toml`, without writing code.
//!
//! ```toml
//! id = "my-inpaint"
//! name = "My inpaint proxy"
//! url = "https://example.com/v1/{model}/inpaint"
//! default_model = "fill-v2"
//! estimated_cost_usd = 0.02
//!
//! [auth]                 # the key is sent as `<header>: <prefix><key>`
//! header = "Authorization"
//! prefix = "Bearer "
//!
//! [request]
//! format = "multipart"   # or "json"
//! [request.fields]       # dotted names nest in JSON bodies
//! image = "{image}"
//! mask = "{mask}"
//! prompt = "{prompt}"
//! "options.steps" = 30
//!
//! [response]
//! kind = "json"          # or "image" for raw image bytes
//! pointer = "/images/0/url"
//! ```
//!
//! Placeholders: `{image}` and `{mask}` (file parts in multipart, data URIs in JSON),
//! `{image_base64}`, `{mask_base64}`, `{image_data_uri}`, `{mask_data_uri}`, `{prompt}`, `{model}`.
//! Fields that reference the mask are dropped when no mask is given. White mask pixels are edited.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sigmaray_core::{Error, Image, Result};
use sigmaray_sdk::{ImageEditRequest, Provider, ProviderInfo};

use super::{KeyStore, Multipart, agent, b64, data_uri, decode_image, image_from_bytes, mask_png, net_err, png, read_body, read_json};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpManifest {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub url: String,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub estimated_cost_usd: Option<f64>,
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub auth: Auth,
    pub request: RequestSpec,
    pub response: ResponseSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Auth {
    #[serde(default = "default_auth_header")]
    pub header: String,
    #[serde(default = "default_auth_prefix")]
    pub prefix: String,
}

fn default_auth_header() -> String {
    "Authorization".into()
}
fn default_auth_prefix() -> String {
    "Bearer ".into()
}

impl Default for Auth {
    fn default() -> Self {
        Self { header: default_auth_header(), prefix: default_auth_prefix() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyFormat {
    #[default]
    Multipart,
    Json,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestSpec {
    #[serde(default)]
    pub format: BodyFormat,
    pub fields: BTreeMap<String, toml::Value>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseKind {
    Image,
    Json,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponseSpec {
    pub kind: ResponseKind,
    /// JSON pointer to a URL, data URI or base64 string (`kind = "json"`).
    #[serde(default)]
    pub pointer: Option<String>,
}

impl HttpManifest {
    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&std::fs::read_to_string(path)?)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let m: Self = toml::from_str(text).map_err(|e| Error::params(format!("invalid provider manifest: {e}")))?;
        m.validate()?;
        Ok(m)
    }

    fn validate(&self) -> Result<()> {
        if self.id.is_empty() || !self.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
            return Err(Error::params(format!("provider id '{}' must be lowercase letters, digits, '-' or '_'", self.id)));
        }
        let local = ["http://localhost", "http://127.0.0.1", "http://[::1]"].iter().any(|p| self.url.starts_with(p));
        if !self.url.starts_with("https://") && !local {
            return Err(Error::params(format!("provider '{}': url must use https:// (plain http only for localhost)", self.id)));
        }
        if self.response.kind == ResponseKind::Json && self.response.pointer.is_none() {
            return Err(Error::params(format!("provider '{}': response.pointer is required for json responses", self.id)));
        }
        if !self.request.fields.values().any(|v| v.as_str().is_some_and(|s| s.contains("{image"))) {
            return Err(Error::params(format!("provider '{}': no request field sends the image", self.id)));
        }
        Ok(())
    }
}

pub struct HttpProvider {
    m: HttpManifest,
}

impl HttpProvider {
    pub fn new(m: HttpManifest) -> Self {
        Self { m }
    }
}

struct Vars {
    image: Vec<u8>,
    mask: Option<Vec<u8>>,
    prompt: String,
    model: String,
}

impl Vars {
    fn uses_mask(s: &str) -> bool {
        s.contains("{mask")
    }

    fn text(&self, s: &str) -> String {
        let mut out = s.replace("{prompt}", &self.prompt).replace("{model}", &self.model);
        if out.contains("{image") {
            out = out.replace("{image_base64}", &b64(&self.image)).replace("{image_data_uri}", &data_uri(&self.image)).replace("{image}", &data_uri(&self.image));
        }
        if let Some(m) = &self.mask
            && out.contains("{mask")
        {
            out = out.replace("{mask_base64}", &b64(m)).replace("{mask_data_uri}", &data_uri(m)).replace("{mask}", &data_uri(m));
        }
        out
    }

    fn json(&self, v: &toml::Value) -> Json {
        match v {
            toml::Value::String(s) => Json::String(self.text(s)),
            toml::Value::Array(a) => Json::Array(a.iter().filter(|v| !self.drops(v)).map(|v| self.json(v)).collect()),
            toml::Value::Table(t) => Json::Object(t.iter().filter(|(_, v)| !self.drops(v)).map(|(k, v)| (k.clone(), self.json(v))).collect()),
            other => serde_json::to_value(other).unwrap_or(Json::Null),
        }
    }

    fn drops(&self, v: &toml::Value) -> bool {
        self.mask.is_none() && v.as_str().is_some_and(Self::uses_mask)
    }
}

fn insert_dotted(obj: &mut serde_json::Map<String, Json>, key: &str, v: Json) {
    match key.split_once('.') {
        None => {
            obj.insert(key.to_string(), v);
        }
        Some((head, rest)) => {
            let child = obj.entry(head.to_string()).or_insert_with(|| Json::Object(Default::default()));
            if !child.is_object() {
                *child = Json::Object(Default::default());
            }
            if let Json::Object(c) = child {
                insert_dotted(c, rest, v);
            }
        }
    }
}

impl Provider for HttpProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: self.m.id.clone(),
            name: self.m.name.clone().unwrap_or_else(|| self.m.id.clone()),
            default_model: self.m.default_model.clone(),
            env_var: KeyStore::env_var(&self.m.id),
            has_key: false,
            estimated_cost_usd: self.m.estimated_cost_usd,
            homepage: self.m.homepage.clone(),
        }
    }

    fn edit_image(&self, req: &ImageEditRequest, api_key: &str) -> Result<Image> {
        let id = self.m.id.as_str();
        let vars = Vars {
            image: png(&req.image)?,
            mask: req.mask.as_ref().map(mask_png).transpose()?,
            prompt: req.prompt.clone(),
            model: req.model.clone().unwrap_or_else(|| self.m.default_model.clone()),
        };
        let url = self.m.url.replace("{model}", &vars.model);
        let mut rb = agent().post(&url).header(&self.m.auth.header, format!("{}{api_key}", self.m.auth.prefix));
        for (k, v) in &self.m.request.headers {
            rb = rb.header(k, vars.text(v));
        }
        let fields = self.m.request.fields.iter().filter(|(_, v)| !vars.drops(v));
        let resp = match self.m.request.format {
            BodyFormat::Json => {
                let mut body = serde_json::Map::new();
                for (k, v) in fields {
                    insert_dotted(&mut body, k, vars.json(v));
                }
                rb.send_json(Json::Object(body)).map_err(net_err(id))?
            }
            BodyFormat::Multipart => {
                let mut form = Multipart::new();
                for (k, v) in fields {
                    form = match v.as_str() {
                        Some("{image}") => form.file(k, "image.png", "image/png", &vars.image),
                        Some("{mask}") => form.file(k, "mask.png", "image/png", vars.mask.as_deref().unwrap_or_default()),
                        Some(s) => form.text(k, &vars.text(s)),
                        None => form.text(k, &v.to_string()),
                    };
                }
                let (ct, body) = form.finish();
                rb.content_type(ct).send(&body[..]).map_err(net_err(id))?
            }
        };
        match self.m.response.kind {
            ResponseKind::Image => image_from_bytes(id, &read_body(id, resp)?),
            ResponseKind::Json => {
                let j = read_json(id, resp)?;
                let ptr = self.m.response.pointer.as_deref().unwrap_or("");
                let v = j.pointer(ptr).and_then(Json::as_str).ok_or_else(|| Error::Provider(format!("{id}: nothing at '{ptr}' in the response")))?;
                decode_image(id, v)
            }
        }
    }
}
