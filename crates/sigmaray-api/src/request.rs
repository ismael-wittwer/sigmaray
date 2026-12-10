use std::collections::BTreeMap;
use std::path::PathBuf;

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};
use sigmaray_core::{Error, Result};
use sigmaray_graph::{Overwrite, Recipe, RunOptions};
use sigmaray_sdk::Value;

use crate::OpRequest;

/// Execution flags accepted next to an op request or recipe by the HTTP and MCP servers.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RunFlags {
    pub overwrite: Overwrite,
    #[serde(rename = "async")]
    pub run_async: bool,
    pub preview_size: Option<u32>,
    pub return_images: bool,
    pub dry_run: bool,
}

const FLAG_KEYS: &[&str] = &["overwrite", "async", "preview_size", "return_images", "dry_run"];

fn split(body: Json) -> Result<(RunFlags, Map<String, Json>)> {
    let Json::Object(mut obj) = body else {
        return Err(Error::params("request body must be a JSON object"));
    };
    let mut flags = Map::new();
    for k in FLAG_KEYS {
        if let Some(v) = obj.remove(*k) {
            flags.insert(k.to_string(), v);
        }
    }
    Ok((serde_json::from_value(Json::Object(flags)).map_err(|e| Error::params(e.to_string()))?, obj))
}

impl RunFlags {
    pub fn options(&self, base_dir: PathBuf) -> RunOptions {
        RunOptions { base_dir, overwrite: self.overwrite, preview_size: self.preview_size, dry_run: self.dry_run, write_outputs: self.preview_size.is_none(), ..Default::default() }
    }
}

pub(crate) fn parse_op_request(op: &str, body: Json) -> Result<(OpRequest, RunFlags)> {
    let (flags, rest) = split(body)?;
    let mut req: OpRequest = serde_json::from_value(Json::Object(rest)).map_err(|e| Error::params(format!("invalid request: {e}")))?;
    if !op.is_empty() {
        req.op = op.to_string();
    }
    if req.op.is_empty() {
        return Err(Error::params("missing 'op'"));
    }
    Ok((req, flags))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecipeBody {
    #[serde(default)]
    recipe: Option<Json>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    base_dir: Option<String>,
    #[serde(default)]
    output_dir: Option<String>,
    #[serde(default)]
    inputs: BTreeMap<String, String>,
}

pub(crate) struct RecipeJob {
    pub recipe: Recipe,
    pub opts: RunOptions,
    pub flags: RunFlags,
}

pub(crate) fn parse_recipe_request(body: Json) -> Result<RecipeJob> {
    let (flags, rest) = split(body)?;
    let b: RecipeBody = serde_json::from_value(Json::Object(rest)).map_err(|e| Error::params(format!("invalid request: {e}")))?;
    let (mut recipe, recipe_dir) = match (b.recipe, &b.path) {
        (Some(Json::String(text)), _) => {
            let json = text.trim_start().starts_with('{');
            (Recipe::parse(&text, json)?, None)
        }
        (Some(obj @ Json::Object(_)), _) => (serde_json::from_value(obj).map_err(|e| Error::input(format!("invalid recipe: {e}")))?, None),
        (Some(_), _) => return Err(Error::params("'recipe' must be an object or TOML/JSON text")),
        (None, Some(p)) => (Recipe::from_path(p)?, PathBuf::from(p).parent().map(|d| d.to_path_buf())),
        (None, None) => return Err(Error::params("provide 'recipe' or 'path'")),
    };
    for (name, path) in b.inputs {
        if !recipe.inputs.contains_key(&name) {
            return Err(Error::params(format!("recipe has no input '{name}'; inputs: {:?}", recipe.inputs.keys().collect::<Vec<_>>())));
        }
        recipe.inputs.insert(name, sigmaray_graph::InputSpec::Path(path));
    }
    let base_dir = b.base_dir.map(PathBuf::from).or(recipe_dir).unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let mut opts = flags.options(base_dir);
    opts.output_dir = b.output_dir.map(PathBuf::from);
    Ok(RecipeJob { recipe, opts, flags })
}

/// Base64 PNG thumbnails of every image value, keyed `node.port`.
pub(crate) fn thumbnails(values: &BTreeMap<String, Value>, max_side: u32) -> Json {
    let mut out = Map::new();
    for (k, v) in values {
        if let Value::Image(img) = v
            && let Ok(png) = sigmaray_io::encode_png_preview(img, max_side)
        {
            out.insert(k.clone(), json!(base64::engine::general_purpose::STANDARD.encode(png)));
        }
    }
    Json::Object(out)
}
