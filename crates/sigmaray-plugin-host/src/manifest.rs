//! `sigmaray-plugin.toml` (plugin package) and `generator.toml` (declarative generator) formats.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use sigmaray_core::{Error, MapKind, Result};
use sigmaray_sdk::{Capability, Category, Example, GeneratorDescriptor, PortSpec, Source};

pub const PLUGIN_FILE: &str = "sigmaray-plugin.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    /// `generator.toml` files (WGSL shaders, ONNX models).
    Declarative,
    /// A subprocess speaking JSON-RPC over stdio.
    Process,
    /// A sandboxed WebAssembly component.
    Wasm,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginInfo {
    /// Unique id, lowercase with dots or dashes (e.g. `acme.weathering`).
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub homepage: String,
    pub kind: PluginKind,
    /// Resources the plugin needs; the user must approve each one.
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    #[serde(default = "one")]
    pub min_api_version: u32,
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessSection {
    /// Executable (relative paths resolve against the plugin folder, then PATH).
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional build command run by `sigmaray plugin install --build`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WasmSection {
    /// Path to the component (`.wasm`), relative to the plugin folder.
    pub component: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// Memory limit in MiB.
    #[serde(default = "default_memory")]
    pub max_memory_mb: u64,
}

fn default_memory() -> u64 {
    1024
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    pub plugin: PluginInfo,
    /// Declarative generator files (default: every `generator.toml` / `*.generator.toml` in the folder).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generators: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<ProcessSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wasm: Option<WasmSection>,
}

impl PluginManifest {
    /// Declared capabilities plus those implied by the plugin kind: subprocess plugins run
    /// unsandboxed native code, so approving one always grants network and filesystem access.
    pub fn required_capabilities(&self) -> Vec<Capability> {
        let mut caps = self.plugin.capabilities.clone();
        if self.plugin.kind == PluginKind::Process {
            for c in [Capability::Network, Capability::Filesystem] {
                if !caps.contains(&c) {
                    caps.push(c);
                }
            }
        }
        caps
    }

    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(PLUGIN_FILE);
        let text = std::fs::read_to_string(&path).map_err(|e| Error::NotFound(format!("{}: {e}", path.display())))?;
        let m: PluginManifest = toml::from_str(&text).map_err(|e| Error::input(format!("{}: {e}", path.display())))?;
        m.validate()?;
        Ok(m)
    }

    pub fn validate(&self) -> Result<()> {
        let id = &self.plugin.id;
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_')) {
            return Err(Error::input(format!("plugin id '{id}' must be lowercase letters, digits, '.', '-' or '_'")));
        }
        if self.plugin.min_api_version > sigmaray_sdk::API_VERSION {
            return Err(Error::Unavailable(format!("plugin '{id}' needs plugin API v{}, this host supports v{}", self.plugin.min_api_version, sigmaray_sdk::API_VERSION)));
        }
        match self.plugin.kind {
            PluginKind::Process if self.process.is_none() => Err(Error::input(format!("plugin '{id}': kind = \"process\" requires a [process] section"))),
            PluginKind::Wasm if self.wasm.is_none() => Err(Error::input(format!("plugin '{id}': kind = \"wasm\" requires a [wasm] section"))),
            _ => Ok(()),
        }
    }

    /// Declarative generator files of this plugin.
    pub fn generator_files(&self, dir: &Path) -> Vec<PathBuf> {
        if !self.generators.is_empty() {
            return self.generators.iter().map(|g| dir.join(g)).collect();
        }
        let mut found = vec![];
        let mut stack = vec![(dir.to_path_buf(), 0)];
        while let Some((d, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if p.is_dir() && depth < 2 && !name.starts_with('.') && name != "target" && name != "node_modules" {
                    stack.push((p, depth + 1));
                } else if name == "generator.toml" || name.ends_with(".generator.toml") {
                    found.push(p);
                }
            }
        }
        found.sort();
        found
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortDef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MapKind>,
    #[serde(default = "yes")]
    pub required: bool,
    #[serde(default)]
    pub description: String,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    Number,
    Integer,
    Boolean,
    /// One of `values`; passed to shaders as the index.
    Enum,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamDef {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: ParamType,
    #[serde(default)]
    pub default: Option<Json>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub description: String,
    /// GUI hint: `slider`, `angle`, `toggle`, `dropdown`, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<String>,
}

impl ParamDef {
    pub fn default_value(&self) -> Json {
        if let Some(d) = &self.default {
            return d.clone();
        }
        match self.ty {
            ParamType::Number => json!(self.min.unwrap_or(0.0).max(0.0).min(self.max.unwrap_or(f64::MAX))),
            ParamType::Integer => json!(self.min.unwrap_or(0.0).max(0.0) as i64),
            ParamType::Boolean => json!(false),
            ParamType::Enum => json!(self.values.first().cloned().unwrap_or_default()),
        }
    }

    /// Numeric value fed to shaders.
    pub fn as_f32(&self, v: &Json) -> Result<f32> {
        let bad = || Error::params(format!("param '{}' has an invalid value {v}", self.name));
        Ok(match self.ty {
            ParamType::Number | ParamType::Integer => v.as_f64().ok_or_else(bad)? as f32,
            ParamType::Boolean => {
                if v.as_bool().ok_or_else(bad)? {
                    1.0
                } else {
                    0.0
                }
            }
            ParamType::Enum => {
                let s = v.as_str().ok_or_else(bad)?;
                self.values.iter().position(|x| x == s).ok_or_else(|| Error::params(format!("param '{}' must be one of {:?}", self.name, self.values)))? as f32
            }
        })
    }
}

/// JSON Schema (draft 2020-12) for a list of params, including `x-ui` hints.
pub fn params_schema(params: &[ParamDef]) -> Json {
    let mut props = Map::new();
    for p in params {
        let mut s = match p.ty {
            ParamType::Number => json!({ "type": "number" }),
            ParamType::Integer => json!({ "type": "integer" }),
            ParamType::Boolean => json!({ "type": "boolean" }),
            ParamType::Enum => json!({ "type": "string", "enum": p.values }),
        };
        let o = s.as_object_mut().expect("object");
        if let Some(min) = p.min {
            o.insert("minimum".into(), json!(min));
        }
        if let Some(max) = p.max {
            o.insert("maximum".into(), json!(max));
        }
        if !p.description.is_empty() {
            o.insert("description".into(), json!(p.description));
        }
        o.insert("default".into(), p.default_value());
        if let Some(ui) = &p.ui {
            o.insert("x-ui".into(), json!({ "widget": ui }));
        }
        props.insert(p.name.clone(), s);
    }
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "additionalProperties": false,
        "properties": props,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratorType {
    Wgsl,
    Onnx,
}

/// ONNX model referenced by a declarative generator.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelDef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Local file, relative to the generator file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub license: String,
    #[serde(default)]
    pub commercial_use: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_mb: Option<f64>,
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratorManifest {
    #[serde(rename = "type")]
    pub ty: GeneratorType,
    pub id: String,
    #[serde(default = "one")]
    pub version: u32,
    pub name: String,
    pub category: Category,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Output tiles seamlessly when inputs do.
    #[serde(default)]
    pub tiling: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// WGSL: shader file, relative to this file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<String>,
    /// WGSL: output channel count (default: same as the first input).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_channels: Option<u8>,
    /// ONNX: the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelDef>,
    /// ONNX: preprocessing/postprocessing (`sigmaray_sdk::model::ImageModelSpec` fields).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<Json>,
    #[serde(default)]
    pub inputs: Vec<PortDef>,
    #[serde(default)]
    pub outputs: Vec<PortDef>,
    #[serde(default)]
    pub params: Vec<ParamDef>,
    #[serde(default)]
    pub examples: Vec<Example>,
}

impl GeneratorManifest {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| Error::NotFound(format!("{}: {e}", path.display())))?;
        let m: GeneratorManifest = toml::from_str(&text).map_err(|e| Error::input(format!("{}: {e}", path.display())))?;
        Ok(m)
    }

    pub fn descriptor(&self, plugin_id: &str, capabilities: &[Capability]) -> Result<GeneratorDescriptor> {
        let mut d = GeneratorDescriptor::new(&self.id, self.version, &self.name, self.category).description(&self.description);
        d.aliases = self.aliases.clone();
        d.tags = self.tags.clone();
        d.preserves_tiling = self.tiling;
        d.license = self.license.clone();
        d.examples = self.examples.clone();
        d.source = Source::Plugin(plugin_id.to_string());
        for p in &self.inputs {
            let mut s = PortSpec::image(&p.name).doc(&p.description);
            s.kind = p.kind;
            s.required = p.required;
            d = d.input(s);
        }
        for p in &self.outputs {
            let mut s = PortSpec::image(&p.name).doc(&p.description);
            s.kind = p.kind;
            d = d.output(s);
        }
        for c in capabilities {
            d = d.capability(*c);
        }
        match self.ty {
            GeneratorType::Wgsl => d = d.capability(Capability::Gpu),
            GeneratorType::Onnx => d = d.capability(Capability::AiLocal),
        }
        d.validate().map_err(Error::input)?;
        if self.outputs.len() != 1 {
            return Err(Error::input(format!("{}: declarative generators have exactly one output", self.id)));
        }
        let mut seen = std::collections::HashSet::new();
        for p in &self.params {
            if !seen.insert(&p.name) {
                return Err(Error::input(format!("{}: duplicate param '{}'", self.id, p.name)));
            }
            if p.ty == ParamType::Enum && p.values.is_empty() {
                return Err(Error::input(format!("{}: enum param '{}' needs `values`", self.id, p.name)));
            }
        }
        Ok(d)
    }
}
