//! Conformance test harness for generators.
//!
//! [`check`] runs a generator through schema, determinism, cancellation, tiling-seam and
//! golden-image checks. Built-in generators and plugins use the same suite
//! (`sigmaray plugin test` runs it from the CLI).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use sigmaray_core::{Image, MapKind, Mesh};

use crate::{CancelToken, Generator, PortType, Ports, Registry, RunContext, Value};

#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    pub name: String,
    pub passed: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub generator: String,
    pub passed: bool,
    pub checks: Vec<CheckResult>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut s = format!("{}: {}\n", self.generator, if self.passed { "PASS" } else { "FAIL" });
        for c in &self.checks {
            s.push_str(&format!("  [{}] {}{}\n", if c.passed { "ok" } else { "FAIL" }, c.name, if c.message.is_empty() { String::new() } else { format!(" - {}", c.message) }));
        }
        s
    }
}

#[derive(Clone)]
pub struct Options {
    /// Edge length of synthetic test images.
    pub size: u32,
    /// Directory holding golden images (`<id>__<port>.png`). Set `SIGMARAY_BLESS=1` to (re)write them.
    pub golden_dir: Option<PathBuf>,
    pub registry: Option<Arc<Registry>>,
    pub context: Option<Arc<dyn Fn() -> RunContext + Send + Sync>>,
    /// Skip the run-based checks (e.g. generators that need models or network access).
    pub static_only: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { size: 64, golden_dir: None, registry: None, context: None, static_only: false }
    }
}

impl Options {
    fn ctx(&self) -> RunContext {
        let mut c = match &self.context {
            Some(f) => f(),
            None => RunContext::new(),
        };
        if let Some(r) = &self.registry {
            c = c.with_registry(r.clone());
        }
        c
    }
}

/// A deterministic, perfectly tileable test texture.
pub fn tileable_pattern(size: u32, phase: f32) -> Image {
    use std::f32::consts::TAU;
    Image::from_fn_gray(size, size, |x, y| {
        let (u, v) = (x as f32 / size as f32, y as f32 / size as f32);
        let a = (TAU * (u * 2.0 + phase)).sin() * 0.25;
        let b = (TAU * (v * 3.0 + u)).cos() * 0.15;
        let c = (TAU * (u * 5.0 - v * 4.0)).sin() * 0.08;
        (0.5 + a + b + c).clamp(0.0, 1.0)
    })
}

/// Synthetic input for an image port, chosen by map kind.
pub fn sample_image(kind: Option<MapKind>, size: u32) -> Image {
    let h = tileable_pattern(size, 0.0);
    match kind.unwrap_or(MapKind::BaseColor) {
        MapKind::BaseColor | MapKind::Albedo | MapKind::Generic | MapKind::VertexColor => {
            let g = tileable_pattern(size, 0.33);
            let b = tileable_pattern(size, 0.66);
            Image::stack(&[&h, &g, &b]).unwrap().with_kind(MapKind::BaseColor)
        }
        MapKind::Normal | MapKind::ObjectNormal | MapKind::BentNormal => {
            let (dx, dy) = sigmaray_core::imgproc::gradient(&h, sigmaray_core::imgproc::GradientKernel::Sobel, sigmaray_core::Wrap::Repeat);
            Image::from_fn(size, size, 3, |x, y, px| {
                let n = glam_like_normalize(-dx.get(x, y, 0) * 8.0, dy.get(x, y, 0) * 8.0, 1.0);
                px[0] = n.0 * 0.5 + 0.5;
                px[1] = n.1 * 0.5 + 0.5;
                px[2] = n.2 * 0.5 + 0.5;
            })
            .with_kind(MapKind::Normal)
        }
        k => h.with_kind(k),
    }
}

fn glam_like_normalize(x: f32, y: f32, z: f32) -> (f32, f32, f32) {
    let l = (x * x + y * y + z * z).sqrt().max(1e-8);
    (x / l, y / l, z / l)
}

