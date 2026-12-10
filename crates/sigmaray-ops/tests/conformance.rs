//! Runs the SDK conformance suite against every built-in generator.

use std::path::PathBuf;
use std::sync::Arc;

use sigmaray_sdk::testing::{Options, check};
use sigmaray_sdk::{Registry, RunContext};

fn registry() -> Arc<Registry> {
    sigmaray_ops::link();
    Arc::new(Registry::from_inventory())
}

/// Generators that need external services are only checked statically here.
fn needs_services(id: &str) -> bool {
    id.starts_with("ai.") || id.contains("byok")
}

#[test]
fn all_builtin_generators_conform() {
    let reg = registry();
    assert!(reg.len() >= 15, "expected built-in generators to be registered, found {}", reg.len());
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
    let cpu_reg = reg.clone();
    let mut failures = Vec::new();
    for g in reg.list() {
        let id = g.descriptor().id.clone();
        let opts = Options {
            size: 64,
            golden_dir: Some(golden.clone()),
            registry: Some(cpu_reg.clone()),
            // Golden images are produced on the CPU path so they are identical on every machine.
            context: Some(Arc::new(RunContext::new)),
            static_only: needs_services(&id),
        };
        let report = check(g.as_ref(), &opts);
        if !report.passed {
            failures.push(report.summary());
        }
    }
    assert!(failures.is_empty(), "conformance failures:\n{}", failures.join("\n"));
}

#[test]
fn aliases_resolve() {
    let reg = registry();
    for alias in ["height", "normal", "ao", "pack", "pbr"] {
        assert!(reg.get(alias).is_some(), "alias '{alias}' should resolve");
    }
    assert_eq!(reg.get("normal.from_height@1").unwrap().descriptor().version, 1);
    assert!(reg.get("normal.from_height@99").is_none());
}
