//! `ai.*` generators against a fake inference backend, so they run without downloads or ONNX.

use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;

use sigmaray_ai::{AiServices, Catalog, CloudProviders, InferenceBackend, KeyStore, ModelManager};
use sigmaray_core::{ColorSpace, Error, Image, MapKind, Result};
use sigmaray_sdk::testing::{self, Options};
use sigmaray_sdk::{ImageEditRequest, NoServices, Ports, Provider, ProviderInfo, Registry, RunContext, Services, Tensor};

const DEPTH: &str = "depth-anything-v2-small";
const UPSCALE: &str = "swin2sr-realworld-x4";
const INPAINT: &str = "lama";

/// Depth = mean of the input channels, upscale = nearest neighbour x4, inpaint = flat grey (0..255).
struct FakeBackend;

impl InferenceBackend for FakeBackend {
    fn run(&self, model_id: &str, _path: &Path, inputs: Vec<(Option<String>, Tensor)>) -> Result<Vec<Tensor>> {
        let t = &inputs[0].1;
        let (c, h, w) = (t.shape[1], t.shape[2], t.shape[3]);
        let plane = h * w;
        Ok(vec![match model_id {
            DEPTH => {
                let data = (0..plane).map(|i| (0..c).map(|k| t.data[k * plane + i]).sum::<f32>() / c as f32).collect();
                Tensor::new(vec![1, h, w], data)?
            }
            UPSCALE => {
                let (oh, ow) = (h * 4, w * 4);
                let mut data = vec![0.0; c * oh * ow];
                for k in 0..c {
                    for y in 0..oh {
                        for x in 0..ow {
                            data[k * oh * ow + y * ow + x] = t.data[k * plane + (y / 4) * w + x / 4];
                        }
                    }
                }
                Tensor::new(vec![1, c, oh, ow], data)?
            }
            INPAINT => {
                assert_eq!(inputs.len(), 2, "inpaint takes image and mask");
                assert_eq!(inputs[1].1.shape, vec![1, 1, h, w]);
                Tensor::new(vec![1, 3, h, w], vec![128.0; 3 * plane])?
            }
            other => return Err(Error::other(format!("fake backend has no model '{other}'"))),
        }])
    }

    fn provider(&self) -> String {
        "fake".into()
    }
}

fn services(dir: &Path) -> Arc<dyn Services> {
    for id in [DEPTH, UPSCALE, INPAINT] {
        std::fs::create_dir_all(dir.join(id)).unwrap();
        std::fs::write(dir.join(id).join("model.onnx"), b"fake").unwrap();
    }
    let manager = Arc::new(ModelManager::new(dir.to_path_buf(), Catalog::builtin()));
    let keys = KeyStore::memory();
    keys.set("fake", "fake-key-1234").unwrap();
    let hub = CloudProviders::new(keys).with(Arc::new(FakeProvider));
    Arc::new(AiServices::new(manager, Arc::new(FakeBackend), Arc::new(hub)))
}

/// A cloud provider that paints everything red at twice the requested size.
struct FakeProvider;

thread_local! {
    /// Size of the last request made from this test's thread, and the number of requests.
    static LAST_CLOUD_SIZE: Cell<Option<(u32, u32)>> = const { Cell::new(None) };
    static CLOUD_CALLS: Cell<u32> = const { Cell::new(0) };
}

impl Provider for FakeProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "fake".into(),
            name: "Fake".into(),
            default_model: "red-1".into(),
            env_var: KeyStore::env_var("fake"),
            has_key: false,
            estimated_cost_usd: Some(0.05),
            homepage: String::new(),
        }
    }

    fn edit_image(&self, req: &ImageEditRequest, api_key: &str) -> Result<Image> {
        assert_eq!(api_key, "fake-key-1234");
        assert!(req.mask.is_some());
        LAST_CLOUD_SIZE.set(Some(req.image.dims()));
        CLOUD_CALLS.set(CLOUD_CALLS.get() + 1);
        let (w, h) = req.image.dims();
        Ok(Image::filled(w * 2, h * 2, 3, &[1.0, 0.0, 0.0]).with_color_space(ColorSpace::Srgb))
    }
}

fn registry() -> Registry {
    sigmaray_ai::link();
    Registry::from_inventory()
}

