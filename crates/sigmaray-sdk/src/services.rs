//! Host services available to generators: local model inference and BYOK cloud providers.
//! The SDK only defines the contracts; `sigmaray-ai` provides the implementations.

use serde::{Deserialize, Serialize};
use sigmaray_core::{Error, Image, Result};

/// A dense f32 tensor (row-major).
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

impl Tensor {
    pub fn new(shape: Vec<usize>, data: Vec<f32>) -> Result<Self> {
        if shape.iter().product::<usize>() != data.len() {
            return Err(Error::input(format!("tensor shape {shape:?} does not match {} values", data.len())));
        }
        Ok(Self { shape, data })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub task: String,
    pub license: String,
    pub source_url: String,
    pub size_mb: Option<f64>,
    pub installed: bool,
    #[serde(default)]
    pub commercial_use: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// Runs ONNX models managed by the model manager.
pub trait ModelRuntime: Send + Sync {
    fn list_models(&self) -> Vec<ModelInfo>;
    fn is_installed(&self, model_id: &str) -> bool;
    /// Run a model. Inputs may be named; unnamed inputs bind positionally.
    fn run_model(&self, model_id: &str, inputs: Vec<(Option<String>, Tensor)>) -> Result<Vec<Tensor>>;
    /// Execution provider in use (e.g. "DirectML", "CUDA", "CPU").
    fn execution_provider(&self) -> String {
        "none".into()
    }
    /// Make a model known to the manager (declarative ONNX plugins). `source_url` may be an
    /// `https://` URL (downloaded on demand and checked against `sha256`) or a local file path.
    fn register_model(&self, info: ModelInfo) -> Result<()> {
        Err(Error::Unavailable(format!("model runtime not available (model '{}')", info.id)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub default_model: String,
    /// Environment variable that overrides the stored key.
    pub env_var: String,
    pub has_key: bool,
    /// Rough USD cost per image edit with the default model.
    pub estimated_cost_usd: Option<f64>,
    pub homepage: String,
}

/// An image edit / inpaint request sent to a cloud provider.
#[derive(Debug, Clone)]
pub struct ImageEditRequest {
    pub image: Image,
    /// White = regenerate, black = keep.
    pub mask: Option<Image>,
    pub prompt: String,
    pub model: Option<String>,
}

/// A BYOK image provider (OpenAI, Stability, fal.ai, Replicate, Gemini, or a declarative HTTP manifest).
pub trait Provider: Send + Sync {
    fn info(&self) -> ProviderInfo;
    fn edit_image(&self, req: &ImageEditRequest, api_key: &str) -> Result<Image>;
}

/// Gives generators access to providers without exposing API keys to them.
pub trait ProviderHub: Send + Sync {
    fn list_providers(&self) -> Vec<ProviderInfo>;
    fn edit_image(&self, provider_id: &str, req: &ImageEditRequest) -> Result<Image>;
}

/// Combined services handle carried by [`crate::RunContext`].
pub trait Services: Send + Sync {
    fn models(&self) -> &dyn ModelRuntime;
    fn providers(&self) -> &dyn ProviderHub;
}

/// Services stub for hosts without AI support.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoServices;

impl ModelRuntime for NoServices {
    fn list_models(&self) -> Vec<ModelInfo> {
        vec![]
    }
    fn is_installed(&self, _: &str) -> bool {
        false
    }
    fn run_model(&self, model_id: &str, _: Vec<(Option<String>, Tensor)>) -> Result<Vec<Tensor>> {
        Err(Error::Unavailable(format!("model runtime not available (model '{model_id}')")))
    }
}

impl ProviderHub for NoServices {
    fn list_providers(&self) -> Vec<ProviderInfo> {
        vec![]
    }
    fn edit_image(&self, provider_id: &str, _: &ImageEditRequest) -> Result<Image> {
        Err(Error::Unavailable(format!("provider '{provider_id}' not available")))
    }
}

impl Services for NoServices {
    fn models(&self) -> &dyn ModelRuntime {
        self
    }
    fn providers(&self) -> &dyn ProviderHub {
        self
    }
}
