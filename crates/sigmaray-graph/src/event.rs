use std::sync::Arc;

use serde::Serialize;

/// Progress events, streamed as NDJSON by the CLI, SSE by the HTTP server and to the GUI.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    JobStarted { job: String, nodes: usize },
    NodeStarted { node: String, op: String },
    NodeProgress { node: String, fraction: f32, message: String },
    NodeFinished { node: String, cached: bool, duration_ms: u64 },
    NodeFailed { node: String, error: String, code: String },
    OutputWritten { from: String, path: String },
    JobFinished { job: String, ok: bool, duration_ms: u64 },
    Log { level: String, message: String },
}

pub type EventSink = Arc<dyn Fn(Event) + Send + Sync>;
