//! A Sigmaray generator compiled to a WebAssembly component (no filesystem or network access).
wit_bindgen::generate!({ world: "generator-plugin", path: "wit" });

use sigmaray::plugin::host;
use sigmaray::plugin::types::{Image, Value};

struct Plugin;

const ID: &str = "examples.posterize";

impl Guest for Plugin {
    fn describe() -> String {
        serde_json::json!({
            "api_version": 1,
            "generators": [{
                "descriptor": {
                    "id": ID, "version": 1, "name": "Posterize", "category": "utility",
                    "description": "Reduces each channel to a number of levels.",
                    "inputs": [{ "name": "image", "type": "image", "required": true }],
                    "outputs": [{ "name": "image", "type": "image" }],
                    "preserves_tiling": true,
                    "examples": [{ "description": "Four levels", "cli": format!("sigmaray {ID} in.png --levels 4 -o out/") }]
                },
                "params_schema": {
                    "type": "object", "additionalProperties": false,
                    "properties": { "levels": { "type": "integer", "minimum": 2, "maximum": 64, "default": 4, "description": "Levels per channel" } }
                }
            }]
        })
        .to_string()
    }

    fn run(id: String, inputs: Vec<Port>, params: String, _options: RunOptions) -> Result<Vec<Port>, String> {
        if id.split('@').next() != Some(ID) {
            return Err(format!("unknown generator '{id}'"));
        }
        let params: serde_json::Value = serde_json::from_str(&params).map_err(|e| e.to_string())?;
        if let Some(obj) = params.as_object() {
            if let Some(k) = obj.keys().find(|k| k.as_str() != "levels") {
                return Err(serde_json::json!({ "code": "invalid_params", "message": format!("unknown param '{k}'") }).to_string());
            }
        }
        let levels = params.get("levels").and_then(|v| v.as_u64()).unwrap_or(4).clamp(2, 64) as f32 - 1.0;
        let Some(Port { value: Value::Image(img), .. }) = inputs.into_iter().find(|p| p.name == "image") else {
            return Err(serde_json::json!({ "code": "invalid_input", "message": "missing input 'image'" }).to_string());
        };
        host::progress(0.5, "posterizing");
        if host::is_cancelled() {
            return Err(serde_json::json!({ "code": "cancelled", "message": "cancelled" }).to_string());
        }
        let alpha = if img.channels == 4 { Some(3) } else { None };
        let data = img
            .data
            .iter()
            .enumerate()
            .map(|(i, v)| if Some(i % img.channels as usize) == alpha { *v } else { (v * levels).round() / levels })
            .collect();
        Ok(vec![Port { name: "image".into(), value: Value::Image(Image { data, ..img }) }])
    }
}

export!(Plugin);
