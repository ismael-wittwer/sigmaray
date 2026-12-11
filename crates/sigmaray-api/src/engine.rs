use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sigmaray_core::{BitDepth, Error, MapKind, Result};
use sigmaray_gpu::{DevicePreference, GpuContext, GpuInfo};
use sigmaray_graph::{Cache, EventSink, Executor, InputSpec, Node, OutputSpec, Plan, Recipe, RunOptions, RunResult};
use sigmaray_sdk::{CancelToken, Generator, NoServices, PortType, Registry, RunContext, Services};

use crate::jobs::Jobs;
use crate::summary::ExitCode;

pub struct EngineConfig {
    pub device: DevicePreference,
    /// In-memory node cache budget.
    pub cache_bytes: usize,
    /// Model runtime and BYOK providers (from `sigmaray-ai`); `None` disables AI ops.
    pub services: Option<Arc<dyn Services>>,
    /// Registry to start from; defaults to every `#[generator]` linked into the binary.
    pub registry: Option<Registry>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self { device: DevicePreference::Auto, cache_bytes: 2 << 30, services: None, registry: None }
    }
}

/// One engine shared by every front-end.
pub struct Engine {
    registry: RwLock<Arc<Registry>>,
    cache: Arc<Cache>,
    services: Arc<dyn Services>,
    device: DevicePreference,
    gpu: OnceLock<Option<Arc<GpuContext>>>,
    pub(crate) jobs: Jobs,
}

/// Run a single generator: the request shape shared by the CLI, MCP `tools/call` and `POST /v1/ops/{id}/run`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpRequest {
    /// Generator id or alias; filled from the URL / tool name when omitted.
    #[serde(default)]
    pub op: String,
    /// Input port -> file path (image or mesh).
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    /// Generator params; unknown keys are rejected.
    #[serde(default)]
    pub params: Json,
    /// Directory for written files (default: next to the first input).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<String>,
    /// Output ports to write (default: every image output).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
    /// File name template; supports `{name}`, `{port}`, `{kind}` and `{ext}`. Default `{name}_{port}.{ext}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// File extension override, e.g. `exr`, `tif`, `dds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<BitDepth>,
    /// Base name for `{name}` (default: first input's file stem).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub seed: u64,
}

impl OpRequest {
    pub fn new(op: impl Into<String>) -> Self {
        Self { op: op.into(), params: json!({}), ..Default::default() }
    }

    pub fn input(mut self, port: impl Into<String>, path: impl Into<String>) -> Self {
        self.inputs.insert(port.into(), path.into());
        self
    }

