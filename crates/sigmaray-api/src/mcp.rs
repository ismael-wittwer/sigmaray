//! Model Context Protocol server over stdio (`sigmaray mcp`): newline-delimited JSON-RPC 2.0.
//!
//! Every registered op becomes a tool (`normal.from_height` -> `normal_from_height`) whose input
//! schema is generated from the op's params schema, plus meta tools for recipes, jobs and models.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};
use sigmaray_core::{Error, Result};
use sigmaray_graph::Event;
use sigmaray_sdk::CancelToken;

use crate::openapi::{inline_refs, op_request_schema};
use crate::request::{parse_op_request, parse_recipe_request, thumbnails};
use crate::summary::{error_json, summarize};
use crate::{Engine, ops_markdown};

const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Sigmaray generates PBR texture maps (height, normal, AO, roughness, metallic, displacement, packed ORM), \
makes textures seamless and bakes high-to-low-poly meshes. Each op is a tool taking `inputs` (port -> file path), `params` and \
optionally `output_dir`. Results list the written files. Call `describe_op` for an op's full schema, or `run_recipe` to run a \
multi-step node graph in one call. Paths are resolved relative to the server's working directory; prefer absolute paths.";

type Out = Arc<Mutex<Box<dyn Write + Send>>>;

fn send(out: &Out, msg: &Value) {
    let mut w = out.lock();
    let _ = writeln!(w, "{msg}");
    let _ = w.flush();
}

fn tool_name(op_id: &str) -> String {
    op_id.replace('.', "_")
}

struct Server {
    engine: Arc<Engine>,
    out: Out,
    running: Mutex<HashMap<String, CancelToken>>,
}

/// Serve MCP on stdin/stdout until stdin closes.
pub fn serve_stdio(engine: Arc<Engine>) -> std::io::Result<()> {
    serve(engine, std::io::stdin().lock(), Box::new(std::io::stdout()))
}

pub fn serve(engine: Arc<Engine>, reader: impl BufRead, writer: Box<dyn Write + Send>) -> std::io::Result<()> {
    let server = Arc::new(Server { engine, out: Arc::new(Mutex::new(writer)), running: Mutex::new(HashMap::new()) });
    std::thread::scope(|scope| {
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let msg: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(e) => {
                    send(&server.out, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {e}") } }));
                    continue;
                }
            };
            let id = msg.get("id").cloned();
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("").to_string();
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            match id {
                None => server.notification(&method, &params),
                // Tool calls can be slow: run them concurrently so pings and cancellations are still served.
                Some(id) if method == "tools/call" => {
                    let server = server.clone();
                    scope.spawn(move || server.respond(id, &method, params));
                }
                Some(id) => server.respond(id, &method, params),
            }
        }
        Ok(())
    })
}

impl Server {
    fn notification(&self, method: &str, params: &Value) {
        if method == "notifications/cancelled"
            && let Some(id) = params.get("requestId")
            && let Some(token) = self.running.lock().get(&id.to_string())
        {
            token.cancel();
        }
    }