/// Inputs for every required port (and optional image ports) of a generator.
pub fn sample_inputs(g: &dyn Generator, size: u32) -> Ports {
    let mut p = Ports::new();
    let inputs = &g.descriptor().inputs;
    // Generators whose image inputs are all optional (e.g. channel packing) get every image port filled.
    let fill_optional_images = !inputs.iter().any(|i| i.required && i.ty == PortType::Image);
    for port in inputs {
        if !port.required && !(fill_optional_images && port.ty == PortType::Image) {
            continue;
        }
        let v: Value = match port.ty {
            PortType::Image => {
                let mut img = sample_image(port.kind, size);
                if let Some(c) = port.channels {
                    img = img.to_channels(c);
                }
                img.into()
            }
            PortType::Mesh => Mesh::plane(4).into(),
            PortType::Scalar => Value::Scalar(1.0),
            PortType::Text => Value::Text("test".into()),
            PortType::Json => Value::Json(serde_json::json!({})),
        };
        p.insert(port.name.clone(), v);
    }
    p
}

fn pass(name: &str) -> CheckResult {
    CheckResult { name: name.into(), passed: true, message: String::new() }
}
fn fail(name: &str, msg: impl Into<String>) -> CheckResult {
    CheckResult { name: name.into(), passed: false, message: msg.into() }
}

/// Run the full conformance suite against a generator.
pub fn check(g: &dyn Generator, opts: &Options) -> Report {
    let d = g.descriptor();
    let mut checks = Vec::new();

    checks.push(match d.validate() {
        Ok(()) => pass("descriptor"),
        Err(e) => fail("descriptor", e),
    });

    let schema = g.params_schema();
    let schema_ok = schema.is_object() && (schema.get("type").and_then(|t| t.as_str()) == Some("object") || schema.get("properties").is_some());
    checks.push(if schema_ok { pass("params schema") } else { fail("params schema", "params schema must describe an object") });

    let defaults = g.default_params();
    let unknown = serde_json::json!({ "__definitely_not_a_param__": 1 });

    if !opts.static_only {
        let inputs = sample_inputs(g, opts.size);

        // Default params must run and produce every declared output.
        let first = g.run(&mut opts.ctx(), inputs.clone(), defaults.clone());
        match &first {
            Ok(out) => {
                let missing: Vec<&str> = d.outputs.iter().filter(|p| p.required && !out.contains(&p.name)).map(|p| p.name.as_str()).collect();
                let wrong: Vec<String> = out.iter().filter_map(|(k, v)| d.output_port(k).filter(|p| p.ty != v.port_type()).map(|_| k.clone())).collect();
                let undeclared: Vec<&String> = out.iter().map(|(k, _)| k).filter(|k| d.output_port(k).is_none()).collect();
                if !missing.is_empty() {
                    checks.push(fail("run with defaults", format!("missing outputs {missing:?}")));
                } else if !wrong.is_empty() {
                    checks.push(fail("run with defaults", format!("outputs with wrong type {wrong:?}")));
                } else if !undeclared.is_empty() {
                    checks.push(fail("run with defaults", format!("undeclared outputs {undeclared:?}")));
                } else if out.is_empty() {
                    checks.push(fail("run with defaults", "no outputs produced"));
                } else {
                    checks.push(pass("run with defaults"));
                }
            }
            Err(e) => checks.push(fail("run with defaults", e.to_string())),
        }

        // Unknown params must be rejected (agents rely on loud failures for typos).
        checks.push(match g.run(&mut opts.ctx(), inputs.clone(), unknown) {
            Err(sigmaray_core::Error::InvalidParams(_)) => pass("rejects unknown params"),
            Err(e) => fail("rejects unknown params", format!("expected invalid_params error, got: {e}")),
            Ok(_) => fail("rejects unknown params", "unknown params were silently accepted"),
        });

        if let Ok(out) = &first {
            if d.deterministic {
                checks.push(match g.run(&mut opts.ctx(), inputs.clone(), defaults.clone()) {
                    Ok(again) => {
                        let diff: Vec<&String> = out.iter().filter(|(k, v)| again.get(k).map(|a| a.content_hash()) != Some(v.content_hash())).map(|(k, _)| k).collect();
                        if diff.is_empty() { pass("deterministic") } else { fail("deterministic", format!("outputs differ between runs: {diff:?}")) }
                    }
                    Err(e) => fail("deterministic", e.to_string()),
                });
            }

            if d.preserves_tiling {
                let mut worst = String::new();
                for (k, v) in out.iter() {
                    if let Value::Image(img) = v {
                        let r = seam_ratio(img);
                        if r > 4.0 {
                            worst = format!("output '{k}' has a visible seam (edge/interior ratio {r:.2})");
                        }
                    }
                }
                checks.push(if worst.is_empty() { pass("preserves tiling") } else { fail("preserves tiling", worst) });
            }

            if let Some(dir) = &opts.golden_dir {
                checks.push(golden_check(d.id.as_str(), out, dir));
            }
        }

        // A cancelled job must stop with `Cancelled`.
        let token = CancelToken::new();
        token.cancel();
        checks.push(match g.run(&mut opts.ctx().with_cancel(token), inputs, defaults) {
            Err(sigmaray_core::Error::Cancelled) => pass("honours cancellation"),
            Err(e) => fail("honours cancellation", format!("expected cancelled, got: {e}")),
            Ok(_) => fail("honours cancellation", "ran to completion after cancellation"),
        });
    }

    let passed = checks.iter().all(|c| c.passed);
    Report { generator: d.versioned_id(), passed, checks }
}