    /// Express this request as a one-node recipe.
    pub fn to_recipe(&self, registry: &Registry) -> Result<Recipe> {
        let g = registry.resolve(&self.op)?;
        let d = g.descriptor();
        let mut inputs = BTreeMap::new();
        let mut node_inputs = BTreeMap::new();
        for (port, path) in &self.inputs {
            let spec =
                d.input_port(port).ok_or_else(|| Error::params(format!("{} has no input '{port}'; inputs: {:?}", d.id, d.inputs.iter().map(|p| &p.name).collect::<Vec<_>>())))?;
            let spec_in = match spec.ty {
                PortType::Image | PortType::Mesh => InputSpec::Detailed { path: Some(path.clone()), kind: spec.kind, value: None },
                PortType::Scalar => {
                    let v: f64 = path.parse().map_err(|_| Error::params(format!("input '{port}' expects a number, got '{path}'")))?;
                    InputSpec::Detailed { path: None, kind: None, value: Some(json!(v)) }
                }
                PortType::Text => InputSpec::Detailed { path: None, kind: None, value: Some(Json::String(path.clone())) },
                PortType::Json => InputSpec::Detailed { path: None, kind: None, value: Some(serde_json::from_str(path)?) },
            };
            inputs.insert(port.clone(), spec_in);
            node_inputs.insert(port.clone(), port.clone());
        }
        let name = self.name.clone().unwrap_or_else(|| {
            d.inputs
                .iter()
                .filter(|p| p.ty == PortType::Image || p.ty == PortType::Mesh)
                .find_map(|p| self.inputs.get(&p.name))
                .and_then(|p| Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| d.id.replace('.', "_"))
        });
        let template = self.template.clone().unwrap_or_else(|| "{name}_{port}.{ext}".into());
        let template = match &self.format {
            Some(ext) => template.replace("{ext}", ext.trim_start_matches('.')),
            None => template,
        };
        let all = self.outputs.is_empty();
        let ports: Vec<String> = if all {
            d.outputs.iter().filter(|o| o.ty == PortType::Image).map(|o| o.name.clone()).collect()
        } else {
            for p in &self.outputs {
                if d.output_port(p).is_none() {
                    return Err(Error::params(format!("{} has no output '{p}'; outputs: {:?}", d.id, d.outputs.iter().map(|o| &o.name).collect::<Vec<_>>())));
                }
            }
            self.outputs.clone()
        };
        let outputs = ports.into_iter().map(|p| OutputSpec { from: format!("op.{p}"), path: template.clone(), bit_depth: self.bit_depth, optional: all }).collect();
        let params = if self.params.is_null() { json!({}) } else { self.params.clone() };
        Ok(Recipe {
            version: 1,
            name,
            settings: sigmaray_graph::Settings { seed: self.seed, bit_depth: None },
            inputs,
            nodes: vec![Node { id: "op".into(), op: d.versioned_id(), inputs: node_inputs, params, enabled: true, position: None }],
            outputs,
        })
    }

    /// Default output directory: next to the first file input.
    pub fn default_output_dir(&self) -> Option<PathBuf> {
        self.inputs.values().find(|p| Path::new(p).exists()).and_then(|p| Path::new(p).parent().map(Path::to_path_buf))
    }
}

impl Engine {
    pub fn new(config: EngineConfig) -> Arc<Self> {
        let registry = config.registry.unwrap_or_else(Registry::from_inventory);
        Arc::new(Self {
            registry: RwLock::new(Arc::new(registry)),
            cache: Arc::new(Cache::new(config.cache_bytes)),
            services: config.services.unwrap_or_else(|| Arc::new(NoServices)),
            device: config.device,
            gpu: OnceLock::new(),
            jobs: Jobs::default(),
        })
    }

    pub fn registry(&self) -> Arc<Registry> {
        self.registry.read().clone()
    }

    /// Replace the registry (e.g. after installing or enabling a plugin).
    pub fn set_registry(&self, r: Registry) {
        *self.registry.write() = Arc::new(r);
        self.cache.clear();
    }

    pub fn register(&self, g: Arc<dyn Generator>) -> Result<()> {
        let mut r = (*self.registry()).clone();
        r.register(g)?;
        self.set_registry(r);
        Ok(())
    }

    pub fn cache(&self) -> &Arc<Cache> {
        &self.cache
    }

    pub fn services(&self) -> Arc<dyn Services> {
        self.services.clone()
    }

    pub fn gpu(&self) -> Option<Arc<GpuContext>> {
        self.gpu
            .get_or_init(|| match GpuContext::for_preference(self.device) {
                Ok(g) => g,
                Err(e) => {
                    tracing::warn!("GPU unavailable, using CPU: {e}");
                    None
                }
            })
            .clone()
    }

    pub fn gpu_info(&self) -> Option<GpuInfo> {
        self.gpu().map(|g| g.info().clone())
    }

    pub fn context_factory(&self) -> Arc<dyn Fn() -> RunContext + Send + Sync> {
        let gpu = self.gpu();
        let services = self.services.clone();
        Arc::new(move || RunContext::new().with_gpu(gpu.clone()).with_services(services.clone()))
    }

