//! Host side of the subprocess plugin protocol (see `sigmaray_sdk::process`).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{Value as Json, json};
use sigmaray_core::{Error, Result};
use sigmaray_sdk::process::{WireGenerator, decode_ports, encode_ports, error_from_code};
use sigmaray_sdk::{Generator, GeneratorDescriptor, Ports, RunContext, Source};

use crate::manifest::ProcessSection;

enum Msg {
    Progress(f32, String),
    Reply(Json),
}

/// A file a manifest refers to, relative to the plugin folder. `target/...` paths also resolve
/// against `$CARGO_TARGET_DIR`, and executables may omit the platform suffix.
pub(crate) fn resolve_artifact(dir: &Path, rel: &str) -> Option<PathBuf> {
    let mut bases = vec![dir.join(rel)];
    if let (Some(rest), Some(target)) = (rel.strip_prefix("target/"), std::env::var_os("CARGO_TARGET_DIR")) {
        bases.push(PathBuf::from(target).join(rest));
    }
    bases.into_iter().find_map(|base| {
        let exe = PathBuf::from(format!("{}{}", base.display(), std::env::consts::EXE_SUFFIX));
        if base.is_file() {
            Some(base)
        } else if exe.is_file() {
            Some(exe)
        } else {
            None
        }
    })
}

fn resolve_program(dir: &Path, command: &str) -> PathBuf {
    resolve_artifact(dir, command).unwrap_or_else(|| PathBuf::from(command))
}

struct Connection {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    pending: Arc<Mutex<HashMap<String, Sender<Msg>>>>,
    next_id: AtomicU64,
}

impl Connection {
    fn spawn(plugin_id: &str, dir: &Path, section: &ProcessSection) -> Result<Self> {
        let program = resolve_program(dir, &section.command);
        let mut child = Command::new(&program)
            .args(&section.args)
            .current_dir(dir)
            .env("SIGMARAY_PLUGIN_API", sigmaray_sdk::API_VERSION.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Error::Unavailable(format!("plugin '{plugin_id}': cannot start '{}': {e}", program.display())))?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let pending: Arc<Mutex<HashMap<String, Sender<Msg>>>> = Arc::default();

        let routes = pending.clone();
        let pid = plugin_id.to_string();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(|l| l.ok()) {
                let Ok(msg) = serde_json::from_str::<Json>(&line) else {
                    tracing::warn!("plugin '{pid}' wrote a non-JSON line to stdout: {line}");
                    continue;
                };
                match (msg.get("id"), msg.get("method").and_then(Json::as_str)) {
                    (Some(id), None) => {
                        if let Some(tx) = routes.lock().remove(&id.to_string()) {
                            let _ = tx.send(Msg::Reply(msg));
                        }
                    }
                    (_, Some("progress")) => {
                        let p = &msg["params"];
                        if let Some(tx) = routes.lock().get(&p["request"].to_string()) {
                            let _ = tx.send(Msg::Progress(p["fraction"].as_f64().unwrap_or(0.0) as f32, p["message"].as_str().unwrap_or("").to_string()));
                        }
                    }
                    (_, Some("log")) => tracing::info!("[{pid}] {}", msg["params"]["message"].as_str().unwrap_or("")),
                    _ => {}
                }
            }
            // Process ended: fail every outstanding request.
            for (_, tx) in routes.lock().drain() {
                let _ = tx.send(Msg::Reply(json!({ "error": { "code": -32000, "message": "plugin process exited", "data": { "code": "unavailable" } } })));
            }
        });
        let pid = plugin_id.to_string();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(|l| l.ok()) {
                tracing::debug!("[{pid}] {line}");
            }
        });
        Ok(Self { child: Mutex::new(child), stdin: Mutex::new(stdin), pending, next_id: AtomicU64::new(1) })
    }

    fn notify(&self, method: &str, params: Json) {
        let mut w = self.stdin.lock();
        let _ = writeln!(w, "{}", json!({ "jsonrpc": "2.0", "method": method, "params": params }));
        let _ = w.flush();
    }

    fn request(&self, method: &str, params: Json, ctx: Option<&RunContext>, timeout: Option<Duration>) -> Result<Json> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel();
        self.pending.lock().insert(json!(id).to_string(), tx);
        {
            let mut w = self.stdin.lock();
            writeln!(w, "{}", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
                .and_then(|_| w.flush())
                .map_err(|e| Error::Unavailable(format!("plugin process is not running: {e}")))?;
        }
        let started = Instant::now();
        let mut cancel_sent = false;
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Msg::Progress(f, m)) => {
                    if let Some(ctx) = ctx {
                        ctx.progress(f, &m);
                    }
                }
                Ok(Msg::Reply(msg)) => {
                    if let Some(err) = msg.get("error") {
                        let message = err["message"].as_str().unwrap_or("plugin error").to_string();
                        return Err(error_from_code(err["data"]["code"].as_str().unwrap_or("error"), message));
                    }
                    return Ok(msg.get("result").cloned().unwrap_or(Json::Null));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(ctx) = ctx
                        && ctx.is_cancelled()
                        && !cancel_sent
                    {
                        self.notify("cancel", json!({ "request": id }));
                        cancel_sent = true;
                    }
                    if timeout.is_some_and(|t| started.elapsed() > t) {
                        self.pending.lock().remove(&json!(id).to_string());
                        return Err(Error::Unavailable(format!("plugin did not answer '{method}' in time")));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Unavailable("plugin process exited".into())),
            }
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.request("shutdown", json!({}), None, Some(Duration::from_secs(2)));
        let mut child = self.child.lock();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
    }
}

