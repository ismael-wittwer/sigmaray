use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex};
use serde::Serialize;
use serde_json::Value as Json;
use sigmaray_core::Result;
use sigmaray_graph::{Event, Recipe, RunOptions};
use sigmaray_sdk::{CancelToken, Value};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::summary::{error_json, summarize};
use crate::{Engine, OpRequest};

const MAX_FINISHED_JOBS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_finished(self) -> bool {
        self != JobStatus::Running
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct JobInfo {
    pub id: String,
    pub name: String,
    pub status: JobStatus,
    /// 0..1 across all nodes.
    pub progress: f32,
    pub nodes_total: usize,
    pub nodes_done: usize,
    /// Nodes currently running.
    pub running: Vec<String>,
    /// Unix milliseconds.
    pub created_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_ms: Option<u64>,
    /// Run summary (see `summarize`) once succeeded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Json>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Json>,
}

struct State {
    info: JobInfo,
    partial: HashMap<String, f32>,
    events: Vec<Event>,
    subscribers: Vec<UnboundedSender<Event>>,
    values: BTreeMap<String, Value>,
}

pub(crate) struct JobEntry {
    state: Mutex<State>,
    done: Condvar,
    cancel: CancelToken,
}

impl JobEntry {
    fn on_event(&self, e: Event) {
        let mut s = self.state.lock();
        match &e {
            Event::JobStarted { nodes, .. } => s.info.nodes_total = *nodes,
            Event::NodeStarted { node, .. } => s.info.running.push(node.clone()),
            Event::NodeProgress { node, fraction, .. } => {
                s.partial.insert(node.clone(), fraction.clamp(0.0, 1.0));
            }
            Event::NodeFinished { node, .. } | Event::NodeFailed { node, .. } => {
                s.info.running.retain(|n| n != node);
                s.partial.remove(node);
                if matches!(e, Event::NodeFinished { .. }) {
                    s.info.nodes_done += 1;
                }
            }
            _ => {}
        }
        if s.info.nodes_total > 0 {
            let partial: f32 = s.partial.values().sum();
            s.info.progress = ((s.info.nodes_done as f32 + partial) / s.info.nodes_total as f32).min(1.0);
        }
        s.subscribers.retain(|tx| tx.send(e.clone()).is_ok());
        s.events.push(e);
    }
}

#[derive(Default)]
pub(crate) struct Jobs {
    map: Mutex<BTreeMap<String, Arc<JobEntry>>>,
}

impl Jobs {
    fn get(&self, id: &str) -> Option<Arc<JobEntry>> {
        self.map.lock().get(id).cloned()
    }

    fn prune(&self) {
        let mut map = self.map.lock();
        let mut finished: Vec<(u64, String)> = map
            .iter()
            .filter_map(|(id, j)| {
                let s = j.state.lock();
                s.info.status.is_finished().then(|| (s.info.finished_ms.unwrap_or(0), id.clone()))
            })
            .collect();
        if finished.len() > MAX_FINISHED_JOBS {
            finished.sort();
            for (_, id) in finished.iter().take(finished.len() - MAX_FINISHED_JOBS) {
                map.remove(id);
            }
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Engine {
    /// Start a recipe in the background and return its job id immediately.
    pub fn submit_recipe(self: &Arc<Self>, recipe: Recipe, mut opts: RunOptions) -> String {
        let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
        opts.job_id = id.clone();
        let entry = Arc::new(JobEntry {
            state: Mutex::new(State {
                info: JobInfo {
                    id: id.clone(),
                    name: recipe.name.clone(),
                    status: JobStatus::Running,
                    progress: 0.0,
                    nodes_total: recipe.nodes.iter().filter(|n| n.enabled).count(),
                    nodes_done: 0,
                    running: vec![],
                    created_ms: now_ms(),
                    finished_ms: None,
                    result: None,
                    error: None,
                },
                partial: HashMap::new(),
                events: vec![],
                subscribers: vec![],
                values: BTreeMap::new(),
            }),
            done: Condvar::new(),
            cancel: CancelToken::new(),
        });
        self.jobs.prune();
        self.jobs.map.lock().insert(id.clone(), entry.clone());

        let engine = self.clone();
        std::thread::Builder::new()
            .name(format!("sigmaray-job-{id}"))
            .spawn(move || {
                let sink_entry = entry.clone();
                let sink = Arc::new(move |e: Event| sink_entry.on_event(e));
                let res = engine.run_recipe(&recipe, &opts, Some(sink), Some(entry.cancel.clone()));
                let mut s = entry.state.lock();
                s.info.finished_ms = Some(now_ms());
                match res {
                    Ok(r) => {
                        s.info.status = JobStatus::Succeeded;
                        s.info.progress = 1.0;
                        s.info.result = Some(summarize(&opts.job_id, &r));
                        s.values = r.values;
                    }
                    Err(e) => {
                        s.info.status = if matches!(e, sigmaray_core::Error::Cancelled) { JobStatus::Cancelled } else { JobStatus::Failed };
                        s.info.error = Some(error_json(&e)["error"].clone());
                    }
                }
                // Dropping senders ends every subscriber stream.
                s.subscribers.clear();
                drop(s);
                entry.done.notify_all();
            })
            .expect("spawn job thread");
        id
    }

    pub fn submit_op(self: &Arc<Self>, req: &OpRequest, base: RunOptions) -> Result<String> {
        let (recipe, opts) = self.op_job(req, base)?;
        self.plan(&recipe)?;
        Ok(self.submit_recipe(recipe, opts))
    }

    pub fn job(&self, id: &str) -> Option<JobInfo> {
        self.jobs.get(id).map(|j| j.state.lock().info.clone())
    }

    pub fn jobs(&self) -> Vec<JobInfo> {
        let entries: Vec<Arc<JobEntry>> = self.jobs.map.lock().values().cloned().collect();
        let mut v: Vec<JobInfo> = entries.iter().map(|j| j.state.lock().info.clone()).collect();
        v.sort_by_key(|j| std::cmp::Reverse(j.created_ms));
        v
    }

    /// Request cancellation; returns false for unknown jobs.
    pub fn cancel_job(&self, id: &str) -> bool {
        self.jobs.get(id).map(|j| j.cancel.cancel()).is_some()
    }

    /// Past events plus a live stream that ends when the job finishes.
    pub fn subscribe(&self, id: &str) -> Option<(Vec<Event>, Option<UnboundedReceiver<Event>>)> {
        let j = self.jobs.get(id)?;
        let mut s = j.state.lock();
        let past = s.events.clone();
        if s.info.status.is_finished() {
            return Some((past, None));
        }
        let (tx, rx) = unbounded_channel();
        s.subscribers.push(tx);
        Some((past, Some(rx)))
    }

    /// Block until the job finishes (or the timeout elapses) and return its info.
    pub fn wait_job(&self, id: &str, timeout: Option<std::time::Duration>) -> Option<JobInfo> {
        let j = self.jobs.get(id)?;
        let mut s = j.state.lock();
        let deadline = timeout.map(|t| std::time::Instant::now() + t);
        while !s.info.status.is_finished() {
            match deadline {
                Some(d) => {
                    if j.done.wait_until(&mut s, d).timed_out() {
                        break;
                    }
                }
                None => j.done.wait(&mut s),
            }
        }
        Some(s.info.clone())
    }

    /// In-memory output values of a finished job, keyed `node.port`.
    pub fn job_values(&self, id: &str) -> Option<BTreeMap<String, Value>> {
        self.jobs.get(id).map(|j| j.state.lock().values.clone())
    }
}
