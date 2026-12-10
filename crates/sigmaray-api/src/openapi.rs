use serde_json::{Map, Value as Json, json};
use sigmaray_graph::Recipe;
use sigmaray_sdk::{Generator, PortType};

use crate::Engine;

/// Replace `#/$defs/...` references with their definitions so a schema can be embedded anywhere.
pub fn inline_refs(schema: &Json) -> Json {
    fn walk(node: &Json, defs: &Map<String, Json>, depth: usize) -> Json {
        if depth > 32 {
            return json!({});
        }
        match node {
            Json::Object(o) => {
                if let Some(name) = o.get("$ref").and_then(Json::as_str).and_then(|r| r.strip_prefix("#/$defs/")) {
                    let mut base = defs.get(name).map(|d| walk(d, defs, depth + 1)).unwrap_or_else(|| json!({}));
                    if let Some(b) = base.as_object_mut() {
                        for (k, v) in o.iter().filter(|(k, _)| k.as_str() != "$ref") {
                            b.insert(k.clone(), walk(v, defs, depth + 1));
                        }
                    }
                    return base;
                }
                Json::Object(o.iter().filter(|(k, _)| k.as_str() != "$defs" && k.as_str() != "$schema").map(|(k, v)| (k.clone(), walk(v, defs, depth + 1))).collect())
            }
            Json::Array(a) => Json::Array(a.iter().map(|v| walk(v, defs, depth + 1)).collect()),
            other => other.clone(),
        }
    }
    let defs = schema.get("$defs").and_then(Json::as_object).cloned().unwrap_or_default();
    walk(schema, &defs, 0)
}

pub(crate) fn op_request_schema(g: &dyn Generator) -> Json {
    let d = g.descriptor();
    let mut inputs = Map::new();
    let mut required = vec![];
    for p in &d.inputs {
        let desc = match p.ty {
            PortType::Image => format!("Image file path{}", p.kind.map(|k| format!(" ({})", k.as_str())).unwrap_or_default()),
            PortType::Mesh => "Mesh file path (obj, gltf, glb, ply, fbx)".to_string(),
            _ => format!("{:?} value", p.ty),
        };
        let desc = if p.description.is_empty() { desc } else { format!("{desc}. {}", p.description) };
        inputs.insert(p.name.clone(), json!({ "type": "string", "description": desc }));
        if p.required {
            required.push(p.name.clone());
        }
    }
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": if required.is_empty() { json!([]) } else { json!(["inputs"]) },
        "properties": {
            "inputs": { "type": "object", "properties": inputs, "required": required, "additionalProperties": false },
            "params": inline_refs(&g.params_schema()),
            "output_dir": { "type": "string", "description": "Directory for written files (default: next to the first input)" },
            "outputs": { "type": "array", "items": { "enum": d.outputs.iter().map(|o| &o.name).collect::<Vec<_>>() }, "description": "Output ports to write (default: all image outputs)" },
            "template": { "type": "string", "description": "File name template with {name}, {port}, {kind}, {ext}" },
            "format": { "type": "string", "description": "File extension override: png, jpg, tif, exr, tga, webp, dds" },
            "bit_depth": { "enum": ["8", "16", "32"] },
            "name": { "type": "string" },
            "seed": { "type": "integer", "minimum": 0 },
            "dry_run": { "type": "boolean", "default": false, "description": "Validate and plan only" },
            "overwrite": { "enum": ["error", "replace", "skip"], "default": "error" },
            "async": { "type": "boolean", "default": false, "description": "Return a job id immediately instead of waiting" },
            "preview_size": { "type": "integer", "description": "Fast preview at this size; nothing is written" },
            "return_images": { "type": "boolean", "default": false, "description": "Include base64 PNG thumbnails of outputs" },
        }
    })
}

fn json_response(desc: &str, schema: Json) -> Json {
    json!({ "description": desc, "content": { "application/json": { "schema": schema } } })
}

