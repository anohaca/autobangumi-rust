use std::sync::Arc;

use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use chrono::TimeZone;
use serde::{Deserialize, Serialize};

use crate::module::models::bangumi::BangumiUpdate;
use crate::runtime::AppRuntime;
use crate::server::auth::AuthenticatedRuntime;
use crate::server::handlers::{spawn_runtime_message_response, spawn_runtime_response};
use crate::server::response::{detail_response, json_response, localized_response};
use crate::server::streaming::streaming_json_response;
use crate::server::AppState;

pub(crate) const PREFIX: &str = "/bangumi";
pub(crate) const TAG: &str = "bangumi";

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/get/all", get(get_all_bangumi_handler))
        .route("/get/{bangumi_id}", get(get_bangumi_handler))
        .route("/local/{bangumi_id}", get(get_local_episodes_handler))
        .route(
            "/local/{bangumi_id}/refresh",
            post(refresh_local_episodes_handler),
        )
        .route("/update/{bangumi_id}", patch(update_bangumi_handler))
        .route("/delete/{bangumi_id}", delete(delete_bangumi_handler))
        .route("/delete/many", delete(delete_many_bangumi_handler))
        .route("/disable/{bangumi_id}", patch(disable_bangumi_handler))
        .route("/disable/many", patch(disable_many_bangumi_handler))
        .route("/enable/{bangumi_id}", patch(enable_bangumi_handler))
        .route("/refresh/poster/all", post(refresh_all_posters_handler))
        .route(
            "/refresh/poster/{bangumi_id}",
            post(refresh_one_poster_handler),
        )
        .route("/reset/all", post(reset_bangumi_handler))
}

#[derive(Debug, Deserialize, Default)]
struct FileOperationQuery {
    #[serde(default)]
    file: bool,
}

#[derive(Debug, Serialize)]
struct LocalEpisodesPayload {
    title: String,
    #[serde(rename = "savePath")]
    save_path: String,
    items: Vec<LocalEpisodePayload>,
    count: usize,
}

#[derive(Debug, Serialize)]
struct LocalEpisodePayload {
    label: String,
    season: i64,
    episode: f64,
    name: String,
    size: i64,
    #[serde(rename = "completedAt")]
    completed_at: i64,
    #[serde(rename = "completedTime")]
    completed_time: String,
}

async fn get_all_bangumi_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    let repository = Arc::clone(&runtime.bangumi);
    streaming_json_response(move |writer| repository.write_all_json(writer))
}

async fn get_bangumi_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(bangumi_id): Path<String>,
) -> Response {
    let not_found_id = bangumi_id.clone();
    let not_found = move || {
        json_response(
            StatusCode::NOT_ACCEPTABLE.as_u16(),
            serde_json::json!({
                "status": false,
                "status_code": 406,
                "msg_en": format!("Can't find data with {not_found_id}"),
                "msg_zh": format!("无法找到 id {not_found_id} 的数据"),
            }),
        )
    };

    let Ok(id) = bangumi_id.parse::<i64>() else {
        return not_found();
    };

    spawn_runtime_response(
        runtime,
        move |runtime| Ok::<_, String>(runtime.bangumi_by_id(id)),
        move |data| match data {
            Some(data) => Json(data).into_response(),
            None => not_found(),
        },
    )
    .await
}

async fn get_local_episodes_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(bangumi_id): Path<String>,
) -> Response {
    let Ok(id) = bangumi_id.parse::<i64>() else {
        return localized_response(
            StatusCode::NOT_FOUND.as_u16(),
            "Bangumi not found.",
            "未找到番剧。",
        );
    };

    local_episodes_response(&runtime, id)
}

async fn refresh_local_episodes_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(bangumi_id): Path<String>,
) -> Response {
    let Ok(id) = bangumi_id.parse::<i64>() else {
        return localized_response(
            StatusCode::NOT_FOUND.as_u16(),
            "Bangumi not found.",
            "未找到番剧。",
        );
    };

    if runtime.bangumi_by_id(id).is_none() {
        return localized_response(
            StatusCode::NOT_FOUND.as_u16(),
            "Bangumi not found.",
            "未找到番剧。",
        );
    }

    let runtime_for_scan = Arc::clone(&runtime);
    match tokio::task::spawn_blocking(move || runtime_for_scan.refresh_local_episodes(id)).await {
        Ok(Ok(())) => local_episodes_response(&runtime, id),
        Ok(Err(error)) => detail_response(500, error),
        Err(error) => detail_response(500, error),
    }
}

