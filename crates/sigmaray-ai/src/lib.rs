//! Local AI for Sigmaray: the model catalog (with license records), the model manager, ONNX
//! Runtime inference and the `ai.*` generators.
//!
//! Hosts create [`AiServices`] and pass it to the engine; generators reach it through
//! `RunContext::models()` and never see files, URLs or API keys.

pub mod catalog;
pub mod generators;
pub mod manager;
pub mod providers;
pub mod runtime;
pub mod seam;
pub mod sky;

use std::sync::Arc;

use sigmaray_core::Result;
use sigmaray_sdk::{ModelInfo, ModelRuntime, ProviderHub, Services, Tensor};

pub use catalog::{Catalog, ModelEntry};
pub use manager::{InstalledInfo, ModelManager};
pub use providers::{CloudProviders, KeySource, KeyStore};
pub use runtime::InferenceBackend;

/// Reference this from the host binary so the linker keeps the generator registrations.
#[inline(never)]
pub fn link() -> usize {
    std::hint::black_box(generators::Depth::ID.len())
}

/// [`ModelRuntime`] backed by the model manager and an inference backend.
pub struct LocalModels {
    pub manager: Arc<ModelManager>,
    pub backend: Arc<dyn InferenceBackend>,
}

impl LocalModels {
    pub fn new(manager: Arc<ModelManager>, backend: Arc<dyn InferenceBackend>) -> Self {
        Self { manager, backend }
    }
}

/// The ONNX Runtime backend when compiled in, otherwise one that reports `unavailable`.
pub fn default_backend() -> Arc<dyn InferenceBackend> {
    #[cfg(feature = "onnx")]
    {
        Arc::new(runtime::OrtBackend::default())
    }
    #[cfg(not(feature = "onnx"))]
    {
        Arc::new(runtime::NoBackend)
    }
}

impl ModelRuntime for LocalModels {
    fn list_models(&self) -> Vec<ModelInfo> {
        self.manager.list()
    }
    fn is_installed(&self, model_id: &str) -> bool {
        self.manager.installed_path(model_id).is_some()
    }
    fn run_model(&self, model_id: &str, inputs: Vec<(Option<String>, Tensor)>) -> Result<Vec<Tensor>> {
        let path = self.manager.resolve(model_id)?;
        self.backend.run(model_id, &path, inputs)
    }
    fn execution_provider(&self) -> String {
        self.backend.provider()
    }
    fn register_model(&self, info: ModelInfo) -> Result<()> {
        self.manager.register(info)
    }
}

/// Services for the engine: local models plus a BYOK provider hub.
pub struct AiServices {
    pub models: LocalModels,
    pub providers: Arc<dyn ProviderHub>,
}

impl AiServices {
    pub fn new(manager: Arc<ModelManager>, backend: Arc<dyn InferenceBackend>, providers: Arc<dyn ProviderHub>) -> Self {
        Self { models: LocalModels::new(manager, backend), providers }
    }

    /// Model folder, BYOK keys and provider manifests from the environment; ONNX Runtime when available.
    pub fn from_env() -> Self {
        Self::new(Arc::new(ModelManager::from_env()), default_backend(), Arc::new(CloudProviders::from_env()))
    }

    pub fn with_providers(mut self, providers: Arc<dyn ProviderHub>) -> Self {
        self.providers = providers;
        self
    }

    pub fn manager(&self) -> &Arc<ModelManager> {
        &self.models.manager
    }
}

impl Services for AiServices {
    fn models(&self) -> &dyn ModelRuntime {
        &self.models
    }
    fn providers(&self) -> &dyn ProviderHub {
        self.providers.as_ref()
    }
}
