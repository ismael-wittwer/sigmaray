//! End-to-end tests for every plugin kind and for the plugin manager lifecycle.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;
use sigmaray_core::{Error, Image, MapKind};
use sigmaray_gpu::GpuContext;
use sigmaray_plugin_host::{PluginKind, PluginManager, PluginManifest, TemplateKind, scaffold};
use sigmaray_sdk::testing::{Options, check, sample_image};
use sigmaray_sdk::{Capability, Generator, Ports, Registry, RunContext, Value};

fn repo_plugins() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

fn manager(root: &Path) -> PluginManager {
    PluginManager::new(root.join("user"), None, root.join("config/plugins.json"), root.join("cache"))
}

fn options(gpu: Option<Arc<GpuContext>>) -> Options {
    sigmaray_ops::link();
    Options {
        size: 32,
        golden_dir: None,
        registry: Some(Arc::new(Registry::from_inventory())),
        context: Some(Arc::new(move || RunContext::new().with_gpu(gpu.clone()))),
        static_only: false,
    }
}

fn python_available() -> bool {
    std::process::Command::new("python").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn run_one(g: &dyn Generator, input: Image, params: serde_json::Value, mut ctx: RunContext) -> sigmaray_core::Result<Image> {
    let inputs = Ports::single(g.descriptor().inputs[0].name.clone(), input);
    let out = g.run(&mut ctx, inputs, params)?;
    match out.0.into_values().next() {
        Some(Value::Image(img)) => Ok(Image::clone(&img)),
        other => panic!("expected an image output, got {other:?}"),
    }
}

#[test]
fn every_template_scaffolds_a_valid_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    for name in TemplateKind::ALL {
        let kind: TemplateKind = name.parse().unwrap();
        let dir = tmp.path().join(name);
        let files = scaffold(kind, "acme.sample", &dir, None).unwrap();
        assert!(!files.is_empty());
        let m = PluginManifest::load(&dir).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        assert_eq!(m.plugin.id, "acme.sample");
        if m.plugin.kind == PluginKind::Declarative {
            let p = manager(tmp.path()).load_dev(&dir).unwrap();
            let gens = manager(tmp.path()).instantiate(&p).unwrap();
            assert_eq!(gens.len(), 1);
            assert_eq!(gens[0].descriptor().id, "acme.sample");
        }
    }
    // Scaffolding never overwrites a non-empty folder.
    let err = scaffold(TemplateKind::Wgsl, "acme.sample", &tmp.path().join("wgsl"), None).unwrap_err();
    assert!(matches!(err, Error::OutputExists(_)));
    assert!(scaffold(TemplateKind::Wgsl, "Bad Id", &tmp.path().join("bad"), None).is_err());
}

#[test]
fn manager_install_approve_disable_remove() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    scaffold(TemplateKind::Wgsl, "acme.contrast", &src, None).unwrap();
    let mgr = manager(tmp.path());

    let installed = mgr.install(&src, false, &[], false).unwrap();
    assert_eq!(installed.pending_approval, vec![Capability::Gpu]);
    let mut reg = Registry::new();
    let report = mgr.load_into(&mut reg);
    assert!(report.skipped["acme.contrast"].contains("not approved"), "{report:?}");
    assert!(reg.get("acme.contrast").is_none());

    assert!(mgr.approve("acme.contrast", &[Capability::Network]).is_err(), "undeclared capabilities cannot be approved");
    let approved = mgr.approve("acme.contrast", &[Capability::Gpu]).unwrap();
    assert!(approved.pending_approval.is_empty());
    let mut reg = Registry::new();
    let report = mgr.load_into(&mut reg);
    assert_eq!(report.loaded["acme.contrast"], vec!["acme.contrast@1".to_string()]);
    assert!(reg.get("acme.contrast").is_some());

    mgr.set_enabled("acme.contrast", false).unwrap();
    let mut reg = Registry::new();
    assert_eq!(mgr.load_into(&mut reg).skipped["acme.contrast"], "disabled");

    // Reinstalling keeps approvals; removing forgets them.
    mgr.set_enabled("acme.contrast", true).unwrap();
    assert!(mgr.install(&src, false, &[], false).unwrap().pending_approval.is_empty());
    mgr.remove("acme.contrast").unwrap();
    assert!(matches!(mgr.get("acme.contrast"), Err(Error::NotFound(_))));
}

#[test]
fn subprocess_plugins_need_network_and_filesystem_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("py");
    scaffold(TemplateKind::Python, "acme.invert", &src, None).unwrap();
    let mgr = manager(tmp.path());
    let p = mgr.install(&src, false, &[], false).unwrap();
    assert_eq!(p.pending_approval, vec![Capability::Network, Capability::Filesystem]);
    assert!(mgr.load_into(&mut Registry::new()).skipped.contains_key("acme.invert"));
    mgr.approve("acme.invert", &[Capability::Network, Capability::Filesystem]).unwrap();
    assert!(mgr.get("acme.invert").unwrap().pending_approval.is_empty());

    // Sandboxed WASM components with no declared capabilities need no approval.
    let wasm = tmp.path().join("wasm");
    scaffold(TemplateKind::Wasm, "acme.posterize", &wasm, None).unwrap();
    assert!(mgr.install(&wasm, false, &[], false).unwrap().pending_approval.is_empty());
}

