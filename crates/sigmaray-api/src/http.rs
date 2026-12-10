//! Local HTTP API (`sigmaray serve`) with an OpenAPI document generated from the registry.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::{self, Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use sigmaray_core::Error;
use tokio_stream::wrappers::UnboundedReceiverStream;

use crate::request::{parse_op_request, parse_recipe_request, thumbnails};
use crate::summary::{error_json, summarize};
use crate::{Engine, openapi};

#[derive(Clone)]
struct AppState {
    engine: Arc<Engine>,
    token: Option<Arc<str>>,
}

pub struct ApiError(Error);

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        ApiError(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            Error::InvalidParams(_) | Error::InvalidInput(_) => StatusCode::BAD_REQUEST,
            Error::NotFound(_) => StatusCode::NOT_FOUND,
            Error::OutputExists(_) | Error::Cancelled => StatusCode::CONFLICT,
            Error::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Error::Provider(_) => StatusCode::BAD_GATEWAY,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(error_json(&self.0))).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> sigmaray_core::Result<T> + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| ApiError(Error::other(format!("task failed: {e}"))))?.map_err(ApiError)
}

/// Build the router. When `token` is set every route except `/v1/health` requires `Authorization: Bearer <token>`.
pub fn router(engine: Arc<Engine>, token: Option<String>) -> Router {
    let state = AppState { engine, token: token.map(Into::into) };
    Router::new()
        .route("/openapi.json", get(openapi_doc))
        .route("/v1/manifest", get(manifest))
        .route("/v1/ops", get(list_ops))
        .route("/v1/ops/{id}", get(describe_op))
        .route("/v1/ops/{id}/run", post(run_op))
        .route("/v1/recipes/run", post(run_recipe))
        .route("/v1/recipes/validate", post(validate_recipe))
        .route("/v1/jobs", get(list_jobs))
        .route("/v1/jobs/{id}", get(get_job).delete(cancel_job))
        .route("/v1/jobs/{id}/events", get(job_events))
        .route("/v1/jobs/{id}/preview/{key}", get(job_preview))
        .route("/v1/models", get(models))
        .route("/v1/providers", get(providers))
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .route("/v1/health", get(health))
        .with_state(state)
}

async fn auth(State(s): State<AppState>, headers: HeaderMap, req: Request, next: Next) -> Response {
    if let Some(token) = &s.token {
        let given = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
        if given != Some(token.as_ref()) {
            let body = json!({ "ok": false, "error": { "code": "unauthorized", "message": "missing or invalid bearer token", "exit_code": 2 } });
            return (StatusCode::UNAUTHORIZED, Json(body)).into_response();
        }
    }
    next.run(req).await
}

/// Serve until Ctrl+C.
pub async fn serve(engine: Arc<Engine>, addr: SocketAddr, token: Option<String>) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("listening on http://{}", listener.local_addr()?);
    axum::serve(listener, router(engine, token))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

async fn health(State(s): State<AppState>) -> Json<Value> {
    let engine = s.engine.clone();
    let gpu = tokio::task::spawn_blocking(move || engine.gpu_info()).await.ok().flatten();
    Json(json!({ "ok": true, "version": env!("CARGO_PKG_VERSION"), "ops": s.engine.registry().len(), "gpu": gpu }))
}

async fn openapi_doc(State(s): State<AppState>) -> Json<Value> {
    Json(openapi(&s.engine))
}

async fn manifest(State(s): State<AppState>) -> Json<Value> {
    Json(s.engine.manifest())
}

async fn list_ops(State(s): State<AppState>) -> Json<Value> {
    Json(json!({ "ops": s.engine.list_ops() }))
}

async fn describe_op(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    s.engine.describe_op(&id).map(Json).map_err(|e| match e {
        Error::InvalidInput(m) | Error::InvalidParams(m) => ApiError(Error::NotFound(m)),
        other => ApiError(other),
    })
}

