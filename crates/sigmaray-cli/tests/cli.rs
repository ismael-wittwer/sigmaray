use std::process::Command;

use serde_json::Value;

fn sigmaray(args: &[&str], cwd: &std::path::Path) -> (i32, Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sigmaray"))
        .args(args)
        .current_dir(cwd)
        .env("SIGMARAY_DEVICE", "cpu")
        .env("SIGMARAY_PLUGIN_DIR", cwd.join(".test-plugins"))
        .env("SIGMARAY_CONFIG_DIR", cwd.join(".test-config"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let json = serde_json::from_str(&stdout).unwrap_or(Value::Null);
    (out.status.code().unwrap_or(-1), json, stdout + &String::from_utf8_lossy(&out.stderr))
}

fn write_color(dir: &std::path::Path) {
    let img = sigmaray_sdk_sample();
    sigmaray_io::save_image(&img, dir.join("rock.png"), Default::default()).unwrap();
}

fn sigmaray_sdk_sample() -> sigmaray_core::Image {
    sigmaray_core::Image::from_fn(64, 64, 3, |x, y, px| {
        for (c, v) in px.iter_mut().enumerate() {
            *v = ((x * 7 + y * 3 + c as u32 * 11) % 64) as f32 / 63.0;
        }
    })
    .with_kind(sigmaray_core::MapKind::BaseColor)
}

#[test]
fn op_commands_and_exit_codes() {
    let dir = tempfile::tempdir().unwrap();
    write_color(dir.path());
    let d = dir.path();

    let (code, v, log) = sigmaray(&["height", "rock.png", "--json", "--fine", "0.8", "--tileable"], d);
    assert_eq!(code, 0, "{log}");
    assert_eq!(v["outputs"][0]["path"].as_str().unwrap().replace('\\', "/").rsplit('/').next().unwrap(), "rock_height.png");

    let (code, v, _) = sigmaray(&["height", "rock.png", "--json"], d);
    assert_eq!(code, 4);
    assert_eq!(v["error"]["code"], "output_exists");
    let (code, _, log) = sigmaray(&["height", "rock.png", "--json", "--overwrite"], d);
    assert_eq!(code, 0, "{log}");

    let (code, v, _) = sigmaray(&["normal.from_height", "--json"], d);
    assert_eq!(code, 2, "missing required input");
    assert!(v["error"]["message"].as_str().unwrap().contains("height"));

    let (code, v, _) = sigmaray(&["normal", "rock_height.png", "--json", "--strenght", "2"], d);
    assert_eq!(code, 2);
    assert_eq!(v["error"]["code"], "usage");

    let (code, v, _) = sigmaray(&["normal", "missing.png", "--json"], d);
    assert_eq!(code, 3, "{v}");

    let (code, v, log) = sigmaray(&["normal", "rock_height.png", "--json", "--format", "directx", "--ext", "tif", "-o", "maps", "--set", "strength=3"], d);
    assert_eq!(code, 0, "{log}");
    assert!(v["outputs"][0]["path"].as_str().unwrap().ends_with("rock_height_normal.tif"));
    assert!(d.join("maps").join("rock_height_normal.tif").exists());
}

#[test]
fn discovery_and_recipes() {
    let dir = tempfile::tempdir().unwrap();
    write_color(dir.path());
    let d = dir.path();

    let (code, v, _) = sigmaray(&["ops", "list", "--json"], d);
    assert_eq!(code, 0);
    assert!(v["ops"].as_array().unwrap().len() > 15);
    let (_, v, _) = sigmaray(&["ops", "describe", "ao", "--json"], d);
    assert_eq!(v["id"], "ao.from_height");
    let (_, v, _) = sigmaray(&["schema", "recipe"], d);
    assert!(v["properties"]["nodes"].is_object());
    let (_, v, _) = sigmaray(&["manifest"], d);
    assert!(v["exit_codes"].as_array().unwrap().len() == 9);

    std::fs::write(
        d.join("r.toml"),
        r#"
name = "rock"
[inputs]
color = "rock.png"
[[nodes]]
id = "pbr"
op = "pbr"
inputs = { image = "color" }
params = { pack = "unreal_orm" }
[[outputs]]
from = "pbr.normal"
path = "out/{name}_n.png"
[[outputs]]
from = "pbr.packed"
path = "out/{name}_orm.png"
"#,
    )
    .unwrap();
    let (code, v, log) = sigmaray(&["run", "r.toml", "--dry-run", "--json"], d);
    assert_eq!(code, 0, "{log}");
    assert_eq!(v["plan"]["levels"][0][0], "pbr");
    let (code, v, log) = sigmaray(&["run", "r.toml", "--json", "--set", "pbr.seed=3"], d);
    assert_eq!(code, 2, "unknown param via --set is a usage error: {log}");
    assert_eq!(v["error"]["code"], "invalid_params");
    let (code, v, log) = sigmaray(&["run", "r.toml", "--json"], d);
    assert_eq!(code, 0, "{log}");
    assert_eq!(v["outputs"].as_array().unwrap().len(), 2);
    assert!(d.join("out/rock_orm.png").exists());

    let tex = d.join("textures");
    std::fs::create_dir_all(&tex).unwrap();
    for name in ["brick.png", "moss.jpg"] {
        sigmaray_io::save_image(&sigmaray_sdk_sample(), tex.join(name), Default::default()).unwrap();
    }
    std::fs::write(tex.join("notes.txt"), "ignored").unwrap();
    let (code, v, log) = sigmaray(&["batch", "r.toml", "textures", "-o", "batch", "--json"], d);
    assert_eq!(code, 0, "{log}");
    assert_eq!((v["total"].as_u64(), v["succeeded"].as_u64()), (Some(2), Some(2)), "{v}");
    assert!(d.join("batch/out/brick_n.png").exists() && d.join("batch/out/moss_orm.png").exists());

    std::fs::write(tex.join("aaa_broken.png"), "not an image").unwrap();
    let (code, v, log) = sigmaray(&["batch", "r.toml", "textures/*.png", "-o", "batch", "--overwrite", "--json"], d);
    assert_ne!(code, 0, "a failed item fails the batch: {log}");
    assert_eq!((v["total"].as_u64(), v["failed"].as_u64()), (Some(2), Some(1)), "{v}");
    assert_eq!(v["items"][1]["ok"], true, "later files still run after a failure: {v}");
}

#[test]
fn plugin_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    write_color(dir.path());
    let d = dir.path();

    let (code, v, log) = sigmaray(&["plugin", "new", "src-wgsl", "--kind", "wgsl", "--id", "acme.contrast", "--json"], d);
    assert_eq!(code, 0, "{log}");
    assert!(v["files"].as_array().unwrap().len() >= 3);

    // Capabilities are never approved implicitly when not interactive.
    let (code, v, log) = sigmaray(&["plugin", "install", "src-wgsl", "--json"], d);
    assert_eq!(code, 0, "{log}");
    assert_eq!(v["plugin"]["pending_approval"], serde_json::json!(["gpu"]));
    let (_, v, _) = sigmaray(&["plugin", "list", "--json"], d);
    assert!(v["load"]["skipped"]["acme.contrast"].as_str().unwrap().contains("not approved"));
    let (code, _, _) = sigmaray(&["acme.contrast", "rock.png", "--json"], d);
    assert_eq!(code, 2, "unapproved plugins add no commands");

    let (code, _, log) = sigmaray(&["plugin", "approve", "acme.contrast", "--all", "--json"], d);
    assert_eq!(code, 0, "{log}");
    let (_, v, _) = sigmaray(&["ops", "describe", "acme.contrast", "--json"], d);
    assert_eq!(v["id"], "acme.contrast");
    // SIGMARAY_DEVICE=cpu: WGSL plugins need a GPU and report `unavailable`.
    let (code, v, _) = sigmaray(&["acme.contrast", "rock.png", "--json"], d);
    assert_eq!(code, 7, "{v}");
    assert_eq!(v["error"]["code"], "unavailable");

    let (code, _, _) = sigmaray(&["plugin", "disable", "acme.contrast", "--json"], d);
    assert_eq!(code, 0);
    let (_, v, _) = sigmaray(&["ops", "list", "--json"], d);
    assert!(!v["ops"].as_array().unwrap().iter().any(|o| o["id"] == "acme.contrast"));
    let (code, _, _) = sigmaray(&["plugin", "remove", "acme.contrast", "--json"], d);
    assert_eq!(code, 0);
    let (code, v, _) = sigmaray(&["plugin", "info", "acme.contrast", "--json"], d);
    assert_eq!(code, 3, "{v}");

    // Development folders load without installing.
    let (code, v, log) = sigmaray(&["ops", "describe", "acme.contrast", "--plugin-dir", "src-wgsl", "--json"], d);
    assert_eq!(code, 0, "{log}");
    assert_eq!(v["capabilities"], serde_json::json!(["gpu"]));
}

#[test]
fn plugin_test_command_runs_conformance() {
    if !std::process::Command::new("python").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        eprintln!("skipping: python not on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (code, _, log) = sigmaray(&["plugin", "new", "py", "--kind", "python", "--id", "acme.invert"], d);
    assert_eq!(code, 0, "{log}");
    let (code, v, log) = sigmaray(&["plugin", "test", "py", "--json"], d);
    assert_eq!(code, 0, "{log}");
    assert_eq!(v["ok"], true);
    assert!(v["reports"][0]["checks"].as_array().unwrap().len() >= 5);
}

#[test]
fn keys_and_cloud_ops_never_call_out_without_a_provider_and_key() {
    let dir = tempfile::tempdir().unwrap();
    write_color(dir.path());
    let d = dir.path();
    let providers = d.join(".test-config").join("providers");
    std::fs::create_dir_all(&providers).unwrap();
    std::fs::write(
        providers.join("testproxy.toml"),
        "id = \"testproxy\"\nurl = \"http://127.0.0.1:9/edit\"\nestimated_cost_usd = 0.01\n[request.fields]\nimage = \"{image}\"\n[response]\nkind = \"image\"\n",
    )
    .unwrap();

    let (code, v, log) = sigmaray(&["keys", "list", "--json"], d);
    assert_eq!(code, 0, "{log}");
    let ids: Vec<&str> = v["providers"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    for id in ["openai", "stability", "fal", "replicate", "gemini", "testproxy"] {
        assert!(ids.contains(&id), "{id} missing from {ids:?}");
    }
    let proxy = v["providers"].as_array().unwrap().iter().find(|p| p["id"] == "testproxy").unwrap();
    assert_eq!(proxy["has_key"], false);
    assert_eq!(proxy["env_var"], "SIGMARAY_TESTPROXY_API_KEY");

    let (code, v, log) = sigmaray(&["seamless.cloud", "rock.png", "--json"], d);
    assert_eq!(code, 2, "{log}");
    assert!(v["error"]["message"].as_str().unwrap().contains("testproxy"), "{v}");

    let (code, v, log) = sigmaray(&["seamless.cloud", "rock.png", "--provider", "testproxy", "--json"], d);
    assert_eq!(code, 7, "{log}");
    assert!(v["error"]["message"].as_str().unwrap().contains("sigmaray keys set testproxy"), "{v}");

    let (code, _, log) = sigmaray(&["keys", "set", "nope", "--key", "x", "--json"], d);
    assert_eq!(code, 3, "{log}");
}
#[test]
fn bake_command_bakes_maps_from_mesh_files() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    sigmaray_io::save_obj(&sigmaray_core::Mesh::plane(1), d.join("low.obj")).unwrap();
    let mut high = sigmaray_core::Mesh::grid(48, |u, v| {
        let (x, y) = (u - 0.5, v - 0.5);
        let r2 = (x * x + y * y) / 0.0625;
        ([x, y, if r2 < 1.0 { 0.1 * (1.0 - r2).powi(2) } else { 0.0 }], [0.0, 0.0, 1.0])
    });
    high.normals = None;
    high.compute_normals();
    sigmaray_io::save_obj(&high, d.join("high.obj")).unwrap();

    let (code, v, log) = sigmaray(
        &[
            "bake",
            "--low",
            "low.obj",
            "--high",
            "high.obj",
            "--maps",
            "normal,ao,height",
            "--res",
            "64",
            "--supersample",
            "1",
            "--front-distance",
            "0.15",
            "--absolute-distances",
            "--ao-rays",
            "8",
            "-o",
            "out",
            "--json",
        ],
        d,
    );
    assert_eq!(code, 0, "{log}");
    let names: Vec<String> = v["outputs"].as_array().unwrap().iter().map(|o| o["from"].as_str().unwrap_or_default().to_string()).collect();
    for port in ["normal", "ao", "height"] {
        assert!(names.iter().any(|n| *n == format!("op.{port}")), "{port} missing from {v}");
        assert!(d.join("out").join(format!("low_{port}.png")).exists(), "{port} file: {v}");
    }
    assert_eq!(v["values"]["op.report"]["value"]["ray_miss"], 0.0);
    let normal = sigmaray_io::load_image(d.join("out").join("low_normal.png"), None).unwrap();
    assert_eq!(normal.dims(), (64, 64));

    let (code, v, _) = sigmaray(&["bake", "low.obj", "high.obj", "--maps", "normal,shiny", "--json"], d);
    assert_eq!(code, 2, "{v}");
    let (code, _, _) = sigmaray(&["bake", "low.obj", "missing.obj", "--json"], d);
    assert_eq!(code, 3);
}
