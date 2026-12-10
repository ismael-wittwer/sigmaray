use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use sigmaray_core::imgproc::fit_within;
use sigmaray_core::{Error, Image, MapKind, Result, Wrap};
use sigmaray_sdk::{CancelToken, Generator, PortType, Ports, Registry, RunContext, Value, schema};

use crate::output::{Overwrite, WrittenFile, output_path, write_image_output};
use crate::recipe::{Recipe, SourceRef};
use crate::{Cache, Event, EventSink};

const MESH_EXTENSIONS: &[&str] = &["obj", "gltf", "glb", "ply", "fbx"];

#[derive(Clone)]
pub struct RunOptions {
    /// Directory relative input paths are resolved against.
    pub base_dir: PathBuf,
    /// Directory relative output paths are resolved against (defaults to `base_dir`).
    pub output_dir: Option<PathBuf>,
    pub overwrite: Overwrite,
    /// Run as a fast preview with inputs downscaled to this size (outputs are not written).
    pub preview_size: Option<u32>,
    /// Validate and plan only.
    pub dry_run: bool,
    pub write_outputs: bool,
    /// In-memory values for recipe inputs (override file paths).
    pub provided_inputs: BTreeMap<String, Value>,
    pub job_id: String,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            base_dir: PathBuf::from("."),
            output_dir: None,
            overwrite: Overwrite::Error,
            preview_size: None,
            dry_run: false,
            write_outputs: true,
            provided_inputs: BTreeMap::new(),
            job_id: "job".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeReport {
    pub id: String,
    pub op: String,
    pub cached: bool,
    pub duration_ms: u64,
}

pub struct RunResult {
    /// Every node output, keyed `node.port`.
    pub values: BTreeMap<String, Value>,
    pub written: Vec<WrittenFile>,
    pub nodes: Vec<NodeReport>,
    pub duration_ms: u64,
    pub plan: Plan,
}

/// Validated execution plan.
#[derive(Clone)]
pub struct Plan {
    /// Node ids grouped into dependency levels; nodes within a level can run in parallel.
    pub levels: Vec<Vec<String>>,
    generators: HashMap<String, Arc<dyn Generator>>,
    /// node -> port -> source
    sources: HashMap<String, BTreeMap<String, SourceRef>>,
    /// Recipe inputs actually referenced.
    pub used_inputs: Vec<String>,
    /// Map kind implied by the first port consuming each recipe input.
    input_kinds: HashMap<String, MapKind>,
}

impl Plan {
    pub fn generator(&self, node: &str) -> Option<&Arc<dyn Generator>> {
        self.generators.get(node)
    }

    pub fn to_json(&self) -> Json {
        let ops: BTreeMap<&String, String> = self.generators.iter().map(|(k, g)| (k, g.descriptor().versioned_id())).collect();
        serde_json::json!({ "levels": self.levels, "ops": ops, "inputs": self.used_inputs })
    }
}

#[derive(Clone)]
struct Hashed {
    value: Value,
    hash: String,
}

pub struct Executor {
    registry: Arc<Registry>,
    cache: Arc<Cache>,
    ctx_factory: Arc<dyn Fn() -> RunContext + Send + Sync>,
    events: EventSink,
    cancel: CancelToken,
}

impl Executor {
    pub fn new(registry: Arc<Registry>, cache: Arc<Cache>) -> Self {
        Self { registry, cache, ctx_factory: Arc::new(RunContext::new), events: Arc::new(|_| {}), cancel: CancelToken::new() }
    }

    pub fn with_context_factory(mut self, f: Arc<dyn Fn() -> RunContext + Send + Sync>) -> Self {
        self.ctx_factory = f;
        self
    }

    pub fn with_events(mut self, e: EventSink) -> Self {
        self.events = e;
        self
    }

    pub fn with_cancel(mut self, c: CancelToken) -> Self {
        self.cancel = c;
        self
    }