fn local_episodes_response(runtime: &AppRuntime, id: i64) -> Response {
    let Some(bangumi) = runtime.bangumi_by_id(id) else {
        return localized_response(
            StatusCode::NOT_FOUND.as_u16(),
            "Bangumi not found.",
            "未找到番剧。",
        );
    };

    let episodes = match runtime.episodes_by_bangumi(id) {
        Ok(episodes) => episodes,
        Err(error) => return detail_response(500, error),
    };

    let items = episodes
        .into_iter()
        .map(|episode| LocalEpisodePayload {
            label: episode_label(episode.season, episode.episode),
            season: episode.season,
            episode: episode.episode,
            name: episode.name,
            size: episode.size,
            completed_at: episode.completed_at,
            completed_time: completed_time(episode.completed_at),
        })
        .collect::<Vec<_>>();

    Json(LocalEpisodesPayload {
        title: bangumi.official_title,
        save_path: bangumi.save_path.unwrap_or_default(),
        count: items.len(),
        items,
    })
    .into_response()
}

async fn update_bangumi_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(bangumi_id): Path<i64>,
    Json(data): Json<BangumiUpdate>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.update_bangumi(bangumi_id, data)
    })
    .await
}

async fn delete_bangumi_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(bangumi_id): Path<String>,
    Query(query): Query<FileOperationQuery>,
) -> Response {
    let id = match parse_bangumi_id(&bangumi_id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.delete_bangumi_with_file(id, query.file)
    })
    .await
}

async fn delete_many_bangumi_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Query(query): Query<FileOperationQuery>,
    Json(bangumi_ids): Json<Vec<i64>>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.delete_bangumi_list_with_file(&bangumi_ids, query.file)
    })
    .await
}

async fn disable_bangumi_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(bangumi_id): Path<String>,
    Query(query): Query<FileOperationQuery>,
) -> Response {
    let id = match parse_bangumi_id(&bangumi_id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.set_bangumi_deleted_with_file(id, true, query.file)
    })
    .await
}

async fn disable_many_bangumi_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Query(query): Query<FileOperationQuery>,
    Json(bangumi_ids): Json<Vec<i64>>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.set_bangumi_deleted_list_with_file(&bangumi_ids, true, query.file)
    })
    .await
}

async fn enable_bangumi_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(bangumi_id): Path<String>,
) -> Response {
    let id = match parse_bangumi_id(&bangumi_id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.set_bangumi_deleted(id, false)
    })
    .await
}

async fn reset_bangumi_handler(AuthenticatedRuntime(runtime, _): AuthenticatedRuntime) -> Response {
    spawn_runtime_response(
        runtime,
        |runtime| runtime.reset_bangumi(),
        |_| {
            localized_response(
                StatusCode::OK.as_u16(),
                "Reset all rules successfully.",
                "重置所有规则成功。",
            )
        },
    )
    .await
}

async fn refresh_all_posters_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    spawn_runtime_message_response(runtime, |runtime| runtime.refresh_posters(None)).await
}

async fn refresh_one_poster_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Path(bangumi_id): Path<i64>,
) -> Response {
    spawn_runtime_message_response(runtime, move |runtime| {
        runtime.refresh_posters(Some(bangumi_id))
    })
    .await
}

pub(crate) fn episode_label(season: i64, episode: f64) -> String {
    let episode_text = if episode.fract() == 0.0 {
        (episode as i64).to_string()
    } else {
        episode.to_string()
    };
    format!("S{season:02}E{}", zero_pad(&episode_text, 2))
}

fn parse_bangumi_id(value: &str) -> Result<i64, Box<Response>> {
    value.parse().map_err(|_| {
        Box::new(localized_response(
            406,
            format!("Can't find id {value}"),
            format!("无法找到 id {value}"),
        ))
    })
}

pub(crate) fn zero_pad(value: &str, width: usize) -> String {
    if value.len() >= width {
        value.to_owned()
    } else {
        format!("{}{}", "0".repeat(width - value.len()), value)
    }
}

pub(crate) fn completed_time(timestamp: i64) -> String {
    if timestamp <= 0 {
        return String::new();
    }

    chrono::Local
        .timestamp_opt(timestamp, 0)
        .single()
        // Python's `datetime.fromtimestamp(...).isoformat()` returns a
        // timezone-naive local timestamp. Do not add Rust's `+08:00` suffix
        // here, otherwise the local-episode API changes its wire format.
        .map(|date| date.naive_local().format("%Y-%m-%dT%H:%M:%S").to_string())
        .unwrap_or_default()
}
