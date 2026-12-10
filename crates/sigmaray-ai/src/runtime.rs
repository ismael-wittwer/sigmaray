//! ONNX Runtime sessions (via `ort`) with execution-provider selection and a session cache.
//!
//! `SIGMARAY_EP` picks the execution provider: `auto` (default: DirectML / CUDA / CoreML when
//! compiled in, else CPU), `cpu`, `directml`, `cuda` or `coreml`.

use std::path::Path;

use sigmaray_core::Result;
use sigmaray_sdk::Tensor;

/// Runs model files. Implemented by the ONNX Runtime backend; tests can substitute their own.
pub trait InferenceBackend: Send + Sync {
    fn run(&self, model_id: &str, path: &Path, inputs: Vec<(Option<String>, Tensor)>) -> Result<Vec<Tensor>>;
    /// The execution provider in use, or why there is none.
    fn provider(&self) -> String;
}

#[cfg(feature = "onnx")]
pub use onnx::OrtBackend;

#[cfg(feature = "onnx")]
mod onnx {
    use std::borrow::Cow;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, OnceLock};

    use ort::environment::Environment;
    use ort::ep::{self, ExecutionProviderDispatch};
    use ort::session::builder::GraphOptimizationLevel;
    use ort::session::{Session, SessionInputValue};
    use ort::value::Tensor as OrtTensor;
    use parking_lot::Mutex;
    use sigmaray_core::{Error, Result};
    use sigmaray_sdk::Tensor;

    use super::InferenceBackend;

    /// Sessions kept alive at once; each holds the model weights in memory.
    const MAX_SESSIONS: usize = 3;

    struct Cached {
        id: String,
        path: PathBuf,
        session: Arc<Mutex<Session>>,
    }

    pub struct OrtBackend {
        preference: String,
        env: OnceLock<std::result::Result<Environment, String>>,
        sessions: Mutex<Vec<Cached>>,
        provider: Mutex<Option<String>>,
    }

    fn oerr(e: impl std::fmt::Display) -> Error {
        Error::other(format!("onnx runtime: {e}"))
    }

    impl Default for OrtBackend {
        fn default() -> Self {
            Self::new(&std::env::var("SIGMARAY_EP").unwrap_or_else(|_| "auto".into()))
        }
    }

    impl OrtBackend {
        pub fn new(preference: &str) -> Self {
            Self { preference: preference.to_ascii_lowercase(), env: OnceLock::new(), sessions: Mutex::new(vec![]), provider: Mutex::new(None) }
        }

        fn env(&self) -> Result<&Environment> {
            self.env
                .get_or_init(|| ort::init().with_name("sigmaray").with_telemetry(false).build().map_err(|e| e.to_string()))
                .as_ref()
                .map_err(|e| Error::Unavailable(format!("ONNX Runtime failed to start: {e}")))
        }

        fn candidates(&self) -> Vec<ExecutionProviderDispatch> {
            let mut v: Vec<ExecutionProviderDispatch> = vec![];
            let want = |name: &str| self.preference == "auto" || self.preference == name;
            #[cfg(feature = "cuda")]
            if want("cuda") {
                v.push(ep::CUDA::default().build());
            }
            #[cfg(feature = "directml")]
            if want("directml") {
                v.push(ep::DirectML::default().build());
            }
            #[cfg(feature = "coreml")]
            if want("coreml") {
                v.push(ep::CoreML::default().build());
            }
            let _ = &want;
            v.push(ep::CPU::default().build());
            v
        }

        fn load(&self, id: &str, path: &Path) -> Result<Arc<Mutex<Session>>> {
            {
                let mut cache = self.sessions.lock();
                if let Some(i) = cache.iter().position(|c| c.id == id && c.path == path) {
                    let c = cache.remove(i);
                    let s = c.session.clone();
                    cache.push(c);
                    return Ok(s);
                }
            }
            let env = self.env()?;
            let mut builder = Session::builder(env).map_err(oerr)?.with_optimization_level(GraphOptimizationLevel::Level3).map_err(oerr)?;
            let mut used = None;
            for ep in self.candidates() {
                match ep.register(&mut builder) {
                    Ok(()) => {
                        used = Some(ep.name().to_string());
                        break;
                    }
                    Err(e) => tracing::debug!("execution provider {} unavailable: {e}", ep.name()),
                }
            }
            let session = builder.commit_from_file(path).map_err(|e| Error::input(format!("model '{id}': cannot load {}: {e}", path.display())))?;
            *self.provider.lock() = used.or(Some("CPU".into()));
            let session = Arc::new(Mutex::new(session));
            let mut cache = self.sessions.lock();
            if cache.len() >= MAX_SESSIONS {
                cache.remove(0);
            }
            cache.push(Cached { id: id.to_string(), path: path.to_path_buf(), session: session.clone() });
            Ok(session)
        }
    }

    impl InferenceBackend for OrtBackend {
        fn run(&self, model_id: &str, path: &Path, inputs: Vec<(Option<String>, Tensor)>) -> Result<Vec<Tensor>> {
            let session = self.load(model_id, path)?;
            let mut session = session.lock();
            let names: Vec<String> = session.inputs().iter().map(|o| o.name().to_string()).collect();
            if inputs.len() > names.len() {
                return Err(Error::input(format!("model '{model_id}' takes {} input(s), got {}", names.len(), inputs.len())));
            }
            let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> = vec![];
            for (i, (name, t)) in inputs.into_iter().enumerate() {
                let name = match name {
                    Some(n) if names.contains(&n) => n,
                    Some(n) => return Err(Error::input(format!("model '{model_id}' has no input '{n}' (inputs: {})", names.join(", ")))),
                    None => names[i].clone(),
                };
                let shape: Vec<i64> = t.shape.iter().map(|d| *d as i64).collect();
                let value = OrtTensor::from_array((shape, t.data)).map_err(oerr)?;
                feed.push((Cow::Owned(name), value.into()));
            }
            let outputs = session.run(feed).map_err(|e| Error::other(format!("model '{model_id}' failed: {e}")))?;
            let mut result = vec![];
            for (name, value) in outputs.iter() {
                let (shape, data) = value.try_extract_tensor::<f32>().map_err(|e| Error::other(format!("model '{model_id}' output '{name}' is not f32: {e}")))?;
                result.push(Tensor::new(shape.iter().map(|d| (*d).max(0) as usize).collect(), data.to_vec())?);
            }
            Ok(result)
        }

        fn provider(&self) -> String {
            self.provider.lock().clone().unwrap_or_else(|| format!("not started (preference: {})", self.preference))
        }
    }
}

/// Backend for builds without ONNX Runtime.
pub struct NoBackend;

impl InferenceBackend for NoBackend {
    fn run(&self, model_id: &str, _: &Path, _: Vec<(Option<String>, Tensor)>) -> Result<Vec<Tensor>> {
        Err(sigmaray_core::Error::Unavailable(format!("this build has no ONNX Runtime (model '{model_id}'); rebuild with the `onnx` feature")))
    }
    fn provider(&self) -> String {
        "none (built without ONNX Runtime)".into()
    }
}
