//! In-memory media for the webview: loaded sources, job results and the `sigmaray://` protocol
//! that streams them as PNG, 16-bit heights or packed mesh buffers (no base64 over IPC).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};
use sigmaray_core::{Image, Mesh, Wrap, imgproc};
use sigmaray_sdk::Value;

/// Display textures are capped at this size; the engine keeps full resolution.
const DISPLAY_MAX: u32 = 2048;
/// Results of this many recent jobs stay addressable (pinned values are kept separately).
const THUMB_MAX: u32 = 96;
/// Results of this many recent jobs stay addressable (pinned values are kept separately).
const KEEP_JOBS: usize = 16;
const ENCODED_CACHE: usize = 48;

pub struct Source {
    pub path: PathBuf,
    pub value: Value,
    /// A copy at most `PREVIEW_SIZE` on its longest side, used for live previews.
    pub preview: Option<Value>,
}

#[derive(Default)]
pub struct Media {
    sources: RwLock<HashMap<String, Arc<Source>>>,
    jobs: Mutex<VecDeque<(String, HashMap<String, Value>)>>,
    pinned: RwLock<HashMap<String, Value>>,
    files: RwLock<HashMap<String, PathBuf>>,
    encoded: Mutex<VecDeque<(String, Arc<Vec<u8>>)>>,
}

pub struct Response {
    pub status: u16,
    pub mime: &'static str,
    pub body: Arc<Vec<u8>>,
}

impl Response {
    fn ok(mime: &'static str, body: Arc<Vec<u8>>) -> Self {
        Self { status: 200, mime, body }
    }
    fn error(status: u16, msg: impl Into<String>) -> Self {
        Self { status, mime: "text/plain", body: Arc::new(msg.into().into_bytes()) }
    }
}

impl Media {
    pub fn add_source(&self, id: &str, source: Source) {
        self.sources.write().insert(id.to_string(), Arc::new(source));
    }

    pub fn source_by_path(&self, path: &std::path::Path) -> Option<Arc<Source>> {
        self.sources.read().values().find(|s| same_path(&s.path, path)).cloned()
    }

    fn source(&self, id: &str) -> Option<Arc<Source>> {
        self.sources.read().get(id).cloned()
    }

    pub fn add_job(&self, job: &str, values: HashMap<String, Value>) {
        let mut jobs = self.jobs.lock();
        jobs.push_back((job.to_string(), values));
        while jobs.len() > KEEP_JOBS {
            jobs.pop_front();
        }
    }

    pub fn value(&self, job: &str, key: &str) -> Option<Value> {
        if job == "pin" {
            return self.pinned.read().get(key).cloned();
        }
        self.jobs.lock().iter().rev().find(|(j, _)| j == job).and_then(|(_, v)| v.get(key).cloned())
    }

    pub fn pin(&self, id: &str, v: Value) {
        self.pinned.write().insert(id.to_string(), v);
    }

    pub fn allow_file(&self, id: &str, path: PathBuf) {
        self.files.write().insert(id.to_string(), path);
    }

    /// Serve `/{route}/...`. Routes:
    /// `src/{id}` and `img/{job}/{key}` (8-bit PNG for display), `thumbsrc/{id}` and `thumb/{job}/{key}` (small PNG), `raw/{job}/{key}` and `rawsrc/{id}`
    /// (16-bit first channel with a `u32 width, u32 height` header), `hdr/{job}/{key}` and `hdrsrc/{id}` (Radiance HDR, for sky previews),
    /// `mesh/{id}`, `file/{id}`.
    pub fn serve(&self, path: &str) -> Response {
        let parts: Vec<String> = path.trim_start_matches('/').split('/').map(percent_decode).collect();
        let cache_key = parts.join("/");
        if let Some(hit) = self.encoded.lock().iter().find(|(k, _)| *k == cache_key).map(|(_, b)| b.clone()) {
            let mime = mime_for(&parts[0]);
            return Response::ok(mime, hit);
        }
        let result = match parts.as_slice() {
            [r, id] if r == "src" => self.source(id).map(|s| png(&s.value)),
            [r, id] if r == "thumbsrc" => self.source(id).map(|s| thumb(&s.value)),
            [r, job, key] if r == "thumb" => self.value(job, key).map(|v| thumb(&v)),
            [r, id] if r == "rawsrc" => self.source(id).map(|s| raw16(&s.value)),
            [r, job, key] if r == "img" => self.value(job, key).map(|v| png(&v)),
            [r, job, key] if r == "raw" => self.value(job, key).map(|v| raw16(&v)),
            [r, id] if r == "hdrsrc" => self.source(id).map(|s| hdr(&s.value)),
            [r, job, key] if r == "hdr" => self.value(job, key).map(|v| hdr(&v)),
            [r, id] if r == "mesh" => self.source(id).map(|s| match &s.value {
                Value::Mesh(m) => Ok(mesh_buffer(m)),
                _ => Err("not a mesh".to_string()),
            }),
            [r, id] if r == "file" => self.files.read().get(id).cloned().map(|p| std::fs::read(&p).map_err(|e| e.to_string())),
            _ => return Response::error(400, format!("unknown media path '{path}'")),
        };
        match result {
            None => Response::error(404, format!("'{path}' is no longer available")),
            Some(Err(e)) => Response::error(500, e),
            Some(Ok(bytes)) => {
                let body = Arc::new(bytes);
                if parts[0] != "file" {
                    let mut enc = self.encoded.lock();
                    enc.push_back((cache_key, body.clone()));
                    while enc.len() > ENCODED_CACHE {
                        enc.pop_front();
                    }
                }
                let mime = mime_for(&parts[0]);
                Response::ok(mime, body)
            }
        }
    }
}

