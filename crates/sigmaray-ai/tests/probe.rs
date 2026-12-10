//! Manual probe of installed models: `SIGMARAY_PROBE=<model> cargo test -p sigmaray-ai --test probe -- --nocapture`.

use std::sync::Arc;

use sigmaray_ai::{InferenceBackend, ModelManager};
use sigmaray_sdk::Tensor;

#[test]
fn probe_model() {
    let Ok(id) = std::env::var("SIGMARAY_PROBE") else { return };
    let mgr = ModelManager::from_env();
    let path = mgr.resolve(&id).unwrap();
    let backend: Arc<dyn InferenceBackend> = sigmaray_ai::default_backend();
    let s = 64usize;
    for v in [0.0f32, 0.3, 0.6, 1.0] {
        let outs = backend.run(&id, &path, vec![(None, Tensor::new(vec![1, 3, s, s], vec![v; 3 * s * s]).unwrap())]).unwrap();
        for (i, o) in outs.iter().enumerate() {
            let (min, max) = o.data.iter().fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
            let mean = o.data.iter().sum::<f32>() / o.data.len() as f32;
            println!("input {v}: output {i} shape {:?} min {min:.4} max {max:.4} mean {mean:.4}", o.shape);
        }
    }
    println!("provider: {}", backend.provider());
}

#[test]
fn probe_generator() {
    let Ok(op) = std::env::var("SIGMARAY_PROBE_OP") else { return };
    sigmaray_ai::link();
    let reg = sigmaray_sdk::Registry::from_inventory();
    let g = reg.get(&op).unwrap();
    let services: Arc<dyn sigmaray_sdk::Services> = Arc::new(sigmaray_ai::AiServices::from_env());
    for cs in [sigmaray_core::ColorSpace::Srgb, sigmaray_core::ColorSpace::Linear] {
        let img = sigmaray_core::Image::filled(40, 40, 3, &[0.3, 0.3, 0.3]).with_color_space(cs);
        let mut ctx = sigmaray_sdk::RunContext::new().with_services(services.clone());
        let out = g.run(&mut ctx, sigmaray_sdk::Ports::single("image", img), serde_json::json!({})).unwrap();
        let o = out.image("image").unwrap();
        println!("{cs:?} 0.3 -> {:?} mean {:.4} dims {:?}", o.color_space, o.mean(), o.dims());
    }
}
