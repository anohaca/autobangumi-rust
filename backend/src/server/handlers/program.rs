use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;

use crate::runtime::{AppRuntime, RuntimeMessage, RuntimeResult};
use crate::server::auth::{require_user, AuthenticatedRuntime};
use crate::server::handlers::{spawn_runtime_message_response, spawn_runtime_response};
use crate::server::response::json_response;
use crate::AppState;

#[derive(Debug, Serialize)]
struct ProgramStatusPayload {
    status: bool,
    version: &'static str,
    first_run: bool,
    runtime_ready: bool,
}

pub(crate) const PREFIX: &str = "/program";
pub(crate) const TAG: &str = "program";

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/restart", post(restart_program_handler))
        .route("/start", post(start_program_handler))
        .route("/stop", post(stop_program_handler))
        .route("/shutdown", post(shutdown_program_handler))
        .route("/status", get(program_status_handler))
        .route("/check/downloader", get(downloader_status_handler))
}

pub(crate) async fn program_status_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let Some(runtime) = state.runtime.as_ref() else {
        return Json(ProgramStatusPayload {
            status: false,
            version: state.version,
            first_run: state.first_run,
            runtime_ready: false,
        })
        .into_response();
    };
    if let Err(error) = require_user(&headers) {
        return error.into_response();
    }

    Json(ProgramStatusPayload {
        status: runtime.program_status(),
        version: state.version,
        first_run: runtime.first_run(),
        runtime_ready: true,
    })
    .into_response()
}

pub(crate) async fn downloader_status_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    spawn_runtime_response(
        runtime,
        |runtime| Ok::<_, String>(runtime.check_downloader()),
        |status| Json(status).into_response(),
    )
    .await
}

pub(crate) async fn restart_program_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    program_action_response(runtime, |runtime| runtime.restart_program()).await
}

pub(crate) async fn start_program_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    program_action_response(runtime, |runtime| runtime.start_program()).await
}

pub(crate) async fn stop_program_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    program_action_response(runtime, |runtime| runtime.stop_program()).await
}

pub(crate) async fn shutdown_program_handler(
    State(state): State<Arc<AppState>>,
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    let response = program_action_response(runtime, |runtime| runtime.stop_program()).await;
    if response.status() == StatusCode::UNAUTHORIZED
        || response.status() == StatusCode::SERVICE_UNAVAILABLE
    {
        return response;
    }
    state.shutdown.notify_waiters();
    json_response(
        StatusCode::OK.as_u16(),
        serde_json::json!({
            "msg_en": "Shutdown program successfully.",
            "msg_zh": "关闭程序成功。",
        }),
    )
}

async fn program_action_response(
    runtime: Arc<AppRuntime>,
    action: impl FnOnce(&AppRuntime) -> RuntimeResult<RuntimeMessage> + Send + 'static,
) -> Response {
    spawn_runtime_message_response(runtime, action).await
}
