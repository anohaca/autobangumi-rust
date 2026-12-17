use std::future::Future;
use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, COOKIE};
use axum::http::{request::Parts, HeaderMap};
use axum::response::{IntoResponse, Response};

use crate::module::security::api::get_current_user;
use crate::runtime::AppRuntime;
use crate::AppState;

use super::response::AppError;

/// Authenticated runtime shared by business API handlers.
pub(crate) struct AuthenticatedRuntime(pub(crate) Arc<AppRuntime>, pub(crate) String);

impl FromRequestParts<Arc<AppState>> for AuthenticatedRuntime {
    type Rejection = Response;

    fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = match runtime_handle(state) {
            Ok(runtime) => require_user(&parts.headers)
                .map(|user| Self(runtime, user))
                .map_err(IntoResponse::into_response),
            Err(error) => Err(error.into_response()),
        };
        std::future::ready(result)
    }
}

pub(crate) fn runtime_handle(state: &AppState) -> Result<Arc<AppRuntime>, AppError> {
    state.runtime.as_ref().map(Arc::clone).ok_or_else(|| {
        AppError::service_unavailable("Rust application runtime is not initialized.")
    })
}

pub(crate) fn require_user(headers: &HeaderMap) -> Result<String, AppError> {
    let bearer_token = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let cookie_token = headers
        .get(COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| cookie_value(value, "token"));
    let client_host = headers
        .get("x-autobangumi-client-host")
        .and_then(|value| value.to_str().ok());

    get_current_user(client_host, cookie_token.as_deref(), bearer_token).map_err(AppError::from)
}

pub(crate) fn cookie_value(header: &str, key: &str) -> Option<String> {
    header.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        (name == key).then(|| value.to_owned())
    })
}
