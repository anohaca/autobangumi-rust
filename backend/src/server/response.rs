use axum::http::header::SET_COOKIE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::module::api::auth::ResponseCookies;
use crate::module::security::api::SecurityApiError;
use crate::runtime::{response_cookies_header, RuntimeError, RuntimeMessage};

#[derive(Debug)]
pub(crate) struct AppError {
    status: StatusCode,
    body: AppErrorBody,
}

#[derive(Debug)]
enum AppErrorBody {
    Detail(String),
    Localized { msg_en: String, msg_zh: String },
}

impl AppError {
    pub(crate) fn new(status: StatusCode, detail: impl ToString) -> Self {
        Self {
            status,
            body: AppErrorBody::Detail(detail.to_string()),
        }
    }

    pub(crate) fn localized(
        status: StatusCode,
        msg_en: impl Into<String>,
        msg_zh: impl Into<String>,
    ) -> Self {
        Self {
            status,
            body: AppErrorBody::Localized {
                msg_en: msg_en.into(),
                msg_zh: msg_zh.into(),
            },
        }
    }

    pub(crate) fn internal(detail: impl ToString) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, detail)
    }

    pub(crate) fn service_unavailable(detail: impl ToString) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, detail)
    }
}

impl From<SecurityApiError> for AppError {
    fn from(error: SecurityApiError) -> Self {
        let status =
            StatusCode::from_u16(error.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        Self::new(status, error.detail())
    }
}

impl From<RuntimeError> for AppError {
    fn from(error: RuntimeError) -> Self {
        match error {
            RuntimeError::Business {
                status_code,
                msg_en,
                msg_zh,
            } => Self::localized(
                StatusCode::from_u16(status_code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                msg_en,
                msg_zh,
            ),
            error => Self::internal(error),
        }
    }
}

impl From<String> for AppError {
    fn from(error: String) -> Self {
        Self::internal(error)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let payload = match self.body {
            AppErrorBody::Detail(detail) => serde_json::json!({"detail": detail}),
            AppErrorBody::Localized { msg_en, msg_zh } => {
                serde_json::json!({"msg_en": msg_en, "msg_zh": msg_zh})
            }
        };
        (self.status, Json(payload)).into_response()
    }
}

pub(crate) fn json_response(status_code: u16, payload: serde_json::Value) -> Response {
    let status = StatusCode::from_u16(status_code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(payload)).into_response()
}

pub(crate) fn localized_response(
    status_code: u16,
    msg_en: impl Into<String>,
    msg_zh: impl Into<String>,
) -> Response {
    json_response(
        status_code,
        serde_json::json!({
            "msg_en": msg_en.into(),
            "msg_zh": msg_zh.into(),
        }),
    )
}

pub(crate) fn detail_response(status_code: u16, detail: impl ToString) -> Response {
    let status = StatusCode::from_u16(status_code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    AppError::new(status, detail).into_response()
}

pub(crate) fn conditional_message_response(
    success: bool,
    success_en: impl Into<String>,
    success_zh: impl Into<String>,
    failure_en: impl Into<String>,
    failure_zh: impl Into<String>,
) -> Response {
    if success {
        localized_response(200, success_en, success_zh)
    } else {
        localized_response(StatusCode::NOT_ACCEPTABLE.as_u16(), failure_en, failure_zh)
    }
}

pub(crate) fn runtime_message_response(message: RuntimeMessage) -> Response {
    localized_response(200, message.msg_en, message.msg_zh)
}

pub(crate) fn with_cookies(mut response: Response, cookies: &ResponseCookies) -> Response {
    for cookie in response_cookies_header(cookies) {
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(SET_COOKIE, value);
        }
    }

    response
}