fn run(svc: &Arc<dyn Services>, op: &str, inputs: Ports, params: serde_json::Value) -> Result<Ports> {
    let reg = registry();
    let mut ctx = RunContext::new().with_services(svc.clone());
    reg.get(op).unwrap().run(&mut ctx, inputs, params)
}

#[test]
fn ai_generators_pass_conformance() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    let reg = registry();
    let ctx_svc = svc.clone();
    let opts = Options { size: 48, context: Some(Arc::new(move || RunContext::new().with_services(ctx_svc.clone()))), ..Default::default() };
    for op in ["ai.depth", "ai.upscale", "ai.inpaint", "seamless.ai_inpaint"] {
        testing::assert_conformance(reg.get(op).unwrap().as_ref(), &opts);
    }
    // Cloud ops refuse to run without an explicit provider, so only their contract is checked here.
    let static_opts = Options { static_only: true, ..Default::default() };
    for op in ["ai.cloud_inpaint", "seamless.cloud", "sky.cloud"] {
        testing::assert_conformance(reg.get(op).unwrap().as_ref(), &static_opts);
    }
}

#[test]
fn depth_is_a_non_color_map_at_input_size() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    let img = testing::sample_image(None, 60);
    let out = run(&svc, "ai.depth", Ports::single("image", img), serde_json::json!({})).unwrap();
    let d = out.image("depth").unwrap();
    assert_eq!(d.dims(), (60, 60));
    assert_eq!(d.kind, MapKind::Depth);
    assert_eq!(d.color_space, ColorSpace::NonColor);
    let (min, max) = d.data().iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    assert!(min >= 0.0 && max <= 1.0 && max - min > 0.1, "depth range {min}..{max}");
}

#[test]
fn upscale_keeps_color_space_and_brightness() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    for cs in [ColorSpace::Srgb, ColorSpace::Linear] {
        let img = Image::filled(24, 24, 3, &[0.3, 0.3, 0.3]).with_color_space(cs);
        let out = run(&svc, "ai.upscale", Ports::single("image", img), serde_json::json!({})).unwrap();
        let o = out.image("image").unwrap();
        assert_eq!(o.dims(), (96, 96));
        assert_eq!(o.color_space, cs);
        assert!((o.mean() - 0.3).abs() < 0.01, "{cs:?}: mean {}", o.mean());
    }
}

#[test]
fn upscale_keeps_alpha() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    let img = Image::filled(16, 16, 4, &[0.5, 0.5, 0.5, 0.25]).with_color_space(ColorSpace::Srgb);
    let out = run(&svc, "ai.upscale", Ports::single("image", img), serde_json::json!({})).unwrap();
    let o = out.image("image").unwrap();
    assert_eq!((o.dims(), o.channels()), ((64, 64), 4));
    assert!((o.pixel(10, 10)[3] - 0.25).abs() < 0.01);
}

#[test]
fn inpaint_only_changes_the_masked_area() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    let img = Image::filled(128, 128, 3, &[0.1, 0.1, 0.1]).with_color_space(ColorSpace::Srgb);
    let mask = Image::from_fn_gray(128, 128, |x, y| if (40..60).contains(&x) && (40..60).contains(&y) { 1.0 } else { 0.0 });
    let mut inputs = Ports::single("image", img);
    inputs.insert("mask", mask);
    let out = run(&svc, "ai.inpaint", inputs, serde_json::json!({"feather": 0.0})).unwrap();
    let o = out.image("image").unwrap();
    assert_eq!(o.color_space, ColorSpace::Srgb);
    assert!((o.pixel(50, 50)[0] - 128.0 / 255.0).abs() < 0.02, "filled {}", o.pixel(50, 50)[0]);
    assert!((o.pixel(5, 5)[0] - 0.1).abs() < 1e-4);
    assert!((o.pixel(120, 120)[0] - 0.1).abs() < 1e-4);
}

#[test]
fn inpaint_with_an_empty_mask_returns_the_input() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    let img = testing::sample_image(None, 32);
    let mut inputs = Ports::single("image", img.clone());
    inputs.insert("mask", Image::filled(32, 32, 1, &[0.0]));
    let out = run(&svc, "ai.inpaint", inputs, serde_json::json!({})).unwrap();
    assert_eq!(out.image("image").unwrap().data(), img.data());
}

