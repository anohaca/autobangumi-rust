use std::io::{self, SeekFrom};
use std::path::Path as FsPath;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::Query;
use axum::http::header::CONTENT_TYPE;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::Router;
use serde::Deserialize;
use tokio::fs as tokio_fs;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::auth::AuthenticatedRuntime;
use super::response::{detail_response, localized_response};
use super::AppState;

pub(crate) const PREFIX: &str = "/log";
pub(crate) const TAG: &str = "log";

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/", get(get_log_handler))
        .route("/clear", delete(clear_log_handler))
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct LogQuery {
    offset: Option<u64>,
}

struct LogChunk {
    body: Vec<u8>,
    next_offset: u64,
    reset: bool,
}

async fn read_log_chunk(path: &FsPath, requested_offset: u64) -> io::Result<LogChunk> {
    let mut file = tokio_fs::File::open(path).await?;
    let file_len = file.metadata().await?.len();
    let reset = requested_offset > file_len;
    let start = if reset { 0 } else { requested_offset };
    file.seek(SeekFrom::Start(start)).await?;

    let mut body = Vec::new();
    file.read_to_end(&mut body).await?;
    let next_offset = start.saturating_add(body.len() as u64);

    Ok(LogChunk {
        body,
        next_offset,
        reset,
    })
}

pub(crate) async fn get_log_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
    Query(query): Query<LogQuery>,
) -> Response {
    let path = match runtime.log_path() {
        Ok(path) => path,
        Err(error) => return detail_response(500, error),
    };

    match read_log_chunk(&path, query.offset.unwrap_or(0)).await {
        Ok(chunk) => Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "text/plain; charset=utf-8")
            .header("x-log-offset", chunk.next_offset.to_string())
            .header("x-log-reset", if chunk.reset { "1" } else { "0" })
            .body(Body::from(chunk.body))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(Body::from("Log file not found"))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(error) => detail_response(500, error),
    }
}

pub(crate) async fn clear_log_handler(
    AuthenticatedRuntime(runtime, _): AuthenticatedRuntime,
) -> Response {
    let path = match runtime.log_path() {
        Ok(path) => path,
        Err(error) => return detail_response(500, error),
    };

    if path.exists() {
        match tokio_fs::write(path, "").await {
            Ok(()) => localized_response(200, "Log cleared successfully.", "日志清除成功。"),
            Err(error) => detail_response(500, error),
        }
    } else {
        localized_response(
            StatusCode::NOT_ACCEPTABLE.as_u16(),
            "Log file not found.",
            "日志文件未找到。",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn log_chunk_reads_only_appended_bytes_and_detects_truncation() {
        let path = std::env::temp_dir().join(format!(
            "autobangumi-log-chunk-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, "第一行\n").unwrap();

        let first = read_log_chunk(&path, 0).await.unwrap();
        assert_eq!(first.body, "第一行\n".as_bytes());
        assert!(!first.reset);

        std::fs::write(&path, "第一行\nsecond\n").unwrap();
        let second = read_log_chunk(&path, first.next_offset).await.unwrap();
        assert_eq!(second.body, b"second\n");
        assert!(!second.reset);

        std::fs::write(&path, "x").unwrap();
        let reset = read_log_chunk(&path, second.next_offset).await.unwrap();
        assert_eq!(reset.body, b"x");
        assert!(reset.reset);

        let _ = std::fs::remove_file(path);
    }
}