/// OpenAPI 3.1 document generated from the live registry: one typed `run` path per op.
pub fn openapi(engine: &Engine) -> Json {
    let registry = engine.registry();
    let mut paths = Map::new();
    let err = json!({ "$ref": "#/components/schemas/Error" });
    let errors = |p: &mut Map<String, Json>| {
        for (code, d) in [
            ("400", "Invalid params or input"),
            ("401", "Missing or wrong bearer token"),
            ("404", "Not found"),
            ("409", "Output exists"),
            ("500", "Op failed"),
            ("503", "Model, plugin or provider unavailable"),
        ] {
            p.insert(code.into(), json_response(d, err.clone()));
        }
    };

    let simple = |summary: &str, op_id: &str, tag: &str| json!({ "get": { "summary": summary, "operationId": op_id, "tags": [tag], "responses": { "200": json_response("OK", json!({})) } } });
    paths.insert("/v1/health".into(), simple("Health check and device info", "health", "meta"));
    paths.insert("/v1/manifest".into(), simple("Everything an agent needs: ops with schemas, map kinds, exit codes, recipe schema", "manifest", "meta"));
    paths.insert("/v1/ops".into(), simple("List ops", "listOps", "ops"));
    paths.insert("/v1/models".into(), simple("List local AI models and install state", "listModels", "ai"));
    paths.insert("/v1/providers".into(), simple("List BYOK providers and whether a key is configured", "listProviders", "ai"));
    paths.insert("/v1/jobs".into(), simple("List recent jobs", "listJobs", "jobs"));
    paths.insert(
        "/v1/ops/{id}".into(),
        json!({ "get": { "summary": "Describe an op: ports, params JSON Schema, defaults, examples", "operationId": "describeOp", "tags": ["ops"],
            "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "string" } }],
            "responses": { "200": json_response("Op description", json!({})), "404": json_response("Unknown op", err.clone()) } } }),
    );

    for g in registry.list() {
        let d = g.descriptor();
        let mut responses = Map::new();
        responses.insert("200".into(), json_response("Run summary (or `{job}` when async)", json!({ "$ref": "#/components/schemas/RunSummary" })));
        errors(&mut responses);
        let mut description = d.description.clone();
        for ex in &d.examples {
            description.push_str(&format!("\n\nExample ({}): `{}`", ex.description, ex.cli));
        }
        paths.insert(
            format!("/v1/ops/{}/run", d.id),
            json!({ "post": {
                "summary": d.name,
                "description": description,
                "operationId": format!("run_{}", d.id.replace('.', "_")),
                "tags": [d.category.as_str()],
                "requestBody": { "required": true, "content": { "application/json": { "schema": op_request_schema(g.as_ref()) } } },
                "responses": responses,
            } }),
        );
    }

    let mut recipe_responses = Map::new();
    recipe_responses.insert("200".into(), json_response("Run summary (or `{job}` when async)", json!({ "$ref": "#/components/schemas/RunSummary" })));
    errors(&mut recipe_responses);
    paths.insert(
        "/v1/recipes/run".into(),
        json!({ "post": { "summary": "Run a recipe (node graph)", "operationId": "runRecipe", "tags": ["recipes"],
            "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/RecipeRun" } } } },
            "responses": recipe_responses } }),
    );
    paths.insert(
        "/v1/recipes/validate".into(),
        json!({ "post": { "summary": "Validate a recipe and return its execution plan", "operationId": "validateRecipe", "tags": ["recipes"],
            "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/RecipeRun" } } } },
            "responses": { "200": json_response("Plan", json!({})), "400": json_response("Invalid recipe", err.clone()) } } }),
    );
    let job_param = json!([{ "name": "id", "in": "path", "required": true, "schema": { "type": "string" } }]);
    paths.insert(
        "/v1/jobs/{id}".into(),
        json!({
            "get": { "summary": "Job status, progress and result", "operationId": "getJob", "tags": ["jobs"], "parameters": job_param,
                "responses": { "200": json_response("Job", json!({ "$ref": "#/components/schemas/Job" })), "404": json_response("Unknown job", err.clone()) } },
            "delete": { "summary": "Cancel a job", "operationId": "cancelJob", "tags": ["jobs"], "parameters": job_param,
                "responses": { "200": json_response("Cancellation requested", json!({})), "404": json_response("Unknown job", err.clone()) } },
        }),
    );
    paths.insert(
        "/v1/jobs/{id}/events".into(),
        json!({ "get": { "summary": "Server-sent event stream of job progress (replays past events)", "operationId": "jobEvents", "tags": ["jobs"], "parameters": job_param,
            "responses": { "200": { "description": "SSE stream; each `data:` line is an Event", "content": { "text/event-stream": { "schema": { "$ref": "#/components/schemas/Event" } } } } } } }),
    );
    paths.insert(
        "/v1/jobs/{id}/preview/{key}".into(),
        json!({ "get": { "summary": "PNG preview of an in-memory job output (`node.port`)", "operationId": "jobPreview", "tags": ["jobs"],
            "parameters": [
                { "name": "id", "in": "path", "required": true, "schema": { "type": "string" } },
                { "name": "key", "in": "path", "required": true, "schema": { "type": "string" } },
                { "name": "size", "in": "query", "schema": { "type": "integer", "default": 512 } }
            ],
            "responses": { "200": { "description": "PNG", "content": { "image/png": {} } }, "404": json_response("Unknown job or output", err.clone()) } } }),
    );

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Sigmaray API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "PBR map generation, seamless textures and baking. Every op is also available via the `sigmaray` CLI and the MCP server.",
            "license": { "name": "MIT OR Apache-2.0" },
        },
        "servers": [{ "url": "http://127.0.0.1:7878" }],
        "security": [{ "bearer": [] }],
        "paths": paths,
        "components": {
            "securitySchemes": { "bearer": { "type": "http", "scheme": "bearer" } },
            "schemas": {
                "Error": { "type": "object", "properties": { "ok": { "const": false }, "error": { "type": "object", "properties": {
                    "code": { "enum": ["invalid_input", "invalid_params", "not_found", "output_exists", "cancelled", "unavailable", "provider_error", "gpu_error", "io_error", "error"] },
                    "message": { "type": "string" }, "exit_code": { "type": "integer" } } } } },
                "RunSummary": { "type": "object", "properties": {
                    "ok": { "type": "boolean" }, "job": { "type": "string" }, "duration_ms": { "type": "integer" },
                    "outputs": { "type": "array", "items": { "type": "object" } }, "nodes": { "type": "array", "items": { "type": "object" } },
                    "values": { "type": "object" }, "images": { "type": "object", "additionalProperties": { "type": "string", "contentEncoding": "base64", "contentMediaType": "image/png" } } } },
                "Job": { "type": "object", "properties": {
                    "id": { "type": "string" }, "status": { "enum": ["running", "succeeded", "failed", "cancelled"] }, "progress": { "type": "number" },
                    "result": { "$ref": "#/components/schemas/RunSummary" }, "error": { "type": "object" } } },
                "Event": { "type": "object", "required": ["event"], "properties": { "event": { "enum": ["job_started", "node_started", "node_progress", "node_finished", "node_failed", "output_written", "job_finished", "log"] } } },
                "Recipe": inline_refs(&Recipe::json_schema()),
                "RecipeRun": { "type": "object", "additionalProperties": false, "properties": {
                    "recipe": { "description": "Recipe object, or TOML/JSON text", "oneOf": [{ "$ref": "#/components/schemas/Recipe" }, { "type": "string" }] },
                    "path": { "type": "string", "description": "Path to a recipe file on the server (alternative to `recipe`)" },
                    "base_dir": { "type": "string" }, "output_dir": { "type": "string" },
                    "inputs": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Override recipe inputs with file paths" },
                    "overwrite": { "enum": ["error", "replace", "skip"] }, "preview_size": { "type": "integer" },
                    "async": { "type": "boolean" }, "return_images": { "type": "boolean" } } },
            }
        }
    })
}
