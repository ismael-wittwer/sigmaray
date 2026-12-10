//! Sandboxed WebAssembly component plugins (`wit/sigmaray-plugin.wit`).
//!
//! Each run gets a fresh instance with a memory limit and no environment. Files and sockets are
//! only reachable when the plugin's `filesystem` / `network` capabilities are approved.
//! Cancellation interrupts the guest through epoch deadlines.

use std::sync::Arc;

use sigmaray_core::{Error, Result};
use sigmaray_sdk::Generator;
use sigmaray_sdk::process::WireGenerator;

use crate::InstalledPlugin;

/// Describes a plugin, possibly answering from a cache instead of calling `describe`.
pub type DescribeCache<'a> = &'a dyn Fn(&dyn Fn() -> Result<Vec<WireGenerator>>) -> Result<Vec<WireGenerator>>;

#[cfg(not(feature = "wasm"))]
pub fn load(p: &InstalledPlugin, _cache: DescribeCache<'_>) -> Result<Vec<Arc<dyn Generator>>> {
    Err(Error::Unavailable(format!("plugin '{}' is a WASM component, but this build has no WASM support", p.id)))
}

#[cfg(feature = "wasm")]
pub fn load(p: &InstalledPlugin, cache: DescribeCache<'_>) -> Result<Vec<Arc<dyn Generator>>> {
    let section = p.manifest.wasm.clone().expect("validated");
    let Some(path) = crate::process::resolve_artifact(&p.dir, &section.component) else {
        let hint = section.build.as_deref().map(|b| format!(" (build it with `{b}` or install with --build)")).unwrap_or_default();
        return Err(Error::Unavailable(format!("plugin '{}': component {} not found{hint}", p.id, p.dir.join(&section.component).display())));
    };
    let granted = |c: sigmaray_sdk::Capability| p.capabilities.contains(&c) && p.approved.contains(&c);
    let sandbox = imp::Sandbox { network: granted(sigmaray_sdk::Capability::Network), filesystem: granted(sigmaray_sdk::Capability::Filesystem) };
    let plugin = imp::WasmPlugin::new(&p.id, path, section.max_memory_mb, sandbox)?;
    let described = cache(&|| plugin.describe())?;
    Ok(plugin.generators(described))
}

#[cfg(feature = "wasm")]
pub use imp::{Sandbox, WasmPlugin};

#[cfg(feature = "wasm")]
mod imp {
    use std::path::PathBuf;
    use std::sync::{Arc, OnceLock};
    use std::time::Duration;