    pub fn executor(&self, events: Option<EventSink>, cancel: Option<CancelToken>) -> Executor {
        let mut ex = Executor::new(self.registry(), self.cache.clone()).with_context_factory(self.context_factory());
        if let Some(e) = events {
            ex = ex.with_events(e);
        }
        if let Some(c) = cancel {
            ex = ex.with_cancel(c);
        }
        ex
    }

    pub fn plan(&self, recipe: &Recipe) -> Result<Plan> {
        self.executor(None, None).plan(recipe)
    }

    pub fn run_recipe(&self, recipe: &Recipe, opts: &RunOptions, events: Option<EventSink>, cancel: Option<CancelToken>) -> Result<RunResult> {
        self.executor(events, cancel).run(recipe, opts)
    }

    /// Build the recipe and run options for a single-op request.
    pub fn op_job(&self, req: &OpRequest, base: RunOptions) -> Result<(Recipe, RunOptions)> {
        let recipe = req.to_recipe(&self.registry())?;
        let mut opts = base;
        if let Some(dir) = &req.output_dir {
            opts.output_dir = Some(PathBuf::from(dir));
        } else if opts.output_dir.is_none() {
            opts.output_dir = req.default_output_dir();
        }
        Ok((recipe, opts))
    }

    pub fn run_op(&self, req: &OpRequest, base: RunOptions, events: Option<EventSink>, cancel: Option<CancelToken>) -> Result<RunResult> {
        let (recipe, opts) = self.op_job(req, base)?;
        self.run_recipe(&recipe, &opts, events, cancel)
    }

    /// Short listing: id, version, name, category, aliases, description.
    pub fn list_ops(&self) -> Vec<Json> {
        self.registry()
            .list()
            .iter()
            .map(|g| {
                let d = g.descriptor();
                json!({
                    "id": d.id,
                    "version": d.version,
                    "name": d.name,
                    "category": d.category,
                    "aliases": d.aliases,
                    "description": d.description,
                    "inputs": d.inputs.iter().map(|p| &p.name).collect::<Vec<_>>(),
                    "outputs": d.outputs.iter().map(|p| &p.name).collect::<Vec<_>>(),
                    "source": d.source,
                })
            })
            .collect()
    }

    /// Full description: descriptor, params JSON Schema and defaults.
    pub fn describe_op(&self, id: &str) -> Result<Json> {
        let g = self.registry().resolve(id)?;
        Ok(describe(g.as_ref()))
    }

    /// Everything an agent needs in one document.
    pub fn manifest(&self) -> Json {
        let ops: Vec<Json> = self.registry().list().iter().map(|g| describe(g.as_ref())).collect();
        json!({
            "name": "sigmaray",
            "version": env!("CARGO_PKG_VERSION"),
            "sdk_api_version": sigmaray_sdk::API_VERSION,
            "ops": ops,
            "map_kinds": MapKind::ALL.iter().map(|k| json!({
                "kind": k.as_str(),
                "color_space": k.color_space(),
                "default_bit_depth": k.default_bit_depth(),
                "default_extension": k.default_extension(),
            })).collect::<Vec<_>>(),
            "exit_codes": ExitCode::ALL.iter().map(|(c, d)| json!({ "code": *c as u8, "meaning": d })).collect::<Vec<_>>(),
            "events": ["job_started", "node_started", "node_progress", "node_finished", "node_failed", "output_written", "job_finished", "log"],
            "recipe_schema": Recipe::json_schema(),
            "models": self.services.models().list_models(),
            "providers": self.services.providers().list_providers(),
            "export_presets": crate::presets::export_presets(),
            "pack_profiles": crate::pack_profiles::pack_profiles(),
        })
    }
}

pub(crate) fn describe(g: &dyn Generator) -> Json {
    let d = g.descriptor();
    let mut v = serde_json::to_value(d).unwrap_or(Json::Null);
    if let Some(o) = v.as_object_mut() {
        o.insert("versioned_id".into(), json!(d.versioned_id()));
        o.insert("params_schema".into(), g.params_schema());
        o.insert("defaults".into(), g.default_params());
    }
    v
}
