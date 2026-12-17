use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Component, Path as FsPath, PathBuf};
use std::sync::{Arc, LazyLock};

use axum::body::Body;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
    ACCESS_CONTROL_ALLOW_ORIGIN, CONTENT_TYPE, ORIGIN,
};
use axum::http::{HeaderValue, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::runtime::AppRuntime;
use crate::server::app::{AppState, API_PREFIX, CORS_ALLOW_ORIGIN_REGEX};
use crate::server::handlers::{auth, bangumi, config, integration, program, rss};
use crate::server::log;

static CORS_ALLOW_ORIGIN_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(CORS_ALLOW_ORIGIN_REGEX).expect("constant CORS origin regex is valid")
});

#[derive(Debug, Serialize)]
struct ApiDescriptorPayload {
    prefix: &'static str,
    routers: Vec<ApiRouterPayload>,
    runtime_ready: bool,
}

#[derive(Debug, Serialize)]
struct ApiRouterPayload {
    prefix: &'static str,
    tag: &'static str,
}

const API_GROUPS: &[(&str, &str)] = &[
    (auth::PREFIX, auth::TAG),
    (log::PREFIX, log::TAG),
    (program::PREFIX, program::TAG),
    (bangumi::PREFIX, bangumi::TAG),
    (config::PREFIX, config::TAG),
    (rss::PREFIX, rss::TAG),
    (integration::PREFIX, integration::TAG),
];

pub fn build_router() -> Router {
    build_router_with_state(Arc::new(AppState::new()))
}

pub fn build_router_with_runtime(runtime: Arc<AppRuntime>) -> Router {
    build_router_with_state(Arc::new(AppState::with_runtime(runtime)))
}

pub(crate) fn build_router_with_state(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .nest(auth::PREFIX, auth::router())
        .nest(log::PREFIX, log::router())
        .nest(program::PREFIX, program::router())
        .nest(bangumi::PREFIX, bangumi::router())
        .nest(config::PREFIX, config::router())
        .nest(rss::PREFIX, rss::router())
        .nest(integration::PREFIX, integration::router());

    Router::new()
        .route("/", get(root_handler))
        .route("/api/v1", get(api_descriptor_handler))
        .nest("/api/v1", api)
        .route("/posters/{*path}", get(posters_handler))
        .route("/assets/{*path}", get(assets_handler))
        .route("/images/{*path}", get(images_handler))
        .fallback(fallback_handler)
        .layer(middleware::from_fn(cors_middleware))
        .layer(middleware::from_fn(client_host_middleware))
        .with_state(state)
}

/// Preserve FastAPI's `request.client.host` for the authentication dependency.
pub(crate) async fn client_host_middleware(mut request: Request<Body>, next: Next) -> Response {
    const CLIENT_HOST_HEADER: &str = "x-autobangumi-client-host";

    request.headers_mut().remove(CLIENT_HOST_HEADER);
    if let Some(ConnectInfo(address)) = request.extensions().get::<ConnectInfo<SocketAddr>>() {
        if let Ok(value) = HeaderValue::from_str(&address.ip().to_string()) {
            request.headers_mut().insert(
                axum::http::header::HeaderName::from_static(CLIENT_HOST_HEADER),
                value,
            );
        }
    }

    next.run(request).await
}

async fn root_handler(State(state): State<Arc<AppState>>) -> Response {
    if state.descriptor.frontend_enabled {
        serve_frontend_file("").into_response()
    } else {
        Redirect::temporary("/docs").into_response()
    }
}

async fn api_descriptor_handler(State(state): State<Arc<AppState>>) -> Json<ApiDescriptorPayload> {
    Json(ApiDescriptorPayload {
        prefix: "/v1",
        routers: API_GROUPS
            .iter()
            .map(|(prefix, tag)| ApiRouterPayload { prefix, tag })
            .collect(),
        runtime_ready: state.runtime.is_some(),
    })
}

async fn posters_handler(Path(path): Path<String>) -> Response {
    serve_file(PathBuf::from("data/posters").join(path)).into_response()
}

async fn assets_handler(State(state): State<Arc<AppState>>, Path(path): Path<String>) -> Response {
    if !state.descriptor.frontend_enabled {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve_file(PathBuf::from("dist/assets").join(path)).into_response()
}

async fn images_handler(State(state): State<Arc<AppState>>, Path(path): Path<String>) -> Response {
    if !state.descriptor.frontend_enabled {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve_file(PathBuf::from("dist/images").join(path)).into_response()
}

async fn fallback_handler(State(state): State<Arc<AppState>>, request: Request<Body>) -> Response {
    let path = request.uri().path();

    if path.starts_with(API_PREFIX) {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "detail": "API route not found.",
                "path": path,
            })),
        )
            .into_response();
    }

    if state.descriptor.frontend_enabled {
        return serve_frontend_file(path.trim_start_matches('/')).into_response();
    }

    StatusCode::NOT_FOUND.into_response()
}

