use std::sync::Arc;

use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::module::models::bangumi::Bangumi;
use crate::module::models::rss::{RSSItem, RSSUpdate};
use crate::runtime::AppRuntime;
use crate::server::auth::AuthenticatedRuntime;
use crate::server::handlers::{spawn_runtime_message_response, spawn_runtime_response};
use crate::server::response::{conditional_message_response, localized_response};
use crate::server::AppState;

pub(crate) const PREFIX: &str = "/rss";
pub(crate) const TAG: &str = "rss";

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/", get(get_rss_handler))
        .route("/add", post(add_rss_handler))
        .route("/enable/many", patch(enable_many_rss_handler))
        .route("/delete/{rss_id}", delete(delete_rss_handler))
        .route("/delete/many", delete(delete_many_rss_handler))
        .route("/disable/{rss_id}", patch(disable_rss_handler))
        .route("/disable/many", patch(disable_many_rss_handler))
        .route("/update/{rss_id}", patch(update_rss_handler))
        .route("/refresh/all", post(refresh_all_rss_handler))
        .route("/refresh/{rss_id}", post(refresh_rss_handler))
        .route("/torrent/{rss_id}", get(get_rss_torrents_handler))
        .route("/analysis", post(analyse_rss_handler))
        .route("/collect", post(collect_rss_handler))
        .route("/subscribe", post(subscribe_rss_handler))
}

#[derive(Debug, Deserialize)]
struct SubscribePayload {
    data: Bangumi,
    rss: RSSItem,
}

async fn get_rss_handler(AuthenticatedRuntime(runtime, _): AuthenticatedRuntime) -> Response {
    spawn_runtime_response(
        runtime,
        |runtime| runtime.all_rss(),
        |rss| Json(rss).into_response(),
    )
    .await
}

async fn refresh_all_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    refresh_rss_response(runtime, None).await
}

async fn refresh_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(rss_id): Path<i64>,
) -> Response {
    refresh_rss_response(runtime, Some(rss_id)).await
}

async fn refresh_rss_response(runtime: Arc<AppRuntime>, rss_id: Option<i64>) -> Response {
    let (success_en, success_zh) = if rss_id.is_some() {
        ("Refresh RSS successfully.", "刷新 RSS 成功。")
    } else {
        ("Refresh all RSS successfully.", "刷新 RSS 成功。")
    };
    spawn_runtime_response(
        runtime,
        move |runtime| runtime.refresh_rss_api(rss_id),
        move |_| localized_response(StatusCode::OK.as_u16(), success_en, success_zh),
    )
    .await
}

async fn get_rss_torrents_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(rss_id): Path<i64>,
) -> Response {
    spawn_runtime_response(
        runtime,
        move |runtime| runtime.torrents_by_rss(rss_id),
        |torrents| Json(torrents).into_response(),
    )
    .await
}

async fn analyse_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Json(rss): Json<RSSItem>,
) -> Response {
    spawn_runtime_response(
        runtime,
        move |runtime| runtime.analyse_rss(rss),
        |data| Json(data).into_response(),
    )
    .await
}

async fn collect_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Json(bangumi): Json<Bangumi>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| runtime.collect_bangumi(bangumi)).await
}

async fn subscribe_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Json(payload): Json<SubscribePayload>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.subscribe_bangumi(payload.data, Some(&payload.rss.parser))
    })
    .await
}

async fn add_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Json(rss): Json<RSSItem>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| runtime.add_rss(rss)).await
}

async fn enable_many_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Json(rss_ids): Json<Vec<i64>>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.set_rss_enabled(&rss_ids, true)
    })
    .await
}

async fn delete_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(rss_id): Path<i64>,
) -> Response {
    spawn_runtime_response(
        runtime,
        move |runtime| runtime.delete_rss(rss_id),
        |deleted| {
            conditional_message_response(
                deleted,
                "Delete RSS successfully.",
                "删除 RSS 成功。",
                "Delete RSS failed.",
                "删除 RSS 失败。",
            )
        },
    )
    .await
}

async fn delete_many_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Json(rss_ids): Json<Vec<i64>>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| runtime.delete_rss_list(&rss_ids)).await
}

async fn disable_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(rss_id): Path<i64>,
) -> Response {
    spawn_runtime_response(
        runtime,
        move |runtime| runtime.set_rss_enabled_one(rss_id, false),
        |disabled| {
            conditional_message_response(
                disabled,
                "Disable RSS successfully.",
                "禁用 RSS 成功。",
                "Disable RSS failed.",
                "禁用 RSS 失败。",
            )
        },
    )
    .await
}

async fn disable_many_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Json(rss_ids): Json<Vec<i64>>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.set_rss_enabled(&rss_ids, false)
    })
    .await
}

async fn update_rss_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(rss_id): Path<i64>,
    Json(data): Json<RSSUpdate>,
) -> Response {
    spawn_runtime_response(
        runtime,
        move |runtime| runtime.update_rss(rss_id, data),
        |updated| {
            conditional_message_response(
                updated,
                "Update RSS successfully.",
                "更新 RSS 成功。",
                "Update RSS failed.",
                "更新 RSS 失败。",
            )
        },
    )
    .await
}