    fn respond(&self, id: Value, method: &str, params: Value) {
        let result = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.tools() })),
            "tools/call" => Ok(self.call_tool(&id, &params)),
            "resources/list" => Ok(json!({ "resources": self.resources() })),
            "resources/templates/list" => Ok(json!({ "resourceTemplates": [
                { "uriTemplate": "sigmaray://ops/{id}", "name": "Op description", "mimeType": "application/json" }
            ] })),
            "resources/read" => self.read_resource(&params),
            "prompts/list" => Ok(json!({ "prompts": [] })),
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        let msg = match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        };
        send(&self.out, &msg);
    }

    fn initialize(&self, params: &Value) -> Value {
        let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL_VERSIONS[0]);
        let version = PROTOCOL_VERSIONS.iter().find(|v| **v == requested).copied().unwrap_or(PROTOCOL_VERSIONS[0]);
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": false }, "resources": {}, "prompts": {} },
            "serverInfo": { "name": "sigmaray", "title": "Sigmaray PBR toolkit", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        })
    }

    fn tools(&self) -> Vec<Value> {
        let flags = json!({
            "overwrite": { "enum": ["error", "replace", "skip"], "default": "error" },
            "preview_size": { "type": "integer", "description": "Fast preview at this size; nothing is written" },
            "return_images": { "type": "boolean", "default": false, "description": "Attach PNG thumbnails of outputs" },
            "async": { "type": "boolean", "default": false, "description": "Return a job id immediately; poll with job_status" },
        });
        let mut tools = vec![
            json!({ "name": "list_ops", "title": "List ops", "description": "List every available op (generator) with its ports.",
                "inputSchema": { "type": "object", "properties": { "category": { "type": "string" } } },
                "annotations": { "readOnlyHint": true } }),
            json!({ "name": "describe_op", "title": "Describe op", "description": "Full description of one op: ports, params JSON Schema, defaults and examples.",
                "inputSchema": { "type": "object", "required": ["id"], "properties": { "id": { "type": "string", "description": "Op id or alias" } } },
                "annotations": { "readOnlyHint": true } }),
            json!({ "name": "run_recipe", "title": "Run recipe", "description": "Run a recipe (node graph of ops) given inline as an object or TOML/JSON text, or by file path. Call `recipe_schema` for the format.",
                "inputSchema": { "type": "object", "properties": {
                    "recipe": { "description": "Recipe object or TOML/JSON text" }, "path": { "type": "string" },
                    "base_dir": { "type": "string" }, "output_dir": { "type": "string" },
                    "inputs": { "type": "object", "additionalProperties": { "type": "string" } },
                    "overwrite": flags["overwrite"], "preview_size": flags["preview_size"], "return_images": flags["return_images"], "async": flags["async"], "dry_run": { "type": "boolean" } } } }),
            json!({ "name": "recipe_schema", "title": "Recipe schema", "description": "JSON Schema of the recipe format with an example.",
                "inputSchema": { "type": "object", "properties": {} }, "annotations": { "readOnlyHint": true } }),
            json!({ "name": "job_status", "title": "Job status", "description": "Status, progress and result of an async job. Set `wait` to block until it finishes.",
                "inputSchema": { "type": "object", "required": ["job"], "properties": { "job": { "type": "string" }, "wait": { "type": "boolean" } } },
                "annotations": { "readOnlyHint": true } }),
            json!({ "name": "cancel_job", "title": "Cancel job", "description": "Cancel a running async job.",
                "inputSchema": { "type": "object", "required": ["job"], "properties": { "job": { "type": "string" } } } }),
            json!({ "name": "list_models", "title": "List AI models", "description": "Local AI models (depth estimation, inpainting, upscaling), their licenses and install state, plus BYOK providers.",
                "inputSchema": { "type": "object", "properties": {} }, "annotations": { "readOnlyHint": true } }),
        ];
        for g in self.engine.registry().list() {
            let d = g.descriptor();
            let schema = op_request_schema(g.as_ref());
            let mut desc = format!("{} ({}). {}", d.name, d.id, d.description);
            if let Some(ex) = d.examples.first() {
                desc.push_str(&format!(" CLI equivalent: `{}`", ex.cli));
            }
            tools.push(json!({
                "name": tool_name(&d.id),
                "title": d.name,
                "description": desc,
                "inputSchema": schema,
                "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": d.deterministic, "openWorldHint": d.capabilities.contains(&sigmaray_sdk::Capability::Network) },
            }));
        }
        tools
    }

    fn call_tool(&self, id: &Value, params: &Value) -> Value {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
        let progress_token = params.get("_meta").and_then(|m| m.get("progressToken")).cloned();
        let cancel = CancelToken::new();
        self.running.lock().insert(id.to_string(), cancel.clone());
        let result = self.dispatch(name, args, progress_token, cancel);
        self.running.lock().remove(&id.to_string());
        match result {
            Ok((value, images)) => {
                let mut content = vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_default() })];
                content.extend(images);
                let structured = if value.is_object() { value } else { json!({ "result": value }) };
                json!({ "content": content, "structuredContent": structured, "isError": false })
            }
            Err(e) => {
                let v = error_json(&e);
                json!({ "content": [{ "type": "text", "text": v.to_string() }], "structuredContent": v, "isError": true })
            }
        }
    }

    fn events(&self, token: Option<Value>) -> Option<sigmaray_graph::EventSink> {
        let token = token?;
        let out = self.out.clone();
        let state = Arc::new(Mutex::new((0usize, 0usize)));
        Some(Arc::new(move |e: Event| {
            let mut s = state.lock();
            let message = match &e {
                Event::JobStarted { nodes, .. } => {
                    s.1 = *nodes;
                    format!("starting {nodes} node(s)")
                }
                Event::NodeFinished { node, .. } => {
                    s.0 += 1;
                    format!("{node} done")
                }
                Event::NodeStarted { node, op } => format!("{node}: {op}"),
                Event::NodeProgress { node, message, .. } => format!("{node}: {message}"),
                Event::OutputWritten { path, .. } => format!("wrote {path}"),
                _ => return,
            };
            send(
                &out,
                &json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": {
                "progressToken": token, "progress": s.0, "total": s.1.max(1), "message": message } }),
            );
        }))
    }

    fn dispatch(&self, name: &str, args: Value, progress: Option<Value>, cancel: CancelToken) -> Result<(Value, Vec<Value>)> {
        let engine = &self.engine;
        let arg = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
        let cwd = std::env::current_dir().unwrap_or_default();
        match name {
            "list_ops" => {
                let cat = arg("category");
                let ops: Vec<Value> = engine.list_ops().into_iter().filter(|o| cat.as_deref().is_none_or(|c| o["category"] == c)).collect();
                Ok((json!({ "ops": ops }), vec![]))
            }
            "describe_op" => {
                let id = arg("id").ok_or_else(|| Error::params("missing 'id'"))?;
                let id = self.op_for_tool(&id).unwrap_or(id);
                Ok((engine.describe_op(&id)?, vec![]))
            }
            "recipe_schema" => Ok((json!({ "schema": inline_refs(&sigmaray_graph::Recipe::json_schema()), "example": EXAMPLE_RECIPE }), vec![])),
            "run_recipe" => {
                let job = parse_recipe_request(args)?;
                if job.flags.dry_run {
                    return Ok((json!({ "ok": true, "plan": engine.plan(&job.recipe)?.to_json() }), vec![]));
                }
                if job.flags.run_async {
                    engine.plan(&job.recipe)?;
                    let id = engine.submit_recipe(job.recipe, job.opts);
                    return Ok((json!({ "ok": true, "job": id, "status": "running" }), vec![]));
                }
                let res = engine.run_recipe(&job.recipe, &job.opts, self.events(progress), Some(cancel))?;
                let images = if job.flags.return_images || job.flags.preview_size.is_some() { image_content(&res.values, job.flags.preview_size.unwrap_or(256)) } else { vec![] };
                Ok((summarize("mcp", &res), images))
            }
            "job_status" => {
                let job = arg("job").ok_or_else(|| Error::params("missing 'job'"))?;
                let wait = args.get("wait").and_then(Value::as_bool).unwrap_or(false);
                let info = if wait { engine.wait_job(&job, Some(std::time::Duration::from_secs(600))) } else { engine.job(&job) };
                let info = info.ok_or_else(|| Error::NotFound(format!("job '{job}'")))?;
                Ok((serde_json::to_value(info)?, vec![]))
            }
            "cancel_job" => {
                let job = arg("job").ok_or_else(|| Error::params("missing 'job'"))?;
                if !engine.cancel_job(&job) {
                    return Err(Error::NotFound(format!("job '{job}'")));
                }
                Ok((json!({ "ok": true, "job": job, "cancel_requested": true }), vec![]))
            }
            "list_models" => {
                let s = engine.services();
                Ok((json!({ "execution_provider": s.models().execution_provider(), "models": s.models().list_models(), "providers": s.providers().list_providers() }), vec![]))
            }
            other => {
                let op = self.op_for_tool(other).ok_or_else(|| Error::NotFound(format!("unknown tool '{other}'")))?;
                let (req, flags) = parse_op_request(&op, args)?;
                let opts = flags.options(cwd);
                if flags.dry_run {
                    let (recipe, _) = engine.op_job(&req, opts)?;
                    return Ok((json!({ "ok": true, "plan": engine.plan(&recipe)?.to_json() }), vec![]));
                }
                if flags.run_async {
                    let id = engine.submit_op(&req, opts)?;
                    return Ok((json!({ "ok": true, "job": id, "status": "running" }), vec![]));
                }
                let res = engine.run_op(&req, opts, self.events(progress), Some(cancel))?;
                let images = if flags.return_images || flags.preview_size.is_some() { image_content(&res.values, flags.preview_size.unwrap_or(256)) } else { vec![] };
                Ok((summarize("mcp", &res), images))
            }
        }
    }

    fn op_for_tool(&self, name: &str) -> Option<String> {
        let reg = self.engine.registry();
        if reg.get(name).is_some() {
            return Some(name.to_string());
        }
        reg.list().iter().map(|g| g.descriptor().id.clone()).find(|id| tool_name(id) == name)
    }

    fn resources(&self) -> Vec<Value> {
        let mut r = vec![
            json!({ "uri": "sigmaray://manifest", "name": "manifest", "title": "Sigmaray manifest", "description": "Ops with schemas, map kinds, exit codes and the recipe schema", "mimeType": "application/json" }),
            json!({ "uri": "sigmaray://docs/ops.md", "name": "ops.md", "title": "Op reference", "mimeType": "text/markdown" }),
            json!({ "uri": "sigmaray://recipe-schema", "name": "recipe-schema", "title": "Recipe JSON Schema", "mimeType": "application/json" }),
            json!({ "uri": "sigmaray://openapi.json", "name": "openapi", "title": "HTTP API (OpenAPI 3.1)", "mimeType": "application/json" }),
        ];
        for g in self.engine.registry().list() {
            let d = g.descriptor();
            r.push(json!({ "uri": format!("sigmaray://ops/{}", d.id), "name": d.id, "title": d.name, "mimeType": "application/json" }));
        }
        r
    }

    fn read_resource(&self, params: &Value) -> std::result::Result<Value, (i64, String)> {
        let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
        let (mime, text) = match uri {
            "sigmaray://manifest" => ("application/json", serde_json::to_string_pretty(&self.engine.manifest()).unwrap_or_default()),
            "sigmaray://docs/ops.md" => ("text/markdown", ops_markdown(&self.engine.registry())),
            "sigmaray://recipe-schema" => ("application/json", serde_json::to_string_pretty(&sigmaray_graph::Recipe::json_schema()).unwrap_or_default()),
            "sigmaray://openapi.json" => ("application/json", serde_json::to_string_pretty(&crate::openapi(&self.engine)).unwrap_or_default()),
            u => match u.strip_prefix("sigmaray://ops/").map(|id| self.engine.describe_op(id)) {
                Some(Ok(v)) => ("application/json", serde_json::to_string_pretty(&v).unwrap_or_default()),
                _ => return Err((-32002, format!("resource not found: {u}"))),
            },
        };
        Ok(json!({ "contents": [{ "uri": uri, "mimeType": mime, "text": text }] }))
    }
}

fn image_content(values: &std::collections::BTreeMap<String, sigmaray_sdk::Value>, size: u32) -> Vec<Value> {
    let thumbs = thumbnails(values, size);
    thumbs.as_object().map(|o| o.values().map(|data| json!({ "type": "image", "data": data, "mimeType": "image/png" })).collect()).unwrap_or_default()
}

const EXAMPLE_RECIPE: &str = r#"name = "brick"

[inputs]
color = "brick_color.png"

[[nodes]]
id = "height"
op = "height.from_color"
inputs = { image = "color" }

[[nodes]]
id = "normal"
op = "normal.from_height"
inputs = { height = "height" }
params = { strength = 2.0, format = "directx" }

[[nodes]]
id = "ao"
op = "ao.from_height"
inputs = { height = "height" }

[[outputs]]
from = "normal"
path = "out/{name}_normal.png"

[[outputs]]
from = "ao"
path = "out/{name}_ao.png"
"#;
