use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};

use crate::module::models::config::{Config, Notification as NotificationConfig};
use crate::module::network::request_url::proxy_config_from_settings;
use crate::module::notification::notification::send_test_notification;
use crate::server::auth::AuthenticatedRuntime;
use crate::server::handlers::spawn_runtime_response;
use crate::server::response::{detail_response, json_response, localized_response};
use crate::server::AppState;

pub(crate) const PREFIX: &str = "/config";
pub(crate) const TAG: &str = "config";

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/get", get(get_config_handler))
        .route("/update", patch(update_config_handler))
        .route("/notification/test", post(test_notification_handler))
}

pub(crate) async fn get_config_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    spawn_runtime_response(
        runtime,
        |runtime| runtime.config(),
        |config| Json(config).into_response(),
    )
    .await
}

pub(crate) async fn update_config_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Json(config): Json<Config>,
) -> Response {
    let requested_port = config.program.webui_port;
    match tokio::task::spawn_blocking(move || {
        let previous_port = runtime.config()?.program.webui_port;
        runtime.update_config(config)?;
        Ok::<_, crate::runtime::RuntimeError>(previous_port != requested_port)
    })
    .await
    {
        Ok(Ok(true)) => json_response(
            200,
            serde_json::json!({
                "msg_en": "Update config successfully. Process restart required to apply the WebUI port.",
                "msg_zh": "更新配置成功。WebUI 端口变更需要重启进程后生效。",
                "restart_required": true,
            }),
        ),
        Ok(Ok(false)) => localized_response(200, "Update config successfully.", "更新配置成功。"),
        Ok(Err(error)) => json_response(
            StatusCode::NOT_ACCEPTABLE.as_u16(),
            serde_json::json!({
                "msg_en": "Update config failed.",
                "msg_zh": "更新配置失败。",
                "detail": error.to_string(),
            }),
        ),
        Err(error) => detail_response(StatusCode::INTERNAL_SERVER_ERROR.as_u16(), error),
    }
}

pub(crate) async fn test_notification_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Json(notification): Json<NotificationConfig>,
) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        let config = runtime.config().map_err(|error| error.to_string())?;
        let proxy = proxy_config_from_settings(&config.proxy).map_err(|error| error.to_string())?;
        let poster = runtime
            .bangumi
            .all()
            .into_iter()
            .find_map(|bangumi| bangumi.poster_source_link.filter(|link| !link.is_empty()));
        send_test_notification(&notification, proxy, poster.as_deref())
            .map_err(|error| error.to_string())
    })
    .await;
    match result {
        Ok(Ok(true)) => localized_response(
            StatusCode::OK.as_u16(),
            "Test notification sent.",
            "测试通知已发送。",
        ),
        Ok(Ok(false)) | Ok(Err(_)) | Err(_) => localized_response(
            StatusCode::NOT_ACCEPTABLE.as_u16(),
            "Test notification failed.",
            "测试通知发送失败。",
        ),
    }
}
