//! Params schema helpers.
//!
//! UI hints live under the `x-ui` key of a property and are read by the GUI inspector:
//! `{"widget": "slider" | "color" | "curve" | "select" | "toggle" | "text", "step": 0.01, "group": "Detail"}`.
//! Without hints, the GUI infers widgets from the JSON type, `enum` and `minimum`/`maximum`.
//!
//! In Rust, add hints with `#[schemars(extend("x-ui" = {"widget": "curve"}))]`.

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value as Json};
use sigmaray_core::{Error, Result};

pub fn schema_for<T: JsonSchema>() -> Json {
    let settings = schemars::generate::SchemaSettings::draft2020_12();
    let generator = settings.into_generator();
    let schema = generator.into_root_schema_for::<T>();
    tidy_floats(serde_json::to_value(schema).unwrap_or_else(|_| Json::Object(Map::new())))
}

/// Rewrite numbers that came from `f32` fields with their shortest form (`0.15`, not
/// `0.15000000596046448`), so schemas, defaults and help text read the way they were written.
pub fn tidy_floats(v: Json) -> Json {
    match v {
        Json::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or_default();
            let short = f as f32;
            if f.is_finite() && short as f64 == f {
                format!("{short}").parse::<f64>().ok().and_then(serde_json::Number::from_f64).map(Json::Number).unwrap_or(Json::Number(n))
            } else {
                Json::Number(n)
            }
        }
        Json::Array(a) => Json::Array(a.into_iter().map(tidy_floats).collect()),
        Json::Object(o) => Json::Object(o.into_iter().map(|(k, v)| (k, tidy_floats(v))).collect()),
        other => other,
    }
}

/// Names of the top-level properties declared by a schema.
pub fn property_names(schema: &Json) -> Vec<String> {
    schema.get("properties").and_then(Json::as_object).map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

/// Parse params, rejecting unknown keys with a helpful message.
pub fn parse_params<T: DeserializeOwned>(generator_id: &str, schema: &Json, params: Json) -> Result<T> {
    let params = match params {
        Json::Null => Json::Object(Map::new()),
        p @ Json::Object(_) => p,
        other => return Err(Error::params(format!("{generator_id}: params must be an object, got {other}"))),
    };
    let known = property_names(schema);
    if let Some(obj) = params.as_object() {
        let unknown: Vec<&String> = obj.keys().filter(|k| !known.contains(k)).collect();
        if !unknown.is_empty() {
            return Err(Error::params(format!("{generator_id}: unknown param(s) {unknown:?}; valid params are {known:?}")));
        }
    }
    serde_json::from_value(params).map_err(|e| Error::params(format!("{generator_id}: {e}")))
}

/// Build a params object from the `default` values declared in a schema.
pub fn defaults_from_schema(schema: &Json) -> Json {
    let mut out = Map::new();
    if let Some(props) = schema.get("properties").and_then(Json::as_object) {
        for (k, v) in props {
            if let Some(d) = v.get("default") {
                out.insert(k.clone(), d.clone());
            }
        }
    }
    Json::Object(out)
}

/// Resolve a `$ref` inside a schema (only local `#/$defs/...` references).
pub fn resolve<'a>(root: &'a Json, node: &'a Json) -> &'a Json {
    if let Some(r) = node.get("$ref").and_then(Json::as_str)
        && let Some(name) = r.strip_prefix("#/$defs/")
        && let Some(def) = root.get("$defs").and_then(|d| d.get(name))
    {
        return def;
    }
    node
}

/// Coerce a CLI string (`key=value`) to the JSON type declared for `key` in the schema.
pub fn coerce_cli_value(schema: &Json, key: &str, raw: &str) -> Result<Json> {
    let prop = schema.get("properties").and_then(|p| p.get(key)).ok_or_else(|| Error::params(format!("unknown param '{key}'; valid params are {:?}", property_names(schema))))?;
    let prop = resolve(schema, prop);
    if json_type(schema, prop).as_deref() == Some("array") && !raw.trim_start().starts_with('[') {
        let items = prop.get("items").cloned().unwrap_or(Json::Null);
        let values = raw.split(',').map(str::trim).filter(|s| !s.is_empty()).map(|s| coerce_scalar(schema, &items, key, s)).collect::<Result<Vec<_>>>()?;
        return Ok(Json::Array(values));
    }
    coerce_scalar(schema, prop, key, raw)
}

fn coerce_scalar(schema: &Json, prop: &Json, key: &str, raw: &str) -> Result<Json> {
    let ty = json_type(schema, prop);
    let v = match ty.as_deref() {
        Some("number") => raw.parse::<f64>().map(Json::from).map_err(|_| Error::params(format!("'{key}' expects a number")))?,
        Some("integer") => raw.parse::<i64>().map(Json::from).map_err(|_| Error::params(format!("'{key}' expects an integer")))?,
        Some("boolean") => match raw {
            "true" | "1" | "yes" | "on" => Json::Bool(true),
            "false" | "0" | "no" | "off" => Json::Bool(false),
            _ => return Err(Error::params(format!("'{key}' expects true/false"))),
        },
        Some("string") => Json::String(raw.to_string()),
        _ => serde_json::from_str(raw).unwrap_or_else(|_| Json::String(raw.to_string())),
    };
    Ok(v)
}

/// Primary JSON type of a property ("number", "string", ...), following refs and enums.
pub fn json_type(root: &Json, prop: &Json) -> Option<String> {
    let prop = resolve(root, prop);
    match prop.get("type") {
        Some(Json::String(s)) => Some(s.clone()),
        Some(Json::Array(a)) => a.iter().filter_map(Json::as_str).find(|t| *t != "null").map(str::to_string),
        _ => {
            if prop.get("enum").is_some() || prop.get("oneOf").is_some() {
                Some("string".into())
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tidy_floats;
    use serde_json::json;

    #[test]
    fn f32_noise_is_removed() {
        let v = serde_json::to_value(0.15f32).unwrap();
        assert_eq!(tidy_floats(json!({ "a": [v, 2, 0.1] })), json!({ "a": [0.15, 2, 0.1] }));
    }
}
