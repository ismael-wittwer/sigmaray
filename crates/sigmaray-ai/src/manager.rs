//! Model files on disk: download on demand, hash pinning, import and removal.
//!
//! Layout: `<models_dir>/<id>/model.onnx` plus `<models_dir>/<id>/info.json`, which records the
//! SHA-256 and source of the installed file.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sigmaray_core::{Error, Result};
use sigmaray_sdk::ModelInfo;

use crate::catalog::{Catalog, ModelEntry};

const MODEL_FILE: &str = "model.onnx";
const INFO_FILE: &str = "info.json";

/// What is recorded next to an installed model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InstalledInfo {
    pub sha256: String,
    pub source: String,
    pub bytes: u64,
    pub installed_unix: u64,
    /// The hash was not pinned in the catalog and was trusted on first use.
    #[serde(default)]
    pub trusted_on_first_use: bool,
    /// SHA-256 of each companion file, by file name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub files: std::collections::BTreeMap<String, String>,
}

/// Download progress: bytes done, total bytes when known.
pub type DownloadProgress<'a> = &'a dyn Fn(u64, Option<u64>);

pub struct ModelManager {
    dir: PathBuf,
    catalog: Catalog,
    /// Models made known at runtime (declarative ONNX plugins).
    registered: RwLock<Vec<ModelEntry>>,
    auto_download: bool,
}

pub fn default_models_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("SIGMARAY_MODEL_DIR") {
        return PathBuf::from(d);
    }
    directories::ProjectDirs::from("dev", "sigmaray", "sigmaray").map(|d| d.data_dir().join("models")).unwrap_or_else(|| PathBuf::from(".sigmaray/models"))
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn is_remote(src: &str) -> bool {
    src.starts_with("https://") || src.starts_with("http://")
}