async fn run_op(State(s): State<AppState>, Path(id): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    let engine = s.engine.clone();
    blocking(move || {
        let (req, flags) = parse_op_request(&id, body)?;
        let base = std::env::current_dir().unwrap_or_default();
        if flags.run_async {
            let job = engine.submit_op(&req, flags.options(base))?;
            return Ok(Json(json!({ "ok": true, "job": job, "status": "running" })));
        }
        let res = engine.run_op(&req, flags.options(base), None, None)?;
        let mut out = summarize("sync", &res);
        if flags.return_images || flags.preview_size.is_some() {
            out["images"] = thumbnails(&res.values, flags.preview_size.unwrap_or(256));
        }
        Ok(Json(out))
    })
    .await
}

async fn run_recipe(State(s): State<AppState>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    let engine = s.engine.clone();
    blocking(move || {
        let job = parse_recipe_request(body)?;
        if job.flags.run_async {
            engine.plan(&job.recipe)?;
            let id = engine.submit_recipe(job.recipe, job.opts);
            return Ok(Json(json!({ "ok": true, "job": id, "status": "running" })));
        }
        let res = engine.run_recipe(&job.recipe, &job.opts, None, None)?;
        let mut out = summarize("sync", &res);
        if job.flags.return_images || job.flags.preview_size.is_some() {
            out["images"] = thumbnails(&res.values, job.flags.preview_size.unwrap_or(256));
        }
        Ok(Json(out))
    })
    .await
}

async fn validate_recipe(State(s): State<AppState>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    let engine = s.engine.clone();
    blocking(move || {
        let job = parse_recipe_request(body)?;
        let plan = engine.plan(&job.recipe)?;
        Ok(Json(json!({ "ok": true, "plan": plan.to_json() })))
    })
    .await
}

async fn list_jobs(State(s): State<AppState>) -> Json<Value> {
    Json(json!({ "jobs": s.engine.jobs() }))
}

async fn get_job(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let job = s.engine.job(&id).ok_or_else(|| Error::NotFound(format!("job '{id}'")))?;
    Ok(Json(serde_json::to_value(job).unwrap_or_default()))
}

async fn cancel_job(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    if !s.engine.cancel_job(&id) {
        return Err(Error::NotFound(format!("job '{id}'")).into());
    }
    Ok(Json(json!({ "ok": true, "job": id, "cancel_requested": true })))
}

async fn job_events(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Sse<impl Stream<Item = Result<SseEvent, Infallible>>>> {
    let (past, live) = s.engine.subscribe(&id).ok_or_else(|| Error::NotFound(format!("job '{id}'")))?;
    let to_sse = |e: sigmaray_graph::Event| -> Result<SseEvent, Infallible> {
        let v = serde_json::to_value(&e).unwrap_or_default();
        let name = v.get("event").and_then(Value::as_str).unwrap_or("event").to_string();
        Ok(SseEvent::default().event(name).data(v.to_string()))
    };
    let past = stream::iter(past).map(to_sse);
    let live = match live {
        Some(rx) => UnboundedReceiverStream::new(rx).map(to_sse).boxed(),
        None => stream::empty().boxed(),
    };
    Ok(Sse::new(past.chain(live)).keep_alive(KeepAlive::default()))
}

#[derive(Deserialize)]
struct PreviewQuery {
    size: Option<u32>,
}

async fn job_preview(State(s): State<AppState>, Path((id, key)): Path<(String, String)>, Query(q): Query<PreviewQuery>) -> ApiResult<Response> {
    let values = s.engine.job_values(&id).ok_or_else(|| Error::NotFound(format!("job '{id}'")))?;
    let Some(sigmaray_sdk::Value::Image(img)) = values.get(&key).cloned() else {
        return Err(Error::NotFound(format!("job '{id}' has no image output '{key}'; outputs: {:?}", values.keys().collect::<Vec<_>>())).into());
    };
    let size = q.size.unwrap_or(512).clamp(16, 8192);
    let png = blocking(move || sigmaray_io::encode_png_preview(&img, size)).await?;
    Ok(([(header::CONTENT_TYPE, "image/png")], png).into_response())
}

async fn models(State(s): State<AppState>) -> Json<Value> {
    let services = s.engine.services();
    Json(json!({ "execution_provider": services.models().execution_provider(), "models": services.models().list_models() }))
}

async fn providers(State(s): State<AppState>) -> Json<Value> {
    Json(json!({ "providers": s.engine.services().providers().list_providers() }))
}