    fn output_port_of(&self, plan_gens: &HashMap<String, Arc<dyn Generator>>, node: &str, port: &Option<String>) -> Result<(String, PortType)> {
        let g = plan_gens.get(node).ok_or_else(|| Error::input(format!("node '{node}' is disabled or unknown")))?;
        let d = g.descriptor();
        match port {
            Some(p) => d
                .output_port(p)
                .map(|o| (o.name.clone(), o.ty))
                .ok_or_else(|| Error::input(format!("node '{node}' ({}) has no output '{p}'; outputs: {:?}", d.id, d.outputs.iter().map(|o| &o.name).collect::<Vec<_>>()))),
            None => d.outputs.first().map(|o| (o.name.clone(), o.ty)).ok_or_else(|| Error::input(format!("node '{node}' has no outputs"))),
        }
    }

    /// Validate a recipe and compute the execution order.
    pub fn plan(&self, recipe: &Recipe) -> Result<Plan> {
        let mut generators = HashMap::new();
        let mut seen = HashSet::new();
        for n in &recipe.nodes {
            if !seen.insert(n.id.as_str()) {
                return Err(Error::input(format!("duplicate node id '{}'", n.id)));
            }
            if recipe.inputs.contains_key(&n.id) {
                return Err(Error::input(format!("node id '{}' clashes with a recipe input", n.id)));
            }
            let g = self.registry.resolve(&n.op)?;
            // Unknown params are a hard error, also in dry runs.
            if let Some(obj) = n.params.as_object() {
                let known = schema::property_names(&g.params_schema());
                let unknown: Vec<&String> = obj.keys().filter(|k| !known.contains(k)).collect();
                if !unknown.is_empty() {
                    return Err(Error::params(format!("node '{}' ({}): unknown param(s) {unknown:?}; valid params are {known:?}", n.id, g.descriptor().id)));
                }
            }
            if n.enabled {
                generators.insert(n.id.clone(), g);
            }
        }

        let mut sources: HashMap<String, BTreeMap<String, SourceRef>> = HashMap::new();
        let mut deps: HashMap<String, HashSet<String>> = HashMap::new();
        let mut used_inputs = std::collections::BTreeSet::new();
        let mut input_kinds = HashMap::new();
        for n in recipe.nodes.iter().filter(|n| n.enabled) {
            let g = &generators[&n.id];
            let d = g.descriptor();
            let mut srcs = BTreeMap::new();
            for (port, src) in &n.inputs {
                let spec = d
                    .input_port(port)
                    .ok_or_else(|| Error::input(format!("node '{}' ({}) has no input '{port}'; inputs: {:?}", n.id, d.id, d.inputs.iter().map(|i| &i.name).collect::<Vec<_>>())))?;
                let s = resolve_bypass(recipe, src, 0)?;
                match &s {
                    SourceRef::Input(name) => {
                        used_inputs.insert(name.clone());
                        if let Some(k) = spec.kind {
                            input_kinds.entry(name.clone()).or_insert(k);
                        }
                    }
                    SourceRef::Node { node, port: p } => {
                        let (_, ty) = self.output_port_of(&generators, node, p)?;
                        if ty != spec.ty {
                            return Err(Error::input(format!("node '{}': input '{port}' expects {:?} but '{src}' provides {ty:?}", n.id, spec.ty)));
                        }
                        deps.entry(n.id.clone()).or_default().insert(node.clone());
                    }
                }
                srcs.insert(port.clone(), s);
            }
            for req in d.inputs.iter().filter(|i| i.required) {
                if !srcs.contains_key(&req.name) {
                    return Err(Error::input(format!("node '{}' ({}): required input '{}' is not connected", n.id, d.id, req.name)));
                }
            }
            sources.insert(n.id.clone(), srcs);
        }

        // Kahn's algorithm, grouped into levels.
        let mut remaining: Vec<String> = recipe.nodes.iter().filter(|n| n.enabled).map(|n| n.id.clone()).collect();
        let mut done: HashSet<String> = HashSet::new();
        let mut levels = Vec::new();
        while !remaining.is_empty() {
            let (ready, rest): (Vec<String>, Vec<String>) = remaining.into_iter().partition(|id| deps.get(id).map(|d| d.iter().all(|x| done.contains(x))).unwrap_or(true));
            if ready.is_empty() {
                return Err(Error::input(format!("recipe contains a cycle involving {rest:?}")));
            }
            done.extend(ready.iter().cloned());
            levels.push(ready);
            remaining = rest;
        }

        for o in &recipe.outputs {
            match resolve_bypass(recipe, &o.from, 0)? {
                SourceRef::Node { node, port } => {
                    self.output_port_of(&generators, &node, &port)?;
                }
                SourceRef::Input(name) => {
                    used_inputs.insert(name);
                }
            }
        }
        Ok(Plan { levels, generators, sources, used_inputs: used_inputs.into_iter().collect(), input_kinds })
    }

