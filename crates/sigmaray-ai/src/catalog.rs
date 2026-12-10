//! The built-in model catalog (`models.toml`) with license records.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sigmaray_core::{Error, Result};
use sigmaray_sdk::ModelInfo;
use sigmaray_sdk::model::ImageModelSpec;

pub const CATALOG_TOML: &str = include_str!("../models.toml");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModelEntry {
    pub id: String,
    pub name: String,
    /// `depth`, `upscale`, `inpaint`, `normal`, ...
    pub task: String,
    /// The default model for its task.
    #[serde(default)]
    pub default: bool,
    pub license: String,
    pub commercial_use: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub homepage: String,
    /// Export script for models without a published ONNX file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_mb: Option<f64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// [`ImageModelSpec`] fields without `model`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<Json>,
    /// Files that must sit next to `model.onnx`, such as ONNX external weights.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<CompanionFile>,
}

/// A file installed beside the model under the name the ONNX graph references.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CompanionFile {
    pub name: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl ModelEntry {
    /// The image pipeline for this model; `None` for models that need custom handling.
    pub fn spec(&self) -> Result<Option<ImageModelSpec>> {
        let Some(p) = &self.pipeline else { return Ok(None) };
        let mut v = p.clone();
        let obj = v.as_object_mut().ok_or_else(|| Error::other(format!("model '{}': pipeline must be a table", self.id)))?;
        obj.insert("model".into(), Json::String(self.id.clone()));
        serde_json::from_value(v).map(Some).map_err(|e| Error::other(format!("model '{}': invalid pipeline: {e}", self.id)))
    }

    pub fn info(&self, installed: bool) -> ModelInfo {
        ModelInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            task: self.task.clone(),
            license: self.license.clone(),
            source_url: self.url.clone().unwrap_or_default(),
            size_mb: self.size_mb,
            installed,
            commercial_use: self.commercial_use,
            sha256: self.sha256.clone(),
            notes: self.notes.clone(),
        }
    }

    pub fn from_info(info: &ModelInfo) -> Self {
        Self {
            id: info.id.clone(),
            name: info.name.clone(),
            task: info.task.clone(),
            default: false,
            license: info.license.clone(),
            commercial_use: info.commercial_use,
            url: (!info.source_url.is_empty()).then(|| info.source_url.clone()),
            sha256: info.sha256.clone(),
            homepage: String::new(),
            export: None,
            size_mb: info.size_mb,
            notes: info.notes.clone(),
            pipeline: None,
            files: vec![],
        }
    }
}

/// A model that was reviewed and is not offered, with the reason.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ExcludedModel {
    pub id: String,
    /// Other names people use for the same models.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub name: String,
    pub license: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative: Option<String>,
    /// May be offered as a separately downloaded plugin with a warning.
    #[serde(default)]
    pub plugin_only: bool,
}

/// Commercially usable models that are not wired up yet.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CandidateModel {
    pub id: String,
    pub name: String,
    pub license: String,
    pub note: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    #[serde(default, rename = "model")]
    pub models: Vec<ModelEntry>,
    #[serde(default)]
    pub excluded: Vec<ExcludedModel>,
    #[serde(default)]
    pub allowed_not_integrated: Vec<CandidateModel>,
}

impl Catalog {
    pub fn builtin() -> Self {
        Self::parse(CATALOG_TOML).expect("models.toml is valid")
    }

    pub fn parse(text: &str) -> Result<Self> {
        let c: Catalog = toml::from_str(text).map_err(|e| Error::input(format!("model catalog: {e}")))?;
        for m in &c.models {
            if !m.commercial_use {
                return Err(Error::input(format!("model catalog: '{}' is not licensed for commercial use; list it under [[excluded]]", m.id)));
            }
            m.spec()?;
        }
        Ok(c)
    }

    pub fn get(&self, id: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn default_for(&self, task: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|m| m.task == task && m.default).or_else(|| self.models.iter().find(|m| m.task == task))
    }

    /// The licence audit as Markdown: offered, reviewed-and-excluded and candidate models.
    pub fn markdown(&self) -> String {
        let cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
        let mut md = String::from("# Local AI models\n\nGenerated by `sigmaray docs models` from `crates/sigmaray-ai/models.toml`.\n\n");
        md.push_str("## Offered\n\nAll are licensed for commercial use. Install with `sigmaray models install <id>`; models without a download are exported with the listed script and added with `sigmaray models import`.\n\n");
        md.push_str("| Id | Model | Task | Licence | Source | Notes |\n|---|---|---|---|---|---|\n");
        for m in &self.models {
            let source = match (&m.url, &m.export) {
                (Some(_), _) if m.sha256.is_some() => "download (SHA-256 pinned)".to_string(),
                (Some(_), _) => "download".to_string(),
                (None, Some(s)) => format!("export: `{s}`"),
                (None, None) => "import".to_string(),
            };
            let name = if m.homepage.is_empty() { cell(&m.name) } else { format!("[{}]({})", cell(&m.name), m.homepage) };
            let id = if m.default { format!("`{}` (default)", m.id) } else { format!("`{}`", m.id) };
            md.push_str(&format!("| {id} | {name} | {} | {} | {source} | {} |\n", m.task, cell(&m.license), cell(&m.notes)));
        }
        md.push_str("\n## Reviewed and not offered\n\n| Id | Model | Licence | Reason | Alternative |\n|---|---|---|---|---|\n");
        for x in &self.excluded {
            let reason = if x.plugin_only { format!("{} Separate plugin only.", x.reason) } else { x.reason.clone() };
            md.push_str(&format!("| `{}` | {} | {} | {} | {} |\n", x.id, cell(&x.name), cell(&x.license), cell(&reason), cell(x.alternative.as_deref().unwrap_or(""))));
        }
        if !self.allowed_not_integrated.is_empty() {
            md.push_str("\n## Allowed, not integrated yet\n\n| Id | Model | Licence | Note |\n|---|---|---|---|\n");
            for c in &self.allowed_not_integrated {
                md.push_str(&format!("| `{}` | {} | {} | {} |\n", c.id, cell(&c.name), cell(&c.license), cell(&c.note)));
            }
        }
        md
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_parses_and_only_lists_commercial_models() {
        let c = Catalog::builtin();
        assert!(c.models.len() >= 8);
        for task in ["depth", "upscale", "inpaint"] {
            assert!(c.default_for(task).is_some_and(|m| m.default), "no default {task} model");
        }
        for m in &c.models {
            assert!(m.url.is_some() || m.export.is_some(), "{} has neither url nor export script", m.id);
            assert!(!m.license.is_empty());
        }
        for excluded in ["dsine", "depth-pro", "marigold", "deepbump"] {
            assert!(c.excluded.iter().any(|e| e.id == excluded), "{excluded} should be recorded as excluded");
            assert!(c.get(excluded).is_none());
        }
        let da = c.get("depth-anything-v2-small").unwrap().spec().unwrap().unwrap();
        assert_eq!(da.multiple_of, 14);
    }
}
