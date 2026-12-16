//! # Sigmaray generator SDK
//!
//! Every generator in Sigmaray — built-in or third-party — implements [`Generator`]. Once
//! registered, it is automatically exposed by the CLI, the MCP server, the HTTP API and the GUI.
//!
//! The quickest way to add one is [`TypedGenerator`] plus the [`generator`] attribute:
//!
//! ```ignore
//! use sigmaray_sdk::prelude::*;
//!
//! #[derive(Deserialize, Serialize, JsonSchema)]
//! #[serde(default)]
//! pub struct InvertParams {
//!     /// Strength of the effect.
//!     #[schemars(range(min = 0.0, max = 1.0))]
//!     pub amount: f32,
//! }
//! impl Default for InvertParams { fn default() -> Self { Self { amount: 1.0 } } }
//!
//! #[generator]
//! #[derive(Default)]
//! pub struct Invert;
//!
//! impl TypedGenerator for Invert {
//!     type Params = InvertParams;
//!     fn describe() -> GeneratorDescriptor {
//!         GeneratorDescriptor::new("image.invert", 1, "Invert", Category::Utility)
//!             .input(PortSpec::image("image").required())
//!             .output(PortSpec::image("image"))
//!     }
//!     fn run_typed(&self, ctx: &mut RunContext, inputs: &Ports, p: InvertParams) -> Result<Ports> {
//!         let img = inputs.image("image")?;
//!         Ok(Ports::single("image", img.map(|v| v + (1.0 - 2.0 * v) * p.amount)))
//!     }
//! }
//! ```

pub mod cloud;
mod context;
mod descriptor;
mod generator;
pub mod model;
pub mod process;
mod registry;
pub mod schema;
mod services;
pub mod testing;
mod value;

pub use cloud::CloudCall;
pub use context::{CancelToken, ProgressFn, RunContext};
pub use descriptor::{Capability, Category, Example, GeneratorDescriptor, PortSpec, PortType, Source};
pub use generator::{Generator, GeneratorRegistration, Typed, TypedGenerator};
pub use registry::Registry;
pub use services::{ImageEditRequest, ModelInfo, ModelRuntime, NoServices, Provider, ProviderHub, ProviderInfo, Services, Tensor};
pub use value::{Ports, Value};

pub use inventory;
pub use schemars;
pub use serde_json;
pub use sigmaray_core as core;
pub use sigmaray_core::{Error, Image, MapKind, Mesh, Result, Wrap};
pub use sigmaray_gpu as gpu;
pub use sigmaray_sdk_macros::generator;

inventory::collect!(GeneratorRegistration);

/// Version of the plugin API. Bumped on breaking changes to [`Generator`] or the plugin protocols.
pub const API_VERSION: u32 = 1;

pub mod prelude {
    pub use crate::{
        Capability, Category, Error, Generator, GeneratorDescriptor, Image, MapKind, Mesh, PortSpec, Ports, Result, RunContext, TypedGenerator, Value, Wrap, generator,
    };
    pub use schemars::JsonSchema;
    pub use serde::{Deserialize, Serialize};
    pub use sigmaray_core::imgproc;
}
