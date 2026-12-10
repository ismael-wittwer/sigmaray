//! BYOK providers against a local mock HTTP server: request formatting, key handling, result
//! compositing and error redaction.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use base64::Engine as _;
use sigmaray_ai::providers::{HttpManifest, HttpProvider, OpenAi};
use sigmaray_ai::{CloudProviders, KeySource, KeyStore};
use sigmaray_core::{BitDepth, ColorSpace, Error, Image};
use sigmaray_sdk::{ImageEditRequest, ProviderHub};

struct Captured {
    request_line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Captured {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Serve `responses` in order, one per connection.
fn mock(responses: Vec<(u16, &'static str, Vec<u8>)>) -> (String, Receiver<Captured>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for (status, ct, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut headers = vec![];
            loop {
                let mut l = String::new();
                reader.read_line(&mut l).unwrap();
                let l = l.trim_end();
                if l.is_empty() {
                    break;
                }
                let (k, v) = l.split_once(':').unwrap();
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
            let len: usize = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).map(|(_, v)| v.parse().unwrap()).unwrap_or(0);
            let mut req_body = vec![0; len];
            reader.read_exact(&mut req_body).unwrap();
            tx.send(Captured { request_line: request_line.trim_end().to_string(), headers, body: req_body }).unwrap();
            let head = format!("HTTP/1.1 {status} X\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
            stream.flush().unwrap();
        }
    });
    (format!("http://{addr}"), rx)
}

fn checker(size: u32) -> Image {
    let mut img = Image::from_fn(size, size, 3, |x, y, px| {
        let v = if (x / 4 + y / 4) % 2 == 0 { 0.9 } else { 0.1 };
        px.copy_from_slice(&[v, v * 0.5, 0.3]);
    });
    img.color_space = ColorSpace::Srgb;
    img
}

fn left_half_mask(size: u32) -> Image {
    let mut m = Image::from_fn_gray(size, size, |x, _| if x < size / 2 { 1.0 } else { 0.0 });
    m.color_space = ColorSpace::NonColor;
    m
}

/// A solid red PNG, at a different size than the request, like real providers return.
fn red_png(size: u32) -> Vec<u8> {
    let mut img = Image::filled(size, size, 3, &[1.0, 0.0, 0.0]);
    img.color_space = ColorSpace::Srgb;
    sigmaray_io::encode(&img, sigmaray_io::ImageFormat::Png, BitDepth::U8, 100).unwrap()
}

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

fn request(size: u32) -> ImageEditRequest {
    ImageEditRequest { image: checker(size), mask: Some(left_half_mask(size)), prompt: "paint it red".into(), model: None }
}

/// Only the masked (left) half may change, and it must become red.
fn assert_masked_result(src: &Image, out: &Image) {
    assert_eq!(out.dims(), src.dims());
    let (w, h) = src.dims();
    for y in 0..h {
        for x in 0..w {
            if x >= w / 2 + 3 {
                assert_eq!(out.pixel(x, y), src.pixel(x, y), "pixel ({x},{y}) outside the mask changed");
            }
            if x + 3 < w / 2 {
                let p = out.pixel(x, y);
                assert!(p[0] > 0.95 && p[1] < 0.05, "pixel ({x},{y}) inside the mask is {p:?}");
            }
        }
    }
}

fn hub_with(p: Arc<dyn sigmaray_sdk::Provider>, key: Option<&str>) -> CloudProviders {
    let keys = KeyStore::memory();
    if let Some(k) = key {
        keys.set(&p.info().id, k).unwrap();
    }
    CloudProviders::new(keys).with(p)
}

#[test]
fn memory_key_store_round_trips() {
    let keys = KeyStore::memory();
    assert!(keys.get("memtest").is_none());
    keys.set("memtest", "  sk-abc  ").unwrap();
    assert_eq!(keys.get("memtest"), Some(("sk-abc".to_string(), KeySource::Keychain)));
    assert!(keys.set("memtest", "   ").is_err());
    assert!(keys.remove("memtest").unwrap());
    assert!(!keys.remove("memtest").unwrap());
    assert!(keys.get("memtest").is_none());
}

#[test]
fn env_var_overrides_the_stored_key() {
    assert_eq!(KeyStore::env_var("my-proxy"), "SIGMARAY_MY_PROXY_API_KEY");
    let keys = KeyStore::memory();
    keys.set("envtest", "stored").unwrap();
    // SAFETY: no other test reads or writes this variable.
    unsafe { std::env::set_var("SIGMARAY_ENVTEST_API_KEY", "from-env") };
    assert_eq!(keys.get("envtest"), Some(("from-env".to_string(), KeySource::Env)));
    unsafe { std::env::remove_var("SIGMARAY_ENVTEST_API_KEY") };
    assert_eq!(keys.source("envtest"), Some(KeySource::Keychain));
}

#[test]
fn json_manifest_provider_formats_the_request_and_composites_the_result() {
    let reply = serde_json::json!({ "result": { "image": format!("data:image/png;base64,{}", b64(&red_png(16))) } });
    let (base, rx) = mock(vec![(200, "application/json", reply.to_string().into_bytes())]);
    let manifest = HttpManifest::parse(&format!(
        r#"
        id = "proxy"
        name = "Test proxy"
        url = "{base}/v1/{{model}}/edit"
        default_model = "fill-1"
        estimated_cost_usd = 0.02
        [auth]
        header = "X-Api-Key"
        prefix = ""
        [request]
        format = "json"
        [request.fields]
        input = "{{image}}"
        mask_b64 = "{{mask_base64}}"
        prompt = "Texture: {{prompt}}"
        "options.steps" = 30
        "options.mode" = "fill"
        [request.headers]
        X-Client = "sigmaray"
        [response]
        kind = "json"
        pointer = "/result/image"
        "#
    ))
    .unwrap();
    let hub = hub_with(Arc::new(HttpProvider::new(manifest)), Some("secret-key-123"));
    let info = &hub.list_providers()[0];
    assert!(info.has_key);
    assert_eq!(info.estimated_cost_usd, Some(0.02));

    let req = request(32);
    let out = hub.edit_image("proxy", &req).unwrap();
    assert_masked_result(&req.image, &out);

    let c = rx.recv().unwrap();
    assert_eq!(c.request_line, "POST /v1/fill-1/edit HTTP/1.1");
    assert_eq!(c.header("x-api-key"), Some("secret-key-123"));
    assert_eq!(c.header("x-client"), Some("sigmaray"));
    let body: serde_json::Value = serde_json::from_slice(&c.body).unwrap();
    assert_eq!(body["prompt"], "Texture: paint it red");
    assert_eq!(body["options"]["steps"], 30);
    assert_eq!(body["options"]["mode"], "fill");
    assert!(body["input"].as_str().unwrap().starts_with("data:image/png;base64,"));
    let mask = base64::engine::general_purpose::STANDARD.decode(body["mask_b64"].as_str().unwrap()).unwrap();
    assert_eq!(&mask[1..4], b"PNG");
}

#[test]
fn multipart_manifest_provider_sends_files_and_drops_mask_fields_without_a_mask() {
    let (base, rx) = mock(vec![(200, "image/png", red_png(32))]);
    let manifest = HttpManifest::parse(&format!(
        r#"
        id = "multi"
        url = "{base}/inpaint"
        [request.fields]
        image = "{{image}}"
        mask = "{{mask}}"
        prompt = "{{prompt}}"
        strength = 0.8
        [response]
        kind = "image"
        "#
    ))
    .unwrap();
    let hub = hub_with(Arc::new(HttpProvider::new(manifest)), Some("k-123456789"));
    let req = ImageEditRequest { mask: None, ..request(32) };
    let out = hub.edit_image("multi", &req).unwrap();
    assert!(out.pixel(20, 20)[0] > 0.95, "without a mask the whole image is replaced");

    let c = rx.recv().unwrap();
    assert_eq!(c.header("authorization"), Some("Bearer k-123456789"));
    assert!(c.header("content-type").unwrap().starts_with("multipart/form-data; boundary="));
    let body = c.body_text();
    assert!(body.contains("name=\"image\"; filename=\"image.png\""));
    assert!(body.contains("name=\"prompt\"\r\n\r\npaint it red\r\n"));
    assert!(body.contains("name=\"strength\"\r\n\r\n0.8\r\n"));
    assert!(!body.contains("name=\"mask\""), "mask fields are dropped when no mask is given");
}

#[test]
fn openai_sends_a_transparent_mask_and_reads_b64_json() {
    let reply = serde_json::json!({ "data": [{ "b64_json": b64(&red_png(64)) }] });
    let (base, rx) = mock(vec![(200, "application/json", reply.to_string().into_bytes())]);
    // SAFETY: only this test touches the OpenAI base URL.
    unsafe { std::env::set_var("SIGMARAY_OPENAI_BASE_URL", &base) };
    let hub = hub_with(Arc::new(OpenAi), Some("sk-test-openai-key"));
    let req = request(32);
    let out = hub.edit_image("openai", &req);
    unsafe { std::env::remove_var("SIGMARAY_OPENAI_BASE_URL") };
    assert_masked_result(&req.image, &out.unwrap());

    let c = rx.recv().unwrap();
    assert_eq!(c.request_line, "POST /images/edits HTTP/1.1");
    assert_eq!(c.header("authorization"), Some("Bearer sk-test-openai-key"));
    let body = c.body_text();
    assert!(body.contains("name=\"model\"\r\n\r\ngpt-image-1\r\n"));
    assert!(body.contains("name=\"mask\"; filename=\"mask.png\""));

    // The mask PNG is RGBA with alpha 0 (edit) on the left half.
    let needle = b"filename=\"mask.png\"";
    let start = c.body.windows(needle.len()).position(|w| w == needle).unwrap();
    let png_start = c.body[start..].windows(4).position(|w| w == b"\x89PNG").unwrap() + start;
    let mask = sigmaray_io::load_image_bytes(&c.body[png_start..], None).unwrap();
    assert_eq!(mask.channels(), 4);
    assert_eq!(mask.pixel(2, 2)[3], 0.0);
    assert_eq!(mask.pixel(30, 2)[3], 1.0);
}

#[test]
fn missing_keys_explain_how_to_add_one() {
    let hub = hub_with(Arc::new(OpenAi), None);
    match hub.edit_image("openai", &request(8)) {
        Err(Error::Unavailable(m)) => assert!(m.contains("sigmaray keys set openai") && m.contains("SIGMARAY_OPENAI_API_KEY"), "{m}"),
        other => panic!("expected unavailable, got {other:?}"),
    }
    assert!(matches!(hub.edit_image("nope", &request(8)), Err(Error::NotFound(_))));
}

#[test]
fn provider_errors_never_contain_the_key() {
    let key = "sk-super-secret-value";
    let reply = serde_json::json!({ "error": { "message": format!("Incorrect API key provided: {key}") } });
    let (base, _rx) = mock(vec![(401, "application/json", reply.to_string().into_bytes())]);
    let manifest = HttpManifest::parse(&format!("id = \"leaky\"\nurl = \"{base}/x\"\n[request.fields]\nimage = \"{{image}}\"\n[response]\nkind = \"image\"\n")).unwrap();
    let hub = hub_with(Arc::new(HttpProvider::new(manifest)), Some(key));
    let err = hub.edit_image("leaky", &request(8)).unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, Error::Provider(_)), "{err:?}");
    assert!(msg.contains("rejected") && msg.contains("[redacted]") && !msg.contains(key), "{msg}");
}

