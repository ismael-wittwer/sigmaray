// Runs the Sigmaray conformance suite against the generator in-process.
#[path = "../src/main.rs"]
#[allow(dead_code)]
mod plugin;

#[test]
fn conformance() {
    let registry = sigmaray_sdk::Registry::from_inventory();
    for g in registry.list() {
        sigmaray_sdk::testing::assert_conformance(g.as_ref(), &Default::default());
    }
}