    fn load_input(&self, recipe: &Recipe, plan: &Plan, name: &str, opts: &RunOptions) -> Result<Hashed> {
        if let Some(v) = opts.provided_inputs.get(name) {
            let v = preview_value(v.clone(), opts.preview_size);
            return Ok(Hashed { hash: v.content_hash(), value: v });
        }
        let spec = recipe.inputs.get(name).ok_or_else(|| Error::input(format!("unknown recipe input '{name}'")))?;
        if let crate::recipe::InputSpec::Detailed { value: Some(v), .. } = spec {
            let value = match v {
                Json::Number(n) => Value::Scalar(n.as_f64().unwrap_or(0.0)),
                Json::String(s) => Value::Text(s.clone()),
                other => Value::Json(other.clone()),
            };
            return Ok(Hashed { hash: value.content_hash(), value });
        }
        let rel = spec.path().ok_or_else(|| Error::input(format!("input '{name}' has neither a path nor a value")))?;
        let path = resolve(&opts.base_dir, rel);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let file_hash = crate::output::file_sha256(&path).map_err(|_| Error::NotFound(path.display().to_string()))?;
        let kind = spec.kind().or_else(|| plan.input_kinds.get(name).copied());
        let value: Value = if MESH_EXTENSIONS.contains(&ext.as_str()) {
            sigmaray_io::load_mesh(&path)?.into()
        } else {
            let img = sigmaray_io::load_image(&path, kind)?;
            preview_value(img.into(), opts.preview_size)
        };
        let hash = sha(&[&file_hash, &format!("{kind:?}"), &format!("{:?}", opts.preview_size)]);
        Ok(Hashed { value, hash })
    }

