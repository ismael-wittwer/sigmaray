use serde_json::{Value as Json, json};
use sigmaray_core::Error;
use sigmaray_graph::RunResult;
use sigmaray_sdk::Value;

/// Stable process exit codes, documented for agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ExitCode {
    Ok = 0,
    Error = 1,
    Usage = 2,
    Input = 3,
    OutputExists = 4,
    OpFailed = 5,
    Cancelled = 6,
    Unavailable = 7,
    Network = 8,
}

impl ExitCode {
    pub const ALL: [(ExitCode, &'static str); 9] = [
        (ExitCode::Ok, "success"),
        (ExitCode::Error, "generic error"),
        (ExitCode::Usage, "usage error: bad arguments or params"),
        (ExitCode::Input, "input missing or invalid"),
        (ExitCode::OutputExists, "output exists (use --overwrite)"),
        (ExitCode::OpFailed, "op failed"),
        (ExitCode::Cancelled, "cancelled"),
        (ExitCode::Unavailable, "plugin or model missing"),
        (ExitCode::Network, "network or provider error"),
    ];
}

pub fn exit_code(e: &Error) -> ExitCode {
    match e {
        Error::InvalidParams(_) => ExitCode::Usage,
        Error::InvalidInput(_) | Error::NotFound(_) => ExitCode::Input,
        Error::OutputExists(_) => ExitCode::OutputExists,
        Error::Cancelled => ExitCode::Cancelled,
        Error::Unavailable(_) => ExitCode::Unavailable,
        Error::Provider(_) => ExitCode::Network,
        Error::Gpu(_) | Error::Other(_) => ExitCode::OpFailed,
        Error::Io(_) => ExitCode::Error,
    }
}

/// `{"ok": false, "error": {code, message, exit_code}}`
pub fn error_json(e: &Error) -> Json {
    json!({ "ok": false, "error": { "code": e.code(), "message": e.to_string(), "exit_code": exit_code(e) as u8 } })
}

/// Compact, JSON-friendly description of a value (no pixel data).
pub fn value_summary(v: &Value) -> Json {
    match v {
        Value::Image(img) => {
            let (lo, hi) = img.min_max();
            json!({
                "type": "image",
                "width": img.width(),
                "height": img.height(),
                "channels": img.channels(),
                "kind": img.kind.as_str(),
                "color_space": img.color_space,
                "min": lo,
                "max": hi,
                "mean": img.mean(),
            })
        }
        Value::Mesh(m) => json!({ "type": "mesh", "vertices": m.positions.len(), "triangles": m.triangles.len() }),
        Value::Scalar(s) => json!({ "type": "scalar", "value": s }),
        Value::Text(t) => json!({ "type": "text", "value": t }),
        Value::Json(j) => json!({ "type": "json", "value": j }),
    }
}

/// Machine-readable result of a run: written files, per-node timings and value summaries.
pub fn summarize(job: &str, r: &RunResult) -> Json {
    let values: serde_json::Map<String, Json> = r.values.iter().map(|(k, v)| (k.clone(), value_summary(v))).collect();
    json!({
        "ok": true,
        "job": job,
        "duration_ms": r.duration_ms,
        "outputs": r.written,
        "nodes": r.nodes,
        "values": values,
        "plan": r.plan.to_json(),
    })
}
