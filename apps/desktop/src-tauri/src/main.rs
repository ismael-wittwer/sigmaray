//! Sigmaray desktop: a Tauri shell around the same in-process engine the CLI and agents use.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod media;

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use sigmaray_api::{Engine, EngineConfig};
use sigmaray_sdk::{CancelToken, Registry};

pub struct AppState {
    pub engine: Arc<Engine>,
    pub ai: Arc<sigmaray_ai::AiServices>,
    pub media: Arc<media::Media>,
    pub jobs: Mutex<HashMap<String, CancelToken>>,
    pub plugin_errors: Vec<(String, String)>,
}

pub type Shared = Arc<AppState>;

fn registry() -> (Registry, sigmaray_plugin_host::LoadReport) {
    sigmaray_ops::link();
    sigmaray_ai::link();
    sigmaray_bake::link();
    let mut r = Registry::from_inventory();
    let report = sigmaray_plugin_host::PluginManager::from_env().load_all(&mut r, &[]);
    (r, report)
}

fn main() {
    let filter = std::env::var("SIGMARAY_LOG").unwrap_or_else(|_| "warn,wgpu_hal=error,wgpu_core=error".into());
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_target(false).try_init();

    let (registry, report) = registry();
    let ai = Arc::new(sigmaray_ai::AiServices::from_env());
    let device = std::env::var("SIGMARAY_DEVICE").ok().and_then(|d| d.parse().ok()).unwrap_or_default();
    let engine = Engine::new(EngineConfig { device, registry: Some(registry), services: Some(ai.clone()), ..Default::default() });
    let media = Arc::new(media::Media::default());
    let state: Shared = Arc::new(AppState { engine, ai, media: media.clone(), jobs: Mutex::new(HashMap::new()), plugin_errors: report.errors.into_iter().collect() });

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .register_asynchronous_uri_scheme_protocol("sigmaray", move |_ctx, request, responder| {
            let media = media.clone();
            let path = request.uri().path().to_string();
            std::thread::spawn(move || {
                let r = media.serve(&path);
                let response = tauri::http::Response::builder()
                    .status(r.status)
                    .header("Content-Type", r.mime)
                    .header("Access-Control-Allow-Origin", "*")
                    .header("Cache-Control", if r.status == 200 { "max-age=31536000, immutable" } else { "no-store" })
                    .body(r.body.to_vec())
                    .expect("valid response");
                responder.respond(response);
            });
        })
        .invoke_handler(tauri::generate_handler![
            commands::info,
            commands::open_image,
            commands::open_mesh,
            commands::open_file,
            commands::run_job,
            commands::cancel_job,
            commands::pin_value,
            commands::recipe_text,
            commands::parse_recipe,
            commands::write_text,
            commands::read_text,
            commands::list_files,
            commands::save_export_preset,
            commands::delete_export_preset,
            commands::save_pack_profile,
            commands::delete_pack_profile,
            commands::models,
            commands::install_model,
            commands::remove_model,
            commands::providers,
            commands::set_key,
            commands::remove_key,
        ])
        .run(tauri::generate_context!())
        .expect("failed to start Sigmaray");
}
