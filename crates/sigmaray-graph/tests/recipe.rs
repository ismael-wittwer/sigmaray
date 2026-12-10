use std::sync::Arc;

use sigmaray_graph::{Cache, Executor, Overwrite, Recipe, RunOptions};
use sigmaray_sdk::testing::sample_image;
use sigmaray_sdk::{MapKind, Registry};

fn setup() -> (tempfile::TempDir, Executor, Arc<Cache>) {
    sigmaray_ops::link();
    let dir = tempfile::tempdir().unwrap();
    let img = sample_image(Some(MapKind::BaseColor), 64);
    sigmaray_io::save_image(&img, dir.path().join("color.png"), Default::default()).unwrap();
    let cache = Arc::new(Cache::default());
    let exec = Executor::new(Arc::new(Registry::from_inventory()), cache.clone());
    (dir, exec, cache)
}

const RECIPE: &str = r#"
name = "test"

[inputs]
color = "color.png"

[[nodes]]
id = "height"
op = "height.from_color@1"
inputs = { image = "color" }
params = { fine = 0.5 }

[[nodes]]
id = "normal"
op = "normal"
inputs = { height = "height" }

[[nodes]]
id = "ao"
op = "ao.from_height"
inputs = { height = "height.height" }

[[outputs]]
from = "normal.normal"
path = "out/{name}_{port}.png"

[[outputs]]
from = "ao"
path = "out/{name}_ao.{ext}"
"#;

#[test]
fn runs_recipe_and_writes_outputs() {
    let (dir, exec, cache) = setup();
    let recipe = Recipe::parse(RECIPE, false).unwrap();
    let opts = RunOptions { base_dir: dir.path().to_path_buf(), ..Default::default() };
    let res = exec.run(&recipe, &opts).unwrap();
    assert_eq!(res.plan.levels.len(), 2, "height first, then normal + ao in parallel");
    assert_eq!(res.written.len(), 2);
    assert!(dir.path().join("out/test_normal.png").exists());
    assert!(dir.path().join("out/test_ao.png").exists());
    assert!(res.nodes.iter().all(|n| !n.cached));

    // Second run hits the cache; existing outputs are an error unless overwrite is set.
    let err = exec.run(&recipe, &opts).err().unwrap();
    assert_eq!(err.code(), "output_exists");
    let res2 = exec.run(&recipe, &RunOptions { overwrite: Overwrite::Replace, ..opts }).unwrap();
    assert!(res2.nodes.iter().all(|n| n.cached));
    assert!(cache.stats().2 >= 3);
}

#[test]
fn rejects_unknown_params_and_ports() {
    let (_dir, exec, _) = setup();
    let bad = RECIPE.replace("fine = 0.5", "fien = 0.5");
    let err = exec.plan(&Recipe::parse(&bad, false).unwrap()).err().unwrap();
    assert_eq!(err.code(), "invalid_params");
    assert!(err.to_string().contains("fien"));

    let bad = RECIPE.replace("inputs = { height = \"height\" }", "inputs = { heigth = \"height\" }");
    let err = exec.plan(&Recipe::parse(&bad, false).unwrap()).err().unwrap();
    assert!(err.to_string().contains("no input 'heigth'"));
}

#[test]
fn detects_cycles() {
    let (_dir, exec, _) = setup();
    let r = r#"
[[nodes]]
id = "a"
op = "normal.blend"
inputs = { base = "b", detail = "b" }
[[nodes]]
id = "b"
op = "normal.blend"
inputs = { base = "a", detail = "a" }
"#;
    let err = exec.plan(&Recipe::parse(r, false).unwrap()).err().unwrap();
    assert!(err.to_string().contains("cycle"));
}

#[test]
fn preview_downscales_and_skips_writing() {
    let (dir, exec, _) = setup();
    let recipe = Recipe::parse(RECIPE, false).unwrap();
    let opts = RunOptions { base_dir: dir.path().to_path_buf(), preview_size: Some(32), ..Default::default() };
    let res = exec.run(&recipe, &opts).unwrap();
    assert!(res.written.is_empty());
    match &res.values["normal.normal"] {
        sigmaray_sdk::Value::Image(i) => assert_eq!(i.width(), 32),
        _ => panic!(),
    }
}

#[test]
fn disabled_nodes_pass_their_input_through() {
    let (dir, exec, _) = setup();
    let mut recipe = Recipe::parse(RECIPE, false).unwrap();
    recipe.nodes[0].enabled = false;
    let plan = exec.plan(&recipe).unwrap();
    assert_eq!(plan.levels, vec![vec!["normal".to_string(), "ao".to_string()]]);
    let opts = RunOptions { base_dir: dir.path().to_path_buf(), write_outputs: false, ..Default::default() };
    exec.run(&recipe, &opts).unwrap();
}

#[test]
fn recipe_roundtrips_and_has_schema() {
    let recipe = Recipe::parse(RECIPE, false).unwrap();
    let again = Recipe::parse(&recipe.to_toml().unwrap(), false).unwrap();
    assert_eq!(recipe, again);
    let json = Recipe::parse(&recipe.to_json().unwrap(), true).unwrap();
    assert_eq!(recipe, json);
    assert!(Recipe::json_schema().get("properties").is_some());
}
