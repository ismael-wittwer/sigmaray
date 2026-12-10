use std::collections::BTreeMap;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sigmaray_core::{BitDepth, Error, MapKind, Result};

/// A recipe file (`.sigma.toml` or `.sigma.json`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// Recipe format version (currently 1).
    #[serde(default = "one")]
    pub version: u32,
    /// Material name, available as `{name}` in output paths.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub settings: Settings,
    /// Named inputs: file paths (images or meshes) or detailed specs.
    #[serde(default)]
    pub inputs: BTreeMap<String, InputSpec>,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub outputs: Vec<OutputSpec>,
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Seed passed to generators that use randomness.
    #[serde(default)]
    pub seed: u64,
    /// Default bit depth for outputs without an explicit one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<BitDepth>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(untagged)]
pub enum InputSpec {
    /// Path to an image or mesh file, relative to the recipe.
    Path(String),
    Detailed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// How to interpret an image (e.g. "normal" keeps data non-color).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<MapKind>,
        /// Inline scalar/JSON value instead of a file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<Json>,
    },
}

impl InputSpec {
    pub fn path(&self) -> Option<&str> {
        match self {
            InputSpec::Path(p) => Some(p),
            InputSpec::Detailed { path, .. } => path.as_deref(),
        }
    }
    pub fn kind(&self) -> Option<MapKind> {
        match self {
            InputSpec::Path(_) => None,
            InputSpec::Detailed { kind, .. } => *kind,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    /// Generator id, optionally pinned to a version (`normal.from_height@1`).
    pub op: String,
    /// Port name -> source (`input_name`, `node_id` or `node_id.port`).
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    #[serde(default = "empty_object")]
    pub params: Json,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// Optional GUI layout position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 2]>,
}

fn empty_object() -> Json {
    Json::Object(Default::default())
}
fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OutputSpec {
    /// Source: `node_id.port` (or `node_id` for its first output).
    pub from: String,
    /// Output path; supports `{name}`, `{node}`, `{port}` and `{ext}` placeholders.
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<BitDepth>,
    /// Skip silently when the node does not produce this (optional) output.
    #[serde(default, skip_serializing_if = "is_false")]
    pub optional: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A parsed reference to where a node input comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceRef {
    Input(String),
    Node { node: String, port: Option<String> },
}

impl Recipe {
    pub fn from_path(path: impl AsRef<Path>) -> Result<Recipe> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|e| Error::NotFound(format!("{}: {e}", path.display())))?;
        let is_json = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
        Self::parse(&text, is_json)
    }

    pub fn parse(text: &str, json: bool) -> Result<Recipe> {
        let r: Recipe = if json {
            serde_json::from_str(text).map_err(|e| Error::input(format!("recipe: {e}")))?
        } else {
            toml::from_str(text).map_err(|e| Error::input(format!("recipe: {e}")))?
        };
        if r.version != 1 {
            return Err(Error::input(format!("unsupported recipe version {}", r.version)));
        }
        Ok(r)
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|e| Error::other(format!("serialize recipe: {e}")))
    }

    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| Error::other(e.to_string()))
    }

    pub fn json_schema() -> Json {
        sigmaray_sdk::schema::schema_for::<Recipe>()
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Resolve a source string. Recipe inputs take precedence over node ids.
    pub fn parse_source(&self, s: &str) -> Result<SourceRef> {
        let s = s.strip_prefix('$').unwrap_or(s);
        if self.inputs.contains_key(s) {
            return Ok(SourceRef::Input(s.to_string()));
        }
        let (node, port) = match s.split_once('.') {
            Some((n, p)) => (n, Some(p.to_string())),
            None => (s, None),
        };
        if self.node(node).is_some() {
            return Ok(SourceRef::Node { node: node.to_string(), port });
        }
        Err(Error::input(format!("unknown source '{s}' (not a recipe input or node id)")))
    }
}
