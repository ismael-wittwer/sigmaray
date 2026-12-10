use std::io::{Cursor, Write};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};
use sigmaray_api::{Engine, EngineConfig, JobStatus, OpRequest};
use sigmaray_graph::RunOptions;
use sigmaray_sdk::MapKind;
use sigmaray_sdk::testing::sample_image;

fn engine() -> Arc<Engine> {
    sigmaray_ops::link();
    Engine::new(EngineConfig { device: sigmaray_gpu::DevicePreference::Cpu, ..Default::default() })
}

fn color_file(dir: &std::path::Path) -> String {
    let p = dir.join("brick.png");
    sigmaray_io::save_image(&sample_image(Some(MapKind::BaseColor), 64), &p, Default::default()).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn run_op_writes_named_outputs() {
    let e = engine();
    let dir = tempfile::tempdir().unwrap();
    let req = OpRequest::new("height").input("image", color_file(dir.path()));
    let res = e.run_op(&req, RunOptions::default(), None, None).unwrap();
    assert_eq!(res.written.len(), 1);
    assert!(dir.path().join("brick_height.png").exists(), "{:?}", res.written);

    let mut req = OpRequest::new("normal.from_color").input("image", color_file(dir.path()));
    req.params = json!({ "strengh": 1.0 });
    let err = e.run_op(&req, RunOptions::default(), None, None).err().unwrap();
    assert_eq!(sigmaray_api::exit_code(&err) as u8, 2);
}

#[test]
fn async_jobs_report_progress_and_results() {
    let e = engine();
    let dir = tempfile::tempdir().unwrap();
    let mut req = OpRequest::new("pbr").input("image", color_file(dir.path()));
    req.output_dir = Some(dir.path().join("out").to_string_lossy().into_owned());
    let id = e.submit_op(&req, RunOptions::default()).unwrap();
    let info = e.wait_job(&id, Some(std::time::Duration::from_secs(120))).unwrap();
    assert_eq!(info.status, JobStatus::Succeeded, "{:?}", info.error);
    assert_eq!(info.progress, 1.0);
    let (events, live) = e.subscribe(&id).unwrap();
    assert!(live.is_none());
    assert!(matches!(events.last(), Some(sigmaray_graph::Event::JobFinished { ok: true, .. })));
    assert!(std::fs::read_dir(dir.path().join("out")).unwrap().count() >= 4);
}

#[test]
fn manifest_openapi_and_docs_cover_every_op() {
    let e = engine();
    let n = e.registry().len();
    let m = e.manifest();
    assert_eq!(m["ops"].as_array().unwrap().len(), n);
    let api = sigmaray_api::openapi(&e);
    let run_paths = api["paths"].as_object().unwrap().keys().filter(|k| k.ends_with("/run") && k.starts_with("/v1/ops/")).count();
    assert_eq!(run_paths, n);
    assert!(!api.to_string().contains("#/$defs/"), "refs must be inlined");
    let md = sigmaray_api::ops_markdown(&e.registry());
    assert!(md.contains("## `normal.from_height`"));
}

struct SharedBuf(Arc<Mutex<Vec<u8>>>);
impl Write for SharedBuf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn mcp_session() {
    let e = engine();
    let dir = tempfile::tempdir().unwrap();
    let color = color_file(dir.path());
    let msgs = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "normal_from_color", "arguments": { "inputs": { "image": color }, "params": { "strength": 2.0 }, "return_images": true }, "_meta": { "progressToken": "p1" } } }),
        json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "normal_from_color", "arguments": { "params": { "bogus": 1 } } } }),
        json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/read", "params": { "uri": "sigmaray://ops/ao.from_height" } }),
        json!({ "jsonrpc": "2.0", "id": 6, "method": "nope" }),
    ];
    let input: String = msgs.iter().map(|m| format!("{m}\n")).collect();
    let buf = Arc::new(Mutex::new(Vec::new()));
    sigmaray_api::mcp::serve(e.clone(), Cursor::new(input), Box::new(SharedBuf(buf.clone()))).unwrap();
    let out = String::from_utf8(buf.lock().clone()).unwrap();
    let replies: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let by_id = |id: i64| replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no reply {id}: {out}")).clone();

    assert_eq!(by_id(1)["result"]["protocolVersion"], "2025-06-18");
    let tools = by_id(2)["result"]["tools"].as_array().unwrap().clone();
    assert!(tools.iter().any(|t| t["name"] == "normal_from_height"));
    assert!(tools.iter().all(|t| t["name"].as_str().unwrap().chars().all(|c| c.is_ascii_alphanumeric() || c == '_')));

    let call = by_id(3)["result"].clone();
    assert_eq!(call["isError"], false, "{call}");
    assert!(call["content"].as_array().unwrap().iter().any(|c| c["type"] == "image"));
    assert!(!call["structuredContent"]["outputs"].as_array().unwrap().is_empty());
    assert!(replies.iter().any(|r| r["method"] == "notifications/progress"));

    let bad = by_id(4)["result"].clone();
    assert_eq!(bad["isError"], true);
    assert_eq!(bad["structuredContent"]["error"]["code"], "invalid_params");

    assert!(by_id(5)["result"]["contents"][0]["text"].as_str().unwrap().contains("params_schema"));
    assert_eq!(by_id(6)["error"]["code"], -32601);
}

#[tokio::test]
async fn http_routes() {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    let e = engine();
    let dir = tempfile::tempdir().unwrap();
    let color = color_file(dir.path());
    let app = sigmaray_api::http::router(e, Some("secret".into()));

    let get = |uri: &str, auth: bool| {
        let mut b = Request::builder().uri(uri);
        if auth {
            b = b.header("authorization", "Bearer secret");
        }
        b.body(Body::empty()).unwrap()
    };
    let body_json = |r: axum::response::Response| async move {
        let bytes = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()
    };

    assert_eq!(app.clone().oneshot(get("/v1/health", false)).await.unwrap().status(), 200);
    assert_eq!(app.clone().oneshot(get("/v1/ops", false)).await.unwrap().status(), 401);
    let r = app.clone().oneshot(get("/v1/ops/normal", true)).await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(body_json(r).await["id"], "normal.from_height");
    assert_eq!(app.clone().oneshot(get("/v1/ops/nope.nope", true)).await.unwrap().status(), 404);

    let post = |uri: &str, body: Value| {
        Request::builder().method("POST").uri(uri).header("authorization", "Bearer secret").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()
    };
    let r = app.clone().oneshot(post("/v1/ops/ao.from_height/run", json!({ "inputs": { "height": color }, "async": true }))).await.unwrap();
    assert_eq!(r.status(), 200);
    let job = body_json(r).await["job"].as_str().unwrap().to_string();

    let mut status = Value::Null;
    for _ in 0..600 {
        let r = app.clone().oneshot(get(&format!("/v1/jobs/{job}"), true)).await.unwrap();
        status = body_json(r).await;
        if status["status"] != "running" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(status["status"], "succeeded", "{status}");
    let r = app.clone().oneshot(get(&format!("/v1/jobs/{job}/preview/op.ao?size=32"), true)).await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "image/png");

    let r = app.clone().oneshot(post("/v1/ops/ao.from_height/run", json!({ "inputs": { "height": color } }))).await.unwrap();
    assert_eq!(r.status(), 409, "second write without overwrite conflicts");

    let r = app.clone().oneshot(get("/openapi.json", true)).await.unwrap();
    assert_eq!(body_json(r).await["openapi"], "3.1.0");
}