#[test]
fn missing_models_explain_how_to_install_them() {
    let dir = tempfile::tempdir().unwrap();
    let manager = Arc::new(ModelManager::new(dir.path().to_path_buf(), Catalog::builtin()));
    let svc: Arc<dyn Services> = Arc::new(AiServices::new(manager, Arc::new(FakeBackend), Arc::new(NoServices)));
    let err = run(&svc, "ai.depth", Ports::single("image", testing::sample_image(None, 16)), serde_json::json!({})).unwrap_err();
    assert!(matches!(err, Error::Unavailable(_)), "{err}");
    assert!(err.to_string().contains("sigmaray models install depth-anything-v2-small"), "{err}");

    let err = run(&svc, "ai.depth", Ports::single("image", testing::sample_image(None, 16)), serde_json::json!({"model": "depth-anything-v2-large"})).unwrap_err();
    assert!(err.to_string().contains("not offered"), "{err}");
}

fn checker(size: u32) -> Image {
    Image::from_fn(size, size, 3, |x, y, px| {
        let v = if (x / 3 + y / 5) % 2 == 0 { 0.8 } else { 0.2 };
        px.copy_from_slice(&[v, v, v]);
    })
    .with_color_space(ColorSpace::Srgb)
}

#[test]
fn ai_seam_fill_only_repaints_the_seam_cross() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    let img = checker(96);
    let normal = Image::filled(96, 96, 3, &[0.5, 0.5, 1.0]).with_kind(MapKind::Normal);
    let mut inputs = Ports::single("image", img.clone());
    inputs.insert("normal", normal);
    let out = run(&svc, "seamless.ai_inpaint", inputs, serde_json::json!({"band": 0.1, "feather": 0.0})).unwrap();
    let o = out.image("image").unwrap();
    let mask = out.image("mask").unwrap();
    assert_eq!(o.dims(), (96, 96));
    // The seams sit on the tile borders: border pixels are repainted (flat grey), the centre is untouched.
    assert!(mask.pixel(0, 40)[0] > 0.5 && mask.pixel(40, 0)[0] > 0.5 && mask.pixel(48, 48)[0] < 0.5);
    assert!((o.pixel(0, 40)[0] - 128.0 / 255.0).abs() < 0.02, "seam pixel {}", o.pixel(0, 40)[0]);
    assert_eq!(o.pixel(48, 48), img.pixel(48, 48));
    // Companion normal maps come back unit length.
    let n = out.image("normal").unwrap();
    let p = n.pixel(0, 40);
    let v: Vec<f32> = p.iter().map(|c| c * 2.0 - 1.0).collect();
    assert!(((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() - 1.0).abs() < 0.02);
}

#[test]
fn cloud_ops_require_an_explicit_provider() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    for op in ["seamless.cloud", "ai.cloud_inpaint", "sky.cloud"] {
        let mut inputs = Ports::single("image", checker(32));
        inputs.insert("mask", Image::filled(32, 32, 1, &[1.0]));
        let err = run(&svc, op, inputs, serde_json::json!({})).unwrap_err();
        assert!(matches!(err, Error::InvalidParams(_)), "{op}: {err}");
        assert!(err.to_string().contains("fake (key set)"), "{op}: {err}");
    }
}

#[test]
fn cloud_inpaint_keeps_unmasked_pixels_and_reports_usage() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    let img = checker(40);
    let mut inputs = Ports::single("image", img.clone());
    inputs.insert("mask", Image::from_fn_gray(40, 40, |x, _| if x < 20 { 1.0 } else { 0.0 }));
    let out = run(&svc, "ai.cloud_inpaint", inputs, serde_json::json!({"provider": "fake"})).unwrap();
    let o = out.image("image").unwrap();
    assert_eq!(o.dims(), (40, 40));
    assert!(o.pixel(5, 5)[0] > 0.999 && o.pixel(5, 5)[1] < 0.001, "{:?}", o.pixel(5, 5));
    for y in 0..40 {
        for x in 20..40 {
            assert_eq!(o.pixel(x, y), img.pixel(x, y));
        }
    }
    let Some(sigmaray_sdk::Value::Json(u)) = out.get("usage") else { panic!("no usage") };
    assert_eq!(u["provider"], "fake");
    assert_eq!(u["model"], "red-1");
    assert_eq!(u["estimated_cost_usd"], 0.05);
}

