//! Loads third-party generators into a [`sigmaray_sdk::Registry`]:
//!
//! - declarative `generator.toml` files: WGSL compute shaders and ONNX models (no code),
//! - subprocess plugins speaking JSON-RPC over stdio (any language),
//! - sandboxed WebAssembly components (`wit/sigmaray-plugin.wit`).
//!
//! Every plugin declares the capabilities it needs (`gpu`, `ai-local`, `network`, `filesystem`) and
//! is only loaded once the user has approved them.

pub mod declarative;
pub mod manager;
pub mod manifest;
pub mod process;
pub mod scaffold;
pub mod wasm;

pub use manager::{InstalledPlugin, LoadReport, PluginManager, Scope, cap_str};
pub use manifest::{GeneratorManifest, PLUGIN_FILE, PluginKind, PluginManifest};
pub use scaffold::{TemplateKind, scaffold};