async fn cors_middleware(request: Request<Body>, next: Next) -> Response {
    let origin = request
        .headers()
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);

    if request.method() == Method::OPTIONS {
        let mut response = StatusCode::NO_CONTENT.into_response();
        add_cors_headers(response.headers_mut(), origin.as_deref());
        return response;
    }

    let mut response = next.run(request).await;
    add_cors_headers(response.headers_mut(), origin.as_deref());
    response
}

pub(crate) fn add_cors_headers(headers: &mut axum::http::HeaderMap, origin: Option<&str>) {
    let Some(origin) = origin.filter(|origin| CORS_ALLOW_ORIGIN_RE.is_match(origin)) else {
        return;
    };

    if let Ok(value) = HeaderValue::from_str(origin) {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, value);
    }
    headers.insert(
        ACCESS_CONTROL_ALLOW_CREDENTIALS,
        HeaderValue::from_static("true"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, PATCH, DELETE, OPTIONS"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type"),
    );
}

pub(crate) fn serve_frontend_file(path: &str) -> Response {
    let relative = if path.is_empty() {
        PathBuf::from("index.html")
    } else if is_safe_relative_path(path) {
        let requested = PathBuf::from(path);
        if requested.components().count() == 1 && PathBuf::from("dist").join(&requested).is_file() {
            requested
        } else {
            PathBuf::from("index.html")
        }
    } else {
        PathBuf::from("index.html")
    };

    serve_file(PathBuf::from("dist").join(relative)).into_response()
}

pub(crate) fn serve_file(path: PathBuf) -> Response {
    if !is_safe_path(&path) {
        return StatusCode::BAD_REQUEST.into_response();
    }

    match fs::read(&path) {
        Ok(body) => Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, content_type_for(&path))
            .body(Body::from(body))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            StatusCode::NOT_FOUND.into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

fn is_safe_path(path: &FsPath) -> bool {
    path.components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

pub(crate) fn is_safe_relative_path(path: &str) -> bool {
    is_safe_path(&PathBuf::from(path))
}

pub(crate) fn content_type_for(path: &FsPath) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("json") | Some("webmanifest") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use tower::util::ServiceExt;

    async fn status(method: Method, uri: &str) -> StatusCode {
        build_router()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn nested_collection_routes_keep_no_trailing_slash_contract() {
        assert_eq!(
            status(Method::GET, "/api/v1/rss").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            status(Method::GET, "/api/v1/log").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test]
    async fn mutating_routes_reject_legacy_get_methods() {
        assert_eq!(
            status(Method::GET, "/api/v1/program/start").await,
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert_eq!(
            status(Method::GET, "/api/v1/rss/refresh/all").await,
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert_eq!(
            status(Method::GET, "/api/v1/bangumi/enable/1").await,
            StatusCode::METHOD_NOT_ALLOWED
        );

        // Correct methods reach the authenticated handler; this router has no
        // runtime wired, so 503 proves the method/path itself matched.
        assert_eq!(
            status(Method::POST, "/api/v1/program/start").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            status(Method::POST, "/api/v1/rss/refresh/all").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            status(Method::PATCH, "/api/v1/bangumi/enable/1").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test]
    async fn current_rss_delete_many_method_is_delete_only() {
        assert_eq!(
            status(Method::POST, "/api/v1/rss/delete/many").await,
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert_eq!(
            status(Method::DELETE, "/api/v1/rss/delete/many").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test]
    async fn legacy_mutating_methods_and_aliases_are_removed() {
        for (method, uri) in [
            (Method::GET, "/api/v1/auth/refresh_token"),
            (Method::GET, "/api/v1/auth/logout"),
            (Method::GET, "/api/v1/log/clear"),
            (Method::DELETE, "/api/v1/bangumi/disable/1"),
            (Method::DELETE, "/api/v1/bangumi/disable/many"),
            (Method::GET, "/api/v1/bangumi/enable/1"),
            (Method::GET, "/api/v1/bangumi/refresh/poster/all"),
            (Method::GET, "/api/v1/bangumi/reset/all"),
            (Method::POST, "/api/v1/rss/enable/many"),
            (Method::POST, "/api/v1/rss/disable/many"),
            (Method::GET, "/api/v1/rss/refresh/all"),
            (Method::GET, "/api/v1/rss/refresh/1"),
        ] {
            assert_eq!(
                status(method.clone(), uri).await,
                StatusCode::METHOD_NOT_ALLOWED,
                "legacy method should be rejected: {method} {uri}"
            );
        }

        for uri in [
            "/api/v1/restart",
            "/api/v1/start",
            "/api/v1/stop",
            "/api/v1/shutdown",
            "/api/v1/status",
        ] {
            assert_eq!(
                status(Method::GET, uri).await,
                StatusCode::NOT_FOUND,
                "legacy alias should be removed: GET {uri}"
            );
        }

        for (method, uri) in [
            (Method::DELETE, "/api/v1/bangumi/delete/many/"),
            (Method::PATCH, "/api/v1/bangumi/disable/many/"),
        ] {
            assert_eq!(
                status(method, uri).await,
                StatusCode::NOT_FOUND,
                "trailing-slash alias should be removed: {uri}"
            );
        }
    }
}