    use parking_lot::Mutex;
    use serde_json::Value as Json;
    use sigmaray_core::{ColorSpace, Error, Image, MapKind, Result};
    use sigmaray_sdk::process::{WireGenerator, error_from_code};
    use sigmaray_sdk::{CancelToken, Generator, GeneratorDescriptor, Ports, RunContext, Source, Value};
    use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
    use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder, UpdateDeadline};
    use wasmtime_wasi::{FsPerms, WasiCtx, WasiCtxView, WasiView};

    wasmtime::component::bindgen!({ world: "generator-plugin", path: "wit" });

    use sigmaray::plugin::types as wit;

    type ProgressSink = Arc<dyn Fn(f32, &str) + Send + Sync>;

    struct State {
        wasi: WasiCtx,
        table: ResourceTable,
        limits: StoreLimits,
        progress: Option<ProgressSink>,
        cancel: CancelToken,
        plugin: String,
    }

    impl WasiView for State {
        fn ctx(&mut self) -> WasiCtxView<'_> {
            WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
        }
    }

    impl wit::Host for State {}

    impl sigmaray::plugin::host::Host for State {
        fn progress(&mut self, fraction: f32, message: String) {
            if let Some(p) = &self.progress {
                p(fraction.clamp(0.0, 1.0), &message);
            }
        }
        fn is_cancelled(&mut self) -> bool {
            self.cancel.is_cancelled()
        }
        fn log(&mut self, level: String, message: String) {
            match level.as_str() {
                "error" => tracing::error!("[{}] {message}", self.plugin),
                "warn" => tracing::warn!("[{}] {message}", self.plugin),
                "debug" => tracing::debug!("[{}] {message}", self.plugin),
                _ => tracing::info!("[{}] {message}", self.plugin),
            }
        }
    }

    fn engine() -> Result<&'static Engine> {
        static ENGINE: OnceLock<std::result::Result<Engine, String>> = OnceLock::new();
        ENGINE
            .get_or_init(|| {
                let mut cfg = Config::new();
                cfg.wasm_component_model(true).epoch_interruption(true);
                let engine = Engine::new(&cfg).map_err(|e| format!("{e:#}"))?;
                let ticker = engine.clone();
                std::thread::Builder::new()
                    .name("sigmaray-wasm-epoch".into())
                    .spawn(move || {
                        loop {
                            std::thread::sleep(Duration::from_millis(50));
                            ticker.increment_epoch();
                        }
                    })
                    .map_err(|e| e.to_string())?;
                Ok(engine)
            })
            .as_ref()
            .map_err(|e| Error::Unavailable(format!("WASM engine: {e}")))
    }

    fn werr(e: impl std::fmt::Display) -> Error {
        Error::other(format!("{e:#}"))
    }

    /// What the guest may reach beyond its inputs, from the approved capabilities.
    #[derive(Debug, Clone, Copy, Default)]
    pub struct Sandbox {
        /// TCP/UDP sockets and DNS.
        pub network: bool,
        /// The current directory read-only at `/cwd` and the run's scratch folder at `/tmp`.
        pub filesystem: bool,
    }

    pub struct WasmPlugin {
        id: String,
        path: PathBuf,
        max_memory: usize,
        sandbox: Sandbox,
        compiled: Mutex<Option<(Component, Arc<Linker<State>>)>>,
    }

    impl WasmPlugin {
        pub fn new(id: &str, path: PathBuf, max_memory_mb: u64, sandbox: Sandbox) -> Result<Arc<Self>> {
            Ok(Arc::new(Self { id: id.to_string(), path, max_memory: (max_memory_mb as usize) << 20, sandbox, compiled: Mutex::new(None) }))
        }

        fn wasi(&self, scratch: Option<&std::path::Path>) -> Result<WasiCtx> {
            let mut b = WasiCtx::builder();
            if self.sandbox.network {
                b.inherit_network().allow_ip_name_lookup(true);
            }
            if self.sandbox.filesystem {
                if let Ok(cwd) = std::env::current_dir() {
                    b.preopened_dir(cwd, "/cwd", FsPerms::ReadOnly).map_err(werr)?;
                }
                if let Some(dir) = scratch {
                    std::fs::create_dir_all(dir)?;
                    b.preopened_dir(dir, "/tmp", FsPerms::ReadWrite).map_err(werr)?;
                }
            }
            Ok(b.build())
        }

        fn compiled(&self) -> Result<(Component, Arc<Linker<State>>)> {
            let mut c = self.compiled.lock();
            if let Some(v) = c.as_ref() {
                return Ok(v.clone());
            }
            let engine = engine()?;
            let component =
                Component::from_file(engine, &self.path).map_err(|e| Error::input(format!("plugin '{}': invalid component {}: {e:#}", self.id, self.path.display())))?;
            let mut linker = Linker::new(engine);
            wasmtime_wasi::p2::add_to_linker_sync(&mut linker).map_err(werr)?;
            GeneratorPlugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s).map_err(werr)?;
            let v = (component, Arc::new(linker));
            *c = Some(v.clone());
            Ok(v)
        }

        fn instantiate(&self, progress: Option<ProgressSink>, cancel: CancelToken, scratch: Option<&std::path::Path>) -> Result<(Store<State>, GeneratorPlugin)> {
            let (component, linker) = self.compiled()?;
            // No env or args ever; files and sockets only through approved capabilities.
            let wasi = self.wasi(scratch)?;
            let state = State {
                wasi,
                table: ResourceTable::new(),
                limits: StoreLimitsBuilder::new().memory_size(self.max_memory).instances(16).build(),
                progress,
                cancel: cancel.clone(),
                plugin: self.id.clone(),
            };
            let mut store = Store::new(engine()?, state);
            store.limiter(|s| &mut s.limits);
            store.set_epoch_deadline(1);
            store.epoch_deadline_callback(move |ctx| if ctx.data().cancel.is_cancelled() { Err(wasmtime::Error::msg("cancelled")) } else { Ok(UpdateDeadline::Continue(1)) });
            let bindings =
                GeneratorPlugin::instantiate(&mut store, &component, &linker).map_err(|e| Error::Unavailable(format!("plugin '{}': cannot instantiate: {e:#}", self.id)))?;
            Ok((store, bindings))
        }

        pub fn describe(&self) -> Result<Vec<WireGenerator>> {
            let (mut store, b) = self.instantiate(None, CancelToken::new(), None)?;
            let text = b.call_describe(&mut store).map_err(werr)?;
            let v: Json = serde_json::from_str(&text).map_err(|e| Error::input(format!("plugin '{}': describe() returned invalid JSON: {e}", self.id)))?;
            let api = v["api_version"].as_u64().unwrap_or(0) as u32;
            if api == 0 || api > sigmaray_sdk::API_VERSION {
                return Err(Error::Unavailable(format!("plugin '{}' speaks plugin API v{api}; this host supports v{}", self.id, sigmaray_sdk::API_VERSION)));
            }
            serde_json::from_value(v["generators"].clone()).map_err(|e| Error::input(format!("plugin '{}': invalid describe() reply: {e}", self.id)))
        }

        pub fn generators(self: &Arc<Self>, described: Vec<WireGenerator>) -> Vec<Arc<dyn Generator>> {
            described
                .into_iter()
                .map(|w| {
                    let mut descriptor = w.descriptor;
                    descriptor.source = Source::Plugin(self.id.clone());
                    Arc::new(WasmGenerator { plugin: self.clone(), descriptor, schema: w.params_schema }) as Arc<dyn Generator>
                })
                .collect()
        }
    }

    fn cs_str(c: ColorSpace) -> String {
        serde_json::to_value(c).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| "non_color".into())
    }

    fn to_wit(v: &Value) -> Result<wit::Value> {
        Ok(match v {
            Value::Image(img) => wit::Value::Image(wit::Image {
                width: img.width(),
                height: img.height(),
                channels: img.channels(),
                data: img.data().to_vec(),
                color_space: cs_str(img.color_space),
                kind: img.kind.as_str().to_string(),
            }),
            Value::Scalar(s) => wit::Value::Scalar(*s),
            Value::Text(t) => wit::Value::Text(t.clone()),
            Value::Json(j) => wit::Value::Json(j.to_string()),
            Value::Mesh(_) => return Err(Error::Unavailable("WASM plugins cannot receive meshes yet".into())),
        })
    }

    fn from_wit(v: wit::Value) -> Result<Value> {
        Ok(match v {
            wit::Value::Image(i) => {
                let mut img = Image::from_vec(i.width, i.height, i.channels, i.data)?;
                img.color_space = serde_json::from_value(Json::String(i.color_space)).unwrap_or(ColorSpace::NonColor);
                img.kind = i.kind.parse::<MapKind>().unwrap_or_default();
                img.into()
            }
            wit::Value::Scalar(s) => Value::Scalar(s),
            wit::Value::Text(t) => Value::Text(t),
            wit::Value::Json(j) => Value::Json(serde_json::from_str(&j).map_err(|e| Error::other(format!("plugin returned invalid JSON: {e}")))?),
        })
    }

    pub struct WasmGenerator {
        plugin: Arc<WasmPlugin>,
        descriptor: GeneratorDescriptor,
        schema: Json,
    }

    impl WasmGenerator {
        fn call(&self, ctx: &mut RunContext, inputs: Ports, params: Json, preview: bool) -> Result<Ports> {
            ctx.check_cancelled()?;
            let ports: Vec<wit::Port> = inputs.iter().map(|(k, v)| Ok(wit::Port { name: k.clone(), value: to_wit(v)? })).collect::<Result<_>>()?;
            let (tx, rx) = std::sync::mpsc::channel::<(f32, String)>();
            let sink: ProgressSink = Arc::new(move |f, m| {
                let _ = tx.send((f, m.to_string()));
            });
            let scratch = ctx.temp_dir().to_path_buf();
            let (mut store, b) = self.plugin.instantiate(Some(sink), ctx.cancel_token().clone(), Some(&scratch))?;
            let params = if params.is_null() { "{}".to_string() } else { params.to_string() };
            let opts = wit::RunOptions { preview, seed: ctx.seed() };
            let res = b.call_run(&mut store, &self.descriptor.versioned_id(), &ports, &params, opts);
            for (f, m) in rx.try_iter() {
                ctx.progress(f, &m);
            }
            let out = match res {
                Ok(Ok(out)) => out,
                Ok(Err(msg)) => {
                    return Err(match serde_json::from_str::<Json>(&msg) {
                        Ok(j) if j.get("code").is_some() => error_from_code(j["code"].as_str().unwrap_or("error"), j["message"].as_str().unwrap_or(&msg).to_string()),
                        _ => Error::other(msg),
                    });
                }
                Err(_) if ctx.is_cancelled() => return Err(Error::Cancelled),
                Err(e) => return Err(Error::other(format!("plugin '{}' trapped: {e:#}", self.plugin.id))),
            };
            out.into_iter().map(|p| Ok((p.name, from_wit(p.value)?))).collect::<Result<Vec<_>>>().map(Ports::from_iter)
        }
    }

    impl Generator for WasmGenerator {
        fn descriptor(&self) -> &GeneratorDescriptor {
            &self.descriptor
        }

        fn params_schema(&self) -> Json {
            self.schema.clone()
        }

        fn run(&self, ctx: &mut RunContext, inputs: Ports, params: Json) -> Result<Ports> {
            self.call(ctx, inputs, params, false)
        }

        fn preview(&self, ctx: &mut RunContext, inputs: Ports, params: Json) -> Result<Ports> {
            self.call(ctx, inputs, params, true)
        }
    }
}