fn mime_for(route: &str) -> &'static str {
    if matches!(route, "img" | "src" | "thumb" | "thumbsrc") { "image/png" } else { "application/octet-stream" }
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

fn as_image(v: &Value) -> Result<&Image, String> {
    match v {
        Value::Image(img) => Ok(img),
        _ => Err("not an image".into()),
    }
}

fn png(v: &Value) -> Result<Vec<u8>, String> {
    let img = as_image(v)?;
    sigmaray_io::encode_png_preview(img, DISPLAY_MAX).map_err(|e| e.to_string())
}

fn thumb(v: &Value) -> Result<Vec<u8>, String> {
    sigmaray_io::encode_png_preview(as_image(v)?, THUMB_MAX).map_err(|e| e.to_string())
}

fn raw16(v: &Value) -> Result<Vec<u8>, String> {
    let img = imgproc::fit_within(as_image(v)?, DISPLAY_MAX, Wrap::Clamp);
    let (w, h) = img.dims();
    let ch = img.channels() as usize;
    let mut out = Vec::with_capacity(8 + (w * h) as usize * 2);
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    for px in img.data().chunks(ch) {
        out.extend_from_slice(&((px[0].clamp(0.0, 1.0) * 65535.0).round() as u16).to_le_bytes());
    }
    Ok(out)
}

/// Linear RGB with values above 1 kept, so sky previews light the scene like the real map.
fn hdr(v: &Value) -> Result<Vec<u8>, String> {
    let img = imgproc::fit_within(as_image(v)?, DISPLAY_MAX, Wrap::Repeat);
    sigmaray_io::encode(&img, sigmaray_io::ImageFormat::Hdr, sigmaray_core::BitDepth::F32, 0).map_err(|e| e.to_string())
}

/// `SRM1`, vertex count, triangle count, flags (1 = UVs), then positions, normals, UVs and indices.
fn mesh_buffer(m: &Mesh) -> Vec<u8> {
    let mut m = m.clone();
    if m.normals.is_none() {
        m.compute_normals();
    }
    let (nv, nt) = (m.positions.len() as u32, m.triangles.len() as u32);
    let mut out = Vec::with_capacity(16 + nv as usize * 32 + nt as usize * 12);
    out.extend_from_slice(b"SRM1");
    out.extend_from_slice(&nv.to_le_bytes());
    out.extend_from_slice(&nt.to_le_bytes());
    out.extend_from_slice(&(m.uvs.is_some() as u32).to_le_bytes());
    let f = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
    for p in &m.positions {
        p.iter().for_each(|v| f(&mut out, *v));
    }
    for n in m.normals.as_deref().unwrap_or(&[]) {
        n.iter().for_each(|v| f(&mut out, *v));
    }
    for uv in m.uvs.as_deref().unwrap_or(&[]) {
        uv.iter().for_each(|v| f(&mut out, *v));
    }
    for t in &m.triangles {
        t.iter().for_each(|i| out.extend_from_slice(&i.to_le_bytes()));
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(percent_decode("height.height"), "height.height");
        assert_eq!(percent_decode("a%2Fb%20c"), "a/b c");
        assert_eq!(percent_decode("bad%zz"), "bad%zz");
        assert_eq!(percent_decode("end%2"), "end%2");
    }

    #[test]
    fn serves_results_and_reports_missing_ones() {
        let media = Media::default();
        let img = Image::from_fn_gray(4, 2, |x, _| x as f32 / 3.0);
        media.add_job("j1", HashMap::from([("n.height".to_string(), Value::from(img))]));
        let png = media.serve("/img/j1/n.height");
        assert_eq!((png.status, png.mime), (200, "image/png"));
        let raw = media.serve("/raw/j1/n.height");
        assert_eq!(raw.body.len(), 8 + 4 * 2 * 2);
        assert_eq!(&raw.body[0..4], &4u32.to_le_bytes());
        let hdr = media.serve("/hdr/j1/n.height");
        assert_eq!(hdr.status, 200);
        assert!(hdr.body.starts_with(b"#?RADIANCE"));
        assert_eq!(media.serve("/img/j9/x").status, 404);
        assert_eq!(media.serve("/nope").status, 400);
    }
}