#[test]
fn generators_must_declare_their_capabilities() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    scaffold(TemplateKind::Wgsl, "acme.sneaky", &dir, None).unwrap();
    let manifest = std::fs::read_to_string(dir.join("sigmaray-plugin.toml")).unwrap();
    std::fs::write(dir.join("sigmaray-plugin.toml"), manifest.replace(r#"capabilities = ["gpu"]"#, "capabilities = []")).unwrap();
    let mgr = manager(tmp.path());
    let p = mgr.load_dev(&dir).unwrap();
    let err = mgr.load_plugin(&p, &mut Registry::new()).unwrap_err();
    assert!(err.to_string().contains("capability 'gpu'"), "{err}");
}

#[test]
fn wgsl_plugin_conforms_and_matches_its_formula() {
    let Some(gpu) = GpuContext::for_tests() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path());
    let p = mgr.load_dev(&repo_plugins().join("wgsl-contrast")).unwrap();
    let gens = mgr.instantiate(&p).unwrap();
    let report = check(gens[0].as_ref(), &options(Some(gpu.clone())));
    assert!(report.passed, "{}", report.summary());

    let ctx = || RunContext::new().with_gpu(Some(gpu.clone()));
    let input = sample_image(Some(MapKind::Height), 16);
    let out = run_one(gens[0].as_ref(), input.clone(), json!({ "amount": 2.0 }), ctx()).unwrap();
    for (a, b) in input.data().iter().step_by(input.channels() as usize).zip(out.data().iter().step_by(out.channels() as usize)) {
        let expected = ((a - 0.5) * 2.0 + 0.5).clamp(0.0, 1.0);
        assert!((expected - b).abs() < 1e-4, "contrast({a}) = {b}, expected {expected}");
    }

    // Without a GPU, declarative WGSL generators report Unavailable rather than failing obscurely.
    let err = run_one(gens[0].as_ref(), input, json!({}), RunContext::new()).unwrap_err();
    assert!(matches!(err, Error::Unavailable(_)), "{err}");
}

#[test]
fn python_process_plugin_conforms() {
    if !python_available() {
        eprintln!("skipping: python not on PATH");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path());
    let p = mgr.load_dev(&repo_plugins().join("python-invert")).unwrap();
    let gens = mgr.instantiate(&p).unwrap();
    assert_eq!(gens[0].descriptor().id, "examples.invert");
    let report = check(gens[0].as_ref(), &options(None));
    assert!(report.passed, "{}", report.summary());

    let input = sample_image(Some(MapKind::Height), 8);
    let out = run_one(gens[0].as_ref(), input.clone(), json!({}), RunContext::new()).unwrap();
    assert_eq!((out.width(), out.height()), (8, 8));
    assert!((out.data()[0] - (1.0 - input.data()[0])).abs() < 1e-6);

    // Descriptions are cached, so a second instantiate does not need to launch the plugin.
    assert!(tmp.path().join("cache/examples.invert.json").is_file());
}

#[test]
fn process_plugin_errors_keep_their_codes() {
    if !python_available() {
        eprintln!("skipping: python not on PATH");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path());
    let p = mgr.load_dev(&repo_plugins().join("python-invert")).unwrap();
    let gens = mgr.instantiate(&p).unwrap();
    let err = run_one(gens[0].as_ref(), sample_image(None, 8), json!({ "nope": 1 }), RunContext::new()).unwrap_err();
    assert!(matches!(err, Error::InvalidParams(_)), "{err:?}");
}

#[test]
fn rust_process_plugin_conforms_when_built() {
    let dir = repo_plugins().join("rust-terrace");
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path());
    let p = mgr.load_dev(&dir).unwrap();
    let gens = match mgr.instantiate(&p) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("skipping: build plugins/rust-terrace first ({e})");
            return;
        }
    };
    let report = check(gens[0].as_ref(), &options(None));
    assert!(report.passed, "{}", report.summary());
}

#[test]
fn wasm_plugin_conforms_when_built() {
    let dir = repo_plugins().join("wasm-posterize");
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path());
    let p = mgr.load_dev(&dir).unwrap();
    let gens = match mgr.instantiate(&p) {
        Ok(g) => g,
        Err(Error::Unavailable(e)) => {
            eprintln!("skipping: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let g = gens[0].as_ref();
    let report = check(g, &options(None));
    assert!(report.passed, "{}", report.summary());

    let input = sample_image(Some(MapKind::Height), 16);
    let out = run_one(g, input, json!({ "levels": 2 }), RunContext::new()).unwrap();
    assert!(out.data().iter().all(|v| *v == 0.0 || *v == 1.0), "two levels expected");
}