/// A subprocess plugin. The process is started on first use and shared by all its generators.
pub struct ProcessPlugin {
    plugin_id: String,
    dir: PathBuf,
    section: ProcessSection,
    conn: Mutex<Option<Arc<Connection>>>,
}

impl ProcessPlugin {
    pub fn new(plugin_id: &str, dir: &Path, section: ProcessSection) -> Arc<Self> {
        Arc::new(Self { plugin_id: plugin_id.to_string(), dir: dir.to_path_buf(), section, conn: Mutex::new(None) })
    }

    fn conn(&self) -> Result<Arc<Connection>> {
        let mut c = self.conn.lock();
        if let Some(conn) = c.as_ref() {
            let alive = conn.child.lock().try_wait().map(|s| s.is_none()).unwrap_or(false);
            if alive {
                return Ok(conn.clone());
            }
        }
        let conn = Arc::new(Connection::spawn(&self.plugin_id, &self.dir, &self.section)?);
        *c = Some(conn.clone());
        Ok(conn)
    }

    /// Ask the plugin for its generators (`initialize`).
    pub fn describe(&self) -> Result<Vec<WireGenerator>> {
        let res = self.conn()?.request("initialize", json!({ "api_version": sigmaray_sdk::API_VERSION }), None, Some(Duration::from_secs(30)))?;
        let api = res["api_version"].as_u64().unwrap_or(0) as u32;
        if api == 0 || api > sigmaray_sdk::API_VERSION {
            return Err(Error::Unavailable(format!("plugin '{}' speaks plugin API v{api}; this host supports v{}", self.plugin_id, sigmaray_sdk::API_VERSION)));
        }
        serde_json::from_value(res["generators"].clone()).map_err(|e| Error::input(format!("plugin '{}': invalid initialize reply: {e}", self.plugin_id)))
    }

    /// Wrap described generators (fresh from `describe` or from a cache).
    pub fn generators(self: &Arc<Self>, described: Vec<WireGenerator>) -> Vec<Arc<dyn Generator>> {
        described
            .into_iter()
            .map(|w| {
                let mut descriptor = w.descriptor;
                descriptor.source = Source::Plugin(self.plugin_id.clone());
                Arc::new(ProcessGenerator { plugin: self.clone(), descriptor, schema: w.params_schema }) as Arc<dyn Generator>
            })
            .collect()
    }
}

pub struct ProcessGenerator {
    plugin: Arc<ProcessPlugin>,
    descriptor: GeneratorDescriptor,
    schema: Json,
}

impl ProcessGenerator {
    fn call(&self, ctx: &mut RunContext, inputs: Ports, params: Json, preview: bool) -> Result<Ports> {
        ctx.check_cancelled()?;
        let work = ctx.temp_path(&format!("plugin-{}-{}", self.descriptor.id, uuid_like()));
        std::fs::create_dir_all(&work)?;
        let wire = encode_ports(&inputs, &work, "in_")?;
        let res = self.plugin.conn()?.request(
            "run",
            json!({
                "generator": self.descriptor.versioned_id(),
                "inputs": wire,
                "params": params,
                "preview": preview,
                "seed": ctx.seed(),
                "work_dir": work.to_string_lossy(),
            }),
            Some(ctx),
            None,
        )?;
        let outputs = serde_json::from_value(res["outputs"].clone()).map_err(|e| Error::other(format!("plugin returned invalid outputs: {e}")))?;
        let ports = decode_ports(&outputs, Some(&work))?;
        let _ = std::fs::remove_dir_all(&work);
        Ok(ports)
    }
}

fn uuid_like() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

impl Generator for ProcessGenerator {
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
