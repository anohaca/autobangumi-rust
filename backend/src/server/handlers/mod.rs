use std::sync::Arc;

use axum::response::{IntoResponse, Response};

use crate::runtime::{AppRuntime, RuntimeMessage};
use crate::server::response::{runtime_message_response, AppError};

pub mod auth;
pub mod bangumi;
pub mod config;
pub mod integration;
pub mod program;
pub mod rss;

pub(crate) async fn spawn_runtime_response<T, F, M, E>(
    runtime: Arc<AppRuntime>,
    action: F,
    map: M,
) -> Response
where
    T: Send + 'static,
    E: Into<AppError> + Send + 'static,
    F: FnOnce(&AppRuntime) -> Result<T, E> + Send + 'static,
    M: FnOnce(T) -> Response + Send + 'static,
{
    match tokio::task::spawn_blocking(move || action(runtime.as_ref())).await {
        Ok(Ok(value)) => map(value),
        Ok(Err(error)) => error.into().into_response(),
        Err(error) => AppError::internal(error).into_response(),
    }
}

pub(crate) async fn spawn_runtime_message_response<F, E>(
    runtime: Arc<AppRuntime>,
    action: F,
) -> Response
where
    E: Into<AppError> + Send + 'static,
    F: FnOnce(&AppRuntime) -> Result<RuntimeMessage, E> + Send + 'static,
{
    spawn_runtime_response(runtime, action, runtime_message_response).await
}