    pub fn run(&self, recipe: &Recipe, opts: &RunOptions) -> Result<RunResult> {
        let started = Instant::now();
        let plan = self.plan(recipe)?;
        if opts.dry_run {
            return Ok(RunResult { values: BTreeMap::new(), written: vec![], nodes: vec![], duration_ms: 0, plan });
        }
        let node_count: usize = plan.levels.iter().map(|l| l.len()).sum();
        (self.events)(Event::JobStarted { job: opts.job_id.clone(), nodes: node_count });

        let mut inputs: HashMap<String, Hashed> = HashMap::new();
        for name in &plan.used_inputs {
            inputs.insert(name.clone(), self.load_input(recipe, &plan, name, opts)?);
        }

        let outputs: Mutex<HashMap<String, BTreeMap<String, Hashed>>> = Mutex::new(HashMap::new());
        let reports: Mutex<Vec<NodeReport>> = Mutex::new(Vec::new());

        let result = (|| -> Result<()> {
            for level in &plan.levels {
                if self.cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                let results: Vec<Result<()>> = std::thread::scope(|s| {
                    let handles: Vec<_> = level
                        .iter()
                        .map(|node_id| {
                            let inputs = &inputs;
                            let outputs = &outputs;
                            let reports = &reports;
                            let plan = &plan;
                            s.spawn(move || self.run_node(recipe, plan, node_id, inputs, outputs, reports, opts))
                        })
                        .collect();
                    handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(Error::other("generator panicked")))).collect()
                });
                for r in results {
                    r?;
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            (self.events)(Event::JobFinished { job: opts.job_id.clone(), ok: false, duration_ms: started.elapsed().as_millis() as u64 });
            return Err(e);
        }

        let outputs = outputs.into_inner();
        let mut values = BTreeMap::new();
        for (node, ports) in &outputs {
            for (port, h) in ports {
                values.insert(format!("{node}.{port}"), h.value.clone());
            }
        }

        let mut written = Vec::new();
        if opts.write_outputs && opts.preview_size.is_none() {
            let out_dir = opts.output_dir.clone().unwrap_or_else(|| opts.base_dir.clone());
            for o in &recipe.outputs {
                let (key, node, port) = match resolve_bypass(recipe, &o.from, 0)? {
                    SourceRef::Node { node, port } => {
                        let p = match port {
                            Some(p) => p,
                            None => self.output_port_of(&plan.generators, &node, &None)?.0,
                        };
                        (format!("{node}.{p}"), node, p)
                    }
                    SourceRef::Input(name) => (name.clone(), name.clone(), "input".to_string()),
                };
                let value = match values.get(&key).or_else(|| inputs.get(&node).map(|h| &h.value)) {
                    Some(v) => v.clone(),
                    None if o.optional => continue,
                    None => return Err(Error::other(format!("output '{key}' was not produced"))),
                };
                let Value::Image(img) = &value else {
                    return Err(Error::input(format!("output '{}' is not an image", o.from)));
                };
                let rel = output_path(&o.path, &recipe.name, &node, &port, img.kind.as_str(), img.kind.default_extension());
                let path = resolve(&out_dir, &rel);
                let meta = values.get(&format!("{node}.metadata")).and_then(|v| match v {
                    Value::Json(j) => Some(j.clone()),
                    _ => None,
                });
                let w = write_image_output(img, &path, &o.from, o.bit_depth.or(recipe.settings.bit_depth), opts.overwrite, meta.as_ref())?;
                (self.events)(Event::OutputWritten { from: o.from.clone(), path: w.path.clone() });
                written.push(w);
            }
        }

        let duration_ms = started.elapsed().as_millis() as u64;
        (self.events)(Event::JobFinished { job: opts.job_id.clone(), ok: true, duration_ms });
        let mut nodes = reports.into_inner();
        nodes.sort_by_key(|r| recipe.nodes.iter().position(|n| n.id == r.id));
        Ok(RunResult { values, written, nodes, duration_ms, plan })
    }

    #[allow(clippy::too_many_arguments)]
    fn run_node(
        &self,
        recipe: &Recipe,
        plan: &Plan,
        node_id: &str,
        inputs: &HashMap<String, Hashed>,
        outputs: &Mutex<HashMap<String, BTreeMap<String, Hashed>>>,
        reports: &Mutex<Vec<NodeReport>>,
        opts: &RunOptions,
    ) -> Result<()> {
        let node = recipe.node(node_id).expect("planned node exists");
        let g = plan.generators[node_id].clone();
        let d = g.descriptor();
        let started = Instant::now();
        (self.events)(Event::NodeStarted { node: node_id.to_string(), op: d.versioned_id() });

        let mut ports = Ports::new();
        let mut input_hashes = BTreeMap::new();
        for (port, src) in &plan.sources[node_id] {
            let h = self.lookup(src, inputs, outputs, plan)?;
            input_hashes.insert(port.clone(), h.hash.clone());
            ports.insert(port.clone(), h.value);
        }

        let params = effective_params(g.as_ref(), &node.params);
        let key = sha(&[&d.versioned_id(), &canonical(&params).to_string(), &format!("{input_hashes:?}"), &format!("{:?}", opts.preview_size), &recipe.settings.seed.to_string()]);

        let (result, cached) = match self.cache.get(&key) {
            Some(p) => (p, true),
            None => {
                let events = self.events.clone();
                let nid = node_id.to_string();
                let mut ctx = (self.ctx_factory)()
                    .with_registry(self.registry.clone())
                    .with_cancel(self.cancel.clone())
                    .with_preview(opts.preview_size.is_some())
                    .with_seed(recipe.settings.seed)
                    .with_progress(Arc::new(move |f, m| events(Event::NodeProgress { node: nid.clone(), fraction: f, message: m.to_string() })));
                let run = if opts.preview_size.is_some() { g.preview(&mut ctx, ports, params) } else { g.run(&mut ctx, ports, params) };
                match run {
                    Ok(p) => {
                        self.cache.put(key.clone(), p.clone());
                        (p, false)
                    }
                    Err(e) => {
                        (self.events)(Event::NodeFailed { node: node_id.to_string(), error: e.to_string(), code: e.code().into() });
                        return Err(match e {
                            Error::Cancelled => Error::Cancelled,
                            Error::InvalidParams(m) => Error::InvalidParams(format!("node '{node_id}': {m}")),
                            Error::InvalidInput(m) => Error::InvalidInput(format!("node '{node_id}': {m}")),
                            Error::Unavailable(m) => Error::Unavailable(format!("node '{node_id}': {m}")),
                            Error::Provider(m) => Error::Provider(format!("node '{node_id}': {m}")),
                            other => Error::other(format!("node '{node_id}' ({}): {other}", d.id)),
                        });
                    }
                }
            }
        };
        let hashed: BTreeMap<String, Hashed> = result.into_iter().map(|(port, value)| (port.clone(), Hashed { value, hash: sha(&[&key, &port]) })).collect();
        outputs.lock().insert(node_id.to_string(), hashed);
        let duration_ms = started.elapsed().as_millis() as u64;
        (self.events)(Event::NodeFinished { node: node_id.to_string(), cached, duration_ms });
        reports.lock().push(NodeReport { id: node_id.to_string(), op: d.versioned_id(), cached, duration_ms });
        Ok(())
    }

    fn lookup(&self, src: &SourceRef, inputs: &HashMap<String, Hashed>, outputs: &Mutex<HashMap<String, BTreeMap<String, Hashed>>>, plan: &Plan) -> Result<Hashed> {
        match src {
            SourceRef::Input(name) => inputs.get(name).cloned().ok_or_else(|| Error::input(format!("input '{name}' not loaded"))),
            SourceRef::Node { node, port } => {
                let port = match port {
                    Some(p) => p.clone(),
                    None => self.output_port_of(&plan.generators, node, &None)?.0,
                };
                outputs.lock().get(node).and_then(|p| p.get(&port)).cloned().ok_or_else(|| Error::input(format!("node '{node}' did not produce output '{port}'")))
            }
        }
    }
}

/// Defaults merged with the given params, so `{}` and explicit defaults share cache entries.
pub fn effective_params(g: &dyn Generator, given: &Json) -> Json {
    let mut base = g.default_params();
    if let (Some(b), Some(o)) = (base.as_object_mut(), given.as_object()) {
        for (k, v) in o {
            b.insert(k.clone(), v.clone());
        }
        return base;
    }
    given.clone()
}

/// JSON with object keys sorted recursively.
pub fn canonical(v: &Json) -> Json {
    match v {
        Json::Object(o) => {
            let sorted: BTreeMap<&String, Json> = o.iter().map(|(k, v)| (k, canonical(v))).collect();
            serde_json::to_value(sorted).unwrap_or(Json::Null)
        }
        Json::Array(a) => Json::Array(a.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

fn sha(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    hex::encode(h.finalize())
}

/// Parse a source reference, following disabled nodes to the input they pass through
/// (the input with the requested port's name, otherwise the node's first input).
fn resolve_bypass(recipe: &Recipe, src: &str, depth: usize) -> Result<SourceRef> {
    let s = recipe.parse_source(src)?;
    let SourceRef::Node { node, port } = &s else { return Ok(s) };
    match recipe.node(node) {
        Some(n) if !n.enabled => {
            if depth > recipe.nodes.len() {
                return Err(Error::input(format!("bypass chain through disabled node '{node}' loops")));
            }
            let next = port
                .as_ref()
                .and_then(|p| n.inputs.get(p))
                .or_else(|| n.inputs.values().next())
                .ok_or_else(|| Error::input(format!("disabled node '{node}' has no input to pass through")))?;
            resolve_bypass(recipe, next, depth + 1)
        }
        _ => Ok(s),
    }
}

fn resolve(base: &Path, p: &str) -> PathBuf {
    let path = PathBuf::from(p);
    if path.is_absolute() { path } else { base.join(path) }
}

fn preview_value(v: Value, preview: Option<u32>) -> Value {
    match (v, preview) {
        (Value::Image(img), Some(size)) if img.width().max(img.height()) > size => {
            let kind = img.kind;
            let mut small: Image = fit_within(&img, size, Wrap::Repeat);
            small.kind = kind;
            Value::Image(Arc::new(small))
        }
        (v, _) => v,
    }
}