#[test]
fn cloud_seamless_sends_a_bounded_image_and_only_changes_the_band() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    let img = checker(128);
    let out = run(&svc, "seamless.cloud", Ports::single("image", img.clone()), serde_json::json!({"provider": "fake", "max_size": 64, "band": 0.1})).unwrap();
    assert_eq!(LAST_CLOUD_SIZE.get(), Some((64, 64)));
    let o = out.image("image").unwrap();
    assert_eq!(o.dims(), (128, 128));
    // The band is only 3 px wide at the 64 px request size, so resampling softens it a little.
    assert!(o.pixel(0, 50)[0] > 0.9 && o.pixel(0, 50)[1] < 0.15, "seam pixel {:?}", o.pixel(0, 50));
    assert_eq!(o.pixel(64, 64), img.pixel(64, 64));
    assert!(out.get("usage").is_some());
}

fn usage(out: &Ports) -> serde_json::Value {
    let Some(sigmaray_sdk::Value::Json(u)) = out.get("usage") else { panic!("no usage") };
    u.clone()
}

#[test]
fn cloud_sky_paints_around_a_photo_view_by_view() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    CLOUD_CALLS.set(0);
    let photo = checker(64);
    let out = run(&svc, "sky.cloud", Ports::single("image", photo), serde_json::json!({"provider": "fake", "view_size": 256, "width": 256})).unwrap();
    let img = out.image("image").unwrap();
    let mask = out.image("mask").unwrap();
    assert_eq!((img.dims(), img.kind), ((256, 128), MapKind::Environment));
    assert_eq!(LAST_CLOUD_SIZE.get(), Some((256, 256)));
    // The photo stays in the middle, everything else (the back, the poles) is painted.
    assert_eq!(mask.get(128, 64, 0), 0.0);
    assert_eq!(mask.get(0, 64, 0), 1.0);
    let back = img.pixel(0, 64);
    assert!(back[0] > 0.99 && back[1] < 0.01, "{back:?}");
    assert!(img.pixel(128, 0)[0] > 0.99, "zenith painted");
    let u = usage(&out);
    let calls = u["calls"].as_u64().unwrap();
    assert_eq!(calls, CLOUD_CALLS.get() as u64);
    assert!((5..=10).contains(&calls), "{calls} calls");
    assert!((u["estimated_cost_usd"].as_f64().unwrap() - 0.05 * calls as f64).abs() < 1e-9);
}

#[test]
fn cloud_sky_stops_before_spending_over_budget() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    CLOUD_CALLS.set(0);
    let err = run(&svc, "sky.cloud", Ports::single("image", checker(64)), serde_json::json!({"provider": "fake", "view_size": 256, "width": 256, "max_calls": 2})).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)), "{err}");
    assert!(err.to_string().contains("max_calls"), "{err}");
    assert_eq!(CLOUD_CALLS.get(), 0, "no call was made");
}

#[test]
fn cloud_sky_repairs_a_panorama_seam_and_poles_in_hdr() {
    let dir = tempfile::tempdir().unwrap();
    let svc = services(dir.path());
    CLOUD_CALLS.set(0);
    let pano = Image::from_fn(256, 128, 3, |x, y, px| {
        let v = if (x / 8 + y / 8) % 2 == 0 { 4.0 } else { 0.5 };
        px.copy_from_slice(&[v, v, v]);
    })
    .with_kind(MapKind::Environment);
    let out = run(&svc, "sky.cloud", Ports::single("image", pano.clone()), serde_json::json!({"provider": "fake", "view_size": 256})).unwrap();
    let img = out.image("image").unwrap();
    assert_eq!(usage(&out)["calls"], 3, "one seam view and two pole views");
    assert_eq!(img.pixel(128, 64), pano.pixel(128, 64), "known pixels are untouched");
    // Painted pixels are brought back to the panorama's exposure.
    let seam = img.pixel(0, 64);
    assert!(seam[0] > 3.0 && seam[1] < 0.1, "{seam:?}");
}