/// Stream `url` to `dest` through a `.part` file; returns the SHA-256 and byte count.
fn download(id: &str, url: &str, dest: &Path, expected: Option<&str>, progress: DownloadProgress<'_>, cancelled: &dyn Fn() -> bool) -> Result<(String, u64)> {
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let agent: ureq::Agent = ureq::Agent::config_builder().user_agent(concat!("sigmaray/", env!("CARGO_PKG_VERSION"))).build().into();
    let mut resp = agent.get(url).call().map_err(|e| Error::Unavailable(format!("download {url}: {e}")))?;
    let total = resp.body().content_length();
    let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader();
    let mut out = std::fs::File::create(&part)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        if cancelled() {
            drop(out);
            let _ = std::fs::remove_file(&part);
            return Err(Error::Cancelled);
        }
        let n = reader.read(&mut buf).map_err(|e| Error::Unavailable(format!("download {url}: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        done += n as u64;
        progress(done, total);
    }
    out.flush()?;
    drop(out);
    if total.is_some_and(|t| t != done) {
        let _ = std::fs::remove_file(&part);
        return Err(Error::Unavailable(format!("download {url}: got {done} of {} bytes", total.unwrap_or(0))));
    }
    let hash = hex::encode(hasher.finalize());
    if let Some(exp) = expected
        && !exp.eq_ignore_ascii_case(&hash)
    {
        let _ = std::fs::remove_file(&part);
        return Err(Error::input(format!("model '{id}': SHA-256 mismatch for {url} (expected {exp}, got {hash}); refusing to install")));
    }
    std::fs::rename(&part, dest)?;
    Ok((hash, done))
}

impl ModelManager {
    pub fn new(dir: PathBuf, catalog: Catalog) -> Self {
        Self { dir, catalog, registered: RwLock::new(vec![]), auto_download: false }
    }

    /// `SIGMARAY_MODEL_DIR` (or the platform data folder) with the built-in catalog.
    /// `SIGMARAY_AUTO_DOWNLOAD=1` lets generators download missing models on first use.
    pub fn from_env() -> Self {
        let auto = std::env::var("SIGMARAY_AUTO_DOWNLOAD").is_ok_and(|v| matches!(v.as_str(), "1" | "true" | "yes"));
        Self::new(default_models_dir(), Catalog::builtin()).with_auto_download(auto)
    }

    pub fn with_auto_download(mut self, on: bool) -> Self {
        self.auto_download = on;
        self
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn entry(&self, id: &str) -> Option<ModelEntry> {
        self.registered.read().iter().find(|m| m.id == id).cloned().or_else(|| self.catalog.get(id).cloned())
    }

    fn require(&self, id: &str) -> Result<ModelEntry> {
        self.entry(id).ok_or_else(|| {
            if let Some(x) = self.catalog.excluded.iter().find(|x| x.id == id || x.aliases.iter().any(|a| a == id)) {
                return Error::Unavailable(format!("model '{id}' is not offered: {} ({})", x.reason, x.license));
            }
            let known: Vec<String> = self.entries().into_iter().map(|m| m.id).collect();
            Error::NotFound(format!("unknown model '{id}' (known: {})", known.join(", ")))
        })
    }

    /// Catalog plus registered entries.
    pub fn entries(&self) -> Vec<ModelEntry> {
        let reg = self.registered.read();
        let mut v: Vec<ModelEntry> = self.catalog.models.iter().filter(|m| !reg.iter().any(|r| r.id == m.id)).cloned().collect();
        v.extend(reg.iter().cloned());
        v
    }

    pub fn model_dir(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    /// The file a model runs from, if present: an installed copy, or a registered local file.
    pub fn installed_path(&self, id: &str) -> Option<PathBuf> {
        let e = self.entry(id);
        let dir = self.model_dir(id);
        let p = dir.join(MODEL_FILE);
        if p.is_file() && e.as_ref().is_none_or(|e| e.files.iter().all(|f| dir.join(&f.name).is_file())) {
            return Some(p);
        }
        let e = e?;
        let src = e.url?;
        (!is_remote(&src)).then(|| PathBuf::from(src)).filter(|p| p.is_file())
    }

    pub fn installed_info(&self, id: &str) -> Option<InstalledInfo> {
        let text = std::fs::read_to_string(self.model_dir(id).join(INFO_FILE)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn list(&self) -> Vec<ModelInfo> {
        self.entries()
            .into_iter()
            .map(|e| {
                let installed = self.installed_path(&e.id).is_some();
                let mut info = e.info(installed);
                if info.sha256.is_none() {
                    info.sha256 = self.installed_info(&e.id).map(|i| i.sha256);
                }
                info
            })
            .collect()
    }

    /// Make a model known (idempotent). Local `source_url` paths run in place.
    pub fn register(&self, info: ModelInfo) -> Result<()> {
        let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        if info.id.is_empty() || !info.id.chars().all(valid) || info.id.contains("..") {
            return Err(Error::params(format!("invalid model id '{}'", info.id)));
        }
        if !info.commercial_use {
            tracing::warn!("model '{}' ({}) is not marked for commercial use", info.id, info.license);
        }
        let mut reg = self.registered.write();
        let entry = ModelEntry::from_info(&info);
        if let Some(existing) = self.catalog.get(&info.id) {
            if existing.url.is_some() && existing.url != entry.url {
                return Err(Error::params(format!("model id '{}' is a built-in model with a different source", info.id)));
            }
            return Ok(());
        }
        match reg.iter_mut().find(|m| m.id == info.id) {
            Some(m) => *m = entry,
            None => reg.push(entry),
        }
        Ok(())
    }

    /// Resolve the file to run, downloading it when auto-download is on.
    pub fn resolve(&self, id: &str) -> Result<PathBuf> {
        let e = self.require(id)?;
        if let Some(p) = self.installed_path(id) {
            return Ok(p);
        }
        if self.auto_download && e.url.as_deref().is_some_and(is_remote) {
            tracing::info!("downloading model '{id}'");
            return self.install(id, &|_, _| {}, &|| false);
        }
        let how = match (&e.url, &e.export) {
            (Some(_), _) => format!("run `sigmaray models install {id}` (or set SIGMARAY_AUTO_DOWNLOAD=1)"),
            (None, Some(script)) => format!("export it with {script}, then `sigmaray models import {id} <file.onnx>`"),
            (None, None) => format!("`sigmaray models import {id} <file.onnx>`"),
        };
        Err(Error::Unavailable(format!("model '{id}' is not installed: {how}")))
    }

    /// Download a model into the model folder, verifying its SHA-256.
    pub fn install(&self, id: &str, progress: DownloadProgress<'_>, cancelled: &dyn Fn() -> bool) -> Result<PathBuf> {
        let e = self.require(id)?;
        let url = e.url.clone().ok_or_else(|| match &e.export {
            Some(s) => Error::Unavailable(format!("model '{id}' has no download; export it with {s} and use `sigmaray models import`")),
            None => Error::Unavailable(format!("model '{id}' has no download URL")),
        })?;
        if !is_remote(&url) {
            return self.import(id, Path::new(&url));
        }
        let dir = self.model_dir(id);
        std::fs::create_dir_all(&dir)?;
        let previous = self.installed_info(id);
        let mut files = std::collections::BTreeMap::new();
        let mut bytes = 0u64;
        let mut pinned = e.sha256.is_some();
        for f in &e.files {
            let expected = f.sha256.clone().or_else(|| previous.as_ref().and_then(|i| i.files.get(&f.name).cloned()));
            pinned &= f.sha256.is_some();
            let (hash, n) = download(id, &f.url, &dir.join(&f.name), expected.as_deref(), progress, cancelled)?;
            files.insert(f.name.clone(), hash);
            bytes += n;
        }
        let expected = e.sha256.clone().or_else(|| previous.map(|i| i.sha256));
        let path = dir.join(MODEL_FILE);
        let (hash, n) = download(id, &url, &path, expected.as_deref(), progress, cancelled)?;
        bytes += n;
        self.write_info(id, &InstalledInfo { sha256: hash, source: url, bytes, installed_unix: now(), trusted_on_first_use: !pinned, files })?;
        Ok(path)
    }

    /// Install a local ONNX file (exported models, offline machines).
    pub fn import(&self, id: &str, file: &Path) -> Result<PathBuf> {
        let e = self.require(id)?;
        if !file.is_file() {
            return Err(Error::NotFound(format!("{} is not a file", file.display())));
        }
        let hash = sha256_file(file)?;
        if let Some(exp) = &e.sha256
            && !exp.eq_ignore_ascii_case(&hash)
        {
            return Err(Error::input(format!("model '{id}': SHA-256 mismatch (expected {exp}, got {hash})")));
        }
        let src_dir = file.parent().unwrap_or(Path::new("."));
        let mut files = std::collections::BTreeMap::new();
        for f in &e.files {
            let src = src_dir.join(&f.name);
            if !src.is_file() {
                return Err(Error::NotFound(format!("model '{id}' needs {} next to {}", f.name, file.display())));
            }
            let h = sha256_file(&src)?;
            if let Some(exp) = &f.sha256
                && !exp.eq_ignore_ascii_case(&h)
            {
                return Err(Error::input(format!("model '{id}': SHA-256 mismatch for {} (expected {exp}, got {h})", f.name)));
            }
            files.insert(f.name.clone(), h);
        }
        let dir = self.model_dir(id);
        std::fs::create_dir_all(&dir)?;
        let mut bytes = 0;
        for name in files.keys() {
            bytes += std::fs::copy(src_dir.join(name), dir.join(name))?;
        }
        let path = dir.join(MODEL_FILE);
        bytes += std::fs::copy(file, &path)?;
        let pinned = e.sha256.is_some() && e.files.iter().all(|f| f.sha256.is_some());
        self.write_info(id, &InstalledInfo { sha256: hash, source: file.display().to_string(), bytes, installed_unix: now(), trusted_on_first_use: !pinned, files })?;
        Ok(path)
    }

    /// Recompute the installed files' hashes and compare them with the pinned or recorded ones.
    pub fn verify(&self, id: &str) -> Result<String> {
        let path = self.installed_path(id).ok_or_else(|| Error::NotFound(format!("model '{id}' is not installed")))?;
        let entry = self.entry(id);
        let info = self.installed_info(id);
        let mismatch = |name: &str, exp: &str, got: &str| Error::input(format!("model '{id}': SHA-256 mismatch for {name} (expected {exp}, got {got})"));
        for f in entry.as_ref().map(|e| e.files.as_slice()).unwrap_or_default() {
            let got = sha256_file(&self.model_dir(id).join(&f.name))?;
            if let Some(exp) = f.sha256.clone().or_else(|| info.as_ref().and_then(|i| i.files.get(&f.name).cloned()))
                && !exp.eq_ignore_ascii_case(&got)
            {
                return Err(mismatch(&f.name, &exp, &got));
            }
        }
        let hash = sha256_file(&path)?;
        match entry.and_then(|e| e.sha256).or_else(|| info.map(|i| i.sha256)) {
            Some(exp) if !exp.eq_ignore_ascii_case(&hash) => Err(mismatch(MODEL_FILE, &exp, &hash)),
            _ => Ok(hash),
        }
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let dir = self.model_dir(id);
        if !dir.join(MODEL_FILE).is_file() {
            return Err(Error::NotFound(format!("model '{id}' is not installed")));
        }
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    fn write_info(&self, id: &str, info: &InstalledInfo) -> Result<()> {
        std::fs::write(self.model_dir(id).join(INFO_FILE), serde_json::to_string_pretty(info)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager(dir: &Path) -> ModelManager {
        ModelManager::new(dir.to_path_buf(), Catalog::builtin())
    }

    #[test]
    fn import_verify_remove() {
        let tmp = tempfile::tempdir().unwrap();
        let m = manager(tmp.path());
        let src = tmp.path().join("exported.onnx");
        std::fs::write(&src, b"not really onnx").unwrap();
        assert!(matches!(m.resolve("realesrgan-x4plus"), Err(Error::Unavailable(msg)) if msg.contains("export_realesrgan.py")));
        m.import("realesrgan-x4plus", &src).unwrap();
        assert!(m.list().iter().any(|i| i.id == "realesrgan-x4plus" && i.installed));
        let info = m.installed_info("realesrgan-x4plus").unwrap();
        assert!(info.trusted_on_first_use);
        assert_eq!(m.verify("realesrgan-x4plus").unwrap(), info.sha256);

        std::fs::write(m.installed_path("realesrgan-x4plus").unwrap(), b"tampered").unwrap();
        assert!(m.verify("realesrgan-x4plus").is_err(), "tampering is detected");
        m.remove("realesrgan-x4plus").unwrap();
        assert!(m.installed_path("realesrgan-x4plus").is_none());
    }

    #[test]
    fn companion_files_are_imported_and_verified() {
        let tmp = tempfile::tempdir().unwrap();
        let catalog = Catalog::parse(
            r#"
            [[model]]
            id = "split"
            name = "Split weights"
            task = "depth"
            license = "MIT"
            commercial_use = true
            url = "https://example.invalid/model.onnx"
            files = [{ name = "model.onnx_data", url = "https://example.invalid/model.onnx_data" }]
            "#,
        )
        .unwrap();
        let m = ModelManager::new(tmp.path().join("models"), catalog);
        let id = "split";
        let src = tmp.path().join("export");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("da3.onnx"), b"graph").unwrap();
        assert!(matches!(m.import(id, &src.join("da3.onnx")), Err(Error::NotFound(msg)) if msg.contains("model.onnx_data")));

        std::fs::write(src.join("model.onnx_data"), b"weights").unwrap();
        m.import(id, &src.join("da3.onnx")).unwrap();
        assert!(m.installed_info(id).unwrap().files.contains_key("model.onnx_data"));
        m.verify(id).unwrap();

        let data = m.model_dir(id).join("model.onnx_data");
        std::fs::write(&data, b"tampered").unwrap();
        assert!(matches!(m.verify(id), Err(e) if e.to_string().contains("model.onnx_data")));
        std::fs::remove_file(&data).unwrap();
        assert!(m.installed_path(id).is_none(), "a model without its weights is not installed");
    }

    #[test]
    fn excluded_and_unknown_models_explain_themselves() {
        let tmp = tempfile::tempdir().unwrap();
        let m = manager(tmp.path());
        assert!(matches!(m.resolve("dsine"), Err(Error::Unavailable(msg)) if msg.contains("non-commercial")));
        assert!(matches!(m.resolve("nope"), Err(Error::NotFound(msg)) if msg.contains("depth-anything-v2-small")));
        assert!(matches!(m.resolve("depth-anything-v2-small"), Err(Error::Unavailable(msg)) if msg.contains("sigmaray models install")));
    }

    #[test]
    fn registered_local_models_run_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let m = manager(tmp.path());
        let file = tmp.path().join("mine.onnx");
        std::fs::write(&file, b"x").unwrap();
        let info = ModelInfo {
            id: "acme-depth".into(),
            name: "Acme depth".into(),
            task: "depth".into(),
            license: "MIT".into(),
            source_url: file.display().to_string(),
            size_mb: None,
            installed: false,
            commercial_use: true,
            sha256: None,
            notes: String::new(),
        };
        m.register(info.clone()).unwrap();
        m.register(info).unwrap();
        assert_eq!(m.resolve("acme-depth").unwrap(), file);
        assert_eq!(m.entries().iter().filter(|e| e.id == "acme-depth").count(), 1);
    }
}