#[test]
fn manifests_are_validated() {
    let bad = |s: &str| HttpManifest::parse(s).unwrap_err().to_string();
    let ok_rest = "[request.fields]\nimage = \"{image}\"\n[response]\nkind = \"image\"\n";
    assert!(bad(&format!("id = \"Bad Id\"\nurl = \"https://x\"\n{ok_rest}")).contains("lowercase"));
    assert!(bad(&format!("id = \"p\"\nurl = \"http://example.com\"\n{ok_rest}")).contains("https"));
    assert!(bad("id = \"p\"\nurl = \"https://x\"\n[request.fields]\nimage = \"{image}\"\n[response]\nkind = \"json\"\n").contains("pointer"));
    assert!(bad("id = \"p\"\nurl = \"https://x\"\n[request.fields]\nprompt = \"{prompt}\"\n[response]\nkind = \"image\"\n").contains("image"));
    assert!(bad(&format!("id = \"p\"\nurl = \"https://x\"\ntypo = 1\n{ok_rest}")).contains("unknown field"));
}

#[test]
fn manifests_load_from_the_config_folder() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("good.toml"), "id = \"good\"\nurl = \"https://example.com\"\n[request.fields]\nimage = \"{image}\"\n[response]\nkind = \"image\"\n").unwrap();
    std::fs::write(dir.path().join("broken.toml"), "id = 3").unwrap();
    let mut hub = CloudProviders::new(KeyStore::memory());
    hub.load_manifests(dir.path());
    assert_eq!(hub.list_providers().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["good"]);
    assert_eq!(hub.errors.len(), 1);
    assert!(hub.errors[0].contains("broken.toml"));
}
