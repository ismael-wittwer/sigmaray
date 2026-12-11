//! The Sigmaray engine facade shared by the CLI, the MCP and HTTP servers and the desktop app.
//!
//! Everything a front-end can do goes through [`Engine`]: listing and describing ops, running a
//! single op or a whole recipe, background jobs with event streams, and the machine-readable
//! manifest / OpenAPI document generated from the registry.

mod docs;
mod engine;
pub mod http;
mod jobs;
pub mod mcp;
mod openapi;
mod pack_profiles;
mod presets;
mod profiles;
mod request;
mod summary;

pub use docs::ops_markdown;
pub use engine::{Engine, EngineConfig, OpRequest};
pub use jobs::{JobInfo, JobStatus};
pub use openapi::openapi;
pub use pack_profiles::{
    PACK_SOURCES, PackChannel, PackProfile, PackProfileReport, builtin_pack_profiles, delete_user_pack_profile, load_pack_profiles, pack_profiles, save_user_pack_profile,
    user_pack_profiles_dir,
};
pub use presets::{
    ExportPreset, NormalFormat, PresetMap, PresetReport, builtin_presets, delete_user_preset, export_presets, load_export_presets, save_user_preset, user_presets_dir,
};
pub use summary::{ExitCode, error_json, exit_code, summarize, value_summary};

pub use sigmaray_graph as graph;
pub use sigmaray_sdk as sdk;