/// Ratio of the mean wrap-around edge difference to the mean interior neighbour difference.
/// Values near 1 mean the image tiles without a seam.
pub fn seam_ratio(img: &Image) -> f32 {
    let (w, h) = img.dims();
    if w < 4 || h < 4 {
        return 1.0;
    }
    let ch = img.channels() as usize;
    let mut edge = 0.0f64;
    let mut interior = 0.0f64;
    let mut n_edge = 0usize;
    let mut n_int = 0usize;
    for y in 0..h {
        for c in 0..ch {
            edge += (img.get(w - 1, y, c) - img.get(0, y, c)).abs() as f64;
            n_edge += 1;
            for x in 0..w - 1 {
                interior += (img.get(x + 1, y, c) - img.get(x, y, c)).abs() as f64;
                n_int += 1;
            }
        }
    }
    for x in 0..w {
        for c in 0..ch {
            edge += (img.get(x, h - 1, c) - img.get(x, 0, c)).abs() as f64;
            n_edge += 1;
        }
    }
    let e = edge / n_edge as f64;
    let i = interior / n_int as f64;
    if i < 1e-6 {
        return if e < 1e-4 { 1.0 } else { 100.0 };
    }
    (e / i) as f32
}

fn golden_check(id: &str, out: &Ports, dir: &Path) -> CheckResult {
    let bless = std::env::var("SIGMARAY_BLESS").is_ok_and(|v| v == "1");
    let mut msgs = Vec::new();
    for (port, v) in out.iter() {
        let Value::Image(img) = v else { continue };
        let path = dir.join(format!("{}__{}.png", id.replace('.', "_"), port));
        let display = sigmaray_io::display_image(img);
        if bless || !path.exists() {
            if !bless {
                msgs.push(format!("no golden for '{port}' (run with SIGMARAY_BLESS=1 to create)"));
                continue;
            }
            let mut save = display.clone();
            save.kind = MapKind::Generic;
            save.color_space = sigmaray_core::ColorSpace::NonColor;
            if let Err(e) = sigmaray_io::save_image(&save, &path, sigmaray_io::SaveOptions { bit_depth: Some(sigmaray_core::BitDepth::U16), quality: 95 }) {
                msgs.push(format!("failed to write golden: {e}"));
            }
            continue;
        }
        match sigmaray_io::load_image(&path, Some(MapKind::Generic)) {
            Ok(golden) => {
                let golden = golden.to_channels(display.channels());
                if golden.dims() != display.dims() {
                    msgs.push(format!("'{port}' size differs from golden"));
                    continue;
                }
                let psnr = psnr(&display, &golden);
                if psnr < 40.0 {
                    msgs.push(format!("'{port}' differs from golden (PSNR {psnr:.1} dB < 40 dB)"));
                }
            }
            Err(e) => msgs.push(format!("cannot read golden for '{port}': {e}")),
        }
    }
    if msgs.is_empty() { pass("golden images") } else { fail("golden images", msgs.join("; ")) }
}

/// Peak signal-to-noise ratio in dB for 0..1 images.
pub fn psnr(a: &Image, b: &Image) -> f32 {
    let mse: f64 = a.data().iter().zip(b.data()).map(|(x, y)| ((x.clamp(0.0, 1.0) - y.clamp(0.0, 1.0)) as f64).powi(2)).sum::<f64>() / a.data().len().max(1) as f64;
    if mse <= 1e-12 { 100.0 } else { (10.0 * (1.0 / mse).log10()) as f32 }
}

/// Panic with a readable report if a generator fails conformance. For use in `#[test]`s.
pub fn assert_conformance(g: &dyn Generator, opts: &Options) {
    let r = check(g, opts);
    assert!(r.passed, "{}", r.summary());
}
