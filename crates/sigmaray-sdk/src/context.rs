use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value as Json;
use sigmaray_core::{Error, Result};
use sigmaray_gpu::GpuContext;

use crate::services::{ModelRuntime, NoServices, ProviderHub, Services};
use crate::{Ports, Registry};

/// Cooperative cancellation flag shared between a job and its generators.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub type ProgressFn = Arc<dyn Fn(f32, &str) + Send + Sync>;

/// Everything a generator may use while running.
pub struct RunContext {
    gpu: Option<Arc<GpuContext>>,
    services: Arc<dyn Services>,
    progress: ProgressFn,
    cancel: CancelToken,
    temp_dir: Arc<tempfile::TempDir>,
    preview: bool,
    seed: u64,
    registry: Option<Arc<Registry>>,
    depth: u32,
}

impl RunContext {
    pub fn new() -> Self {
        Self {
            gpu: None,
            services: Arc::new(NoServices),
            progress: Arc::new(|_, _| {}),
            cancel: CancelToken::new(),
            temp_dir: Arc::new(tempfile::Builder::new().prefix("sigmaray-").tempdir().expect("create temp dir")),
            preview: false,
            seed: 0,
            registry: None,
            depth: 0,
        }
    }

    pub fn with_gpu(mut self, gpu: Option<Arc<GpuContext>>) -> Self {
        self.gpu = gpu;
        self
    }
    pub fn with_services(mut self, s: Arc<dyn Services>) -> Self {
        self.services = s;
        self
    }
    pub fn with_progress(mut self, p: ProgressFn) -> Self {
        self.progress = p;
        self
    }
    pub fn with_cancel(mut self, c: CancelToken) -> Self {
        self.cancel = c;
        self
    }
    pub fn with_preview(mut self, preview: bool) -> Self {
        self.preview = preview;
        self
    }
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }
    pub fn with_registry(mut self, r: Arc<Registry>) -> Self {
        self.registry = Some(r);
        self
    }

    /// GPU context, if a GPU is available and allowed.
    pub fn gpu(&self) -> Option<&GpuContext> {
        self.gpu.as_deref()
    }

    pub fn models(&self) -> &dyn ModelRuntime {
        self.services.models()
    }

    pub fn providers(&self) -> &dyn ProviderHub {
        self.services.providers()
    }

    /// Report progress in 0..1 with a short message.
    pub fn progress(&self, fraction: f32, message: &str) {
        (self.progress)(fraction.clamp(0.0, 1.0), message);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Return `Err(Cancelled)` if the job was cancelled. Call this between expensive steps.
    pub fn check_cancelled(&self) -> Result<()> {
        if self.cancel.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }

    pub fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }

    /// Scratch directory, removed when the context is dropped.
    pub fn temp_dir(&self) -> &Path {
        self.temp_dir.path()
    }

    pub fn temp_path(&self, name: &str) -> PathBuf {
        self.temp_dir.path().join(name)
    }

    /// True when running a fast proxy-resolution preview (live GUI sliders).
    pub fn is_preview(&self) -> bool {
        self.preview
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Run another registered generator (used by composite generators).
    pub fn call(&mut self, id: &str, inputs: Ports, params: Json) -> Result<Ports> {
        let registry = self.registry.clone().ok_or_else(|| Error::Unavailable("no registry attached to context".into()))?;
        let generator = registry.get(id).ok_or_else(|| Error::NotFound(format!("generator '{id}'")))?;
        if self.depth > 16 {
            return Err(Error::other("generator call depth exceeded"));
        }
        let mut child = self.child();
        child.depth += 1;
        if child.preview { generator.preview(&mut child, inputs, params) } else { generator.run(&mut child, inputs, params) }
    }

    fn child(&self) -> RunContext {
        RunContext {
            gpu: self.gpu.clone(),
            services: self.services.clone(),
            progress: Arc::new(|_, _| {}),
            cancel: self.cancel.clone(),
            temp_dir: self.temp_dir.clone(),
            preview: self.preview,
            seed: self.seed,
            registry: self.registry.clone(),
            depth: self.depth,
        }
    }
}

impl Default for RunContext {
    fn default() -> Self {
        Self::new()
    }
}
