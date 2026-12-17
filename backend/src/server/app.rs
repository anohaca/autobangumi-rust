use std::env;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::sync::Notify;

use crate::module::conf::{setup_logger_with_settings, LogLevel, Settings, VERSION};
use crate::runtime::AppRuntime;
use crate::server::router::build_router_with_state;

#[cfg(test)]
use crate::module::models::config::Config;
#[cfg(test)]
use crate::server::auth::require_user;
#[cfg(test)]
use crate::server::handlers::bangumi::{completed_time, episode_label, zero_pad};
#[cfg(test)]
use crate::server::router::{
    add_cors_headers, build_router, content_type_for, is_safe_relative_path, serve_file,
    serve_frontend_file,
};
#[cfg(test)]
use axum::body::Body;
#[cfg(test)]
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
};
#[cfg(test)]
use axum::http::{HeaderMap, HeaderValue, StatusCode};
#[cfg(test)]
use std::path::Path as FsPath;

pub const API_PREFIX: &str = "/api";
pub const API_V1_PREFIX: &str = "/api/v1";
pub const POSTERS_PATH: &str = "/posters/{path:path}";
pub const ASSETS_PATH: &str = "/assets";
pub const IMAGES_PATH: &str = "/images";
pub const CORS_ALLOW_ORIGIN_REGEX: &str = r"^https?://(localhost|127\.0\.0\.1|10(?:\.\d{1,3}){3}|192\.168(?:\.\d{1,3}){2}|172\.(?:1[6-9]|2\d|3[01])(?:\.\d{1,3}){2}|[A-Za-z0-9-]+\.local):7789$";
pub const CORS_METHODS: &[&str] = &["GET", "POST", "PATCH", "DELETE", "OPTIONS"];
pub const CORS_HEADERS: &[&str] = &["Authorization", "Content-Type"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorsConfig {
    pub allow_origin_regex: &'static str,
    pub allow_credentials: bool,
    pub allow_methods: &'static [&'static str],
    pub allow_headers: &'static [&'static str],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticMount {
    pub route: &'static str,
    pub directory: &'static str,
    pub name: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDescriptor {
    pub api_prefix: &'static str,
    pub cors: CorsConfig,
    pub static_mounts: Vec<StaticMount>,
    pub frontend_enabled: bool,
}

pub fn create_app() -> AppDescriptor {
    let frontend_enabled = VERSION != "DEV_VERSION";
    let static_mounts = if frontend_enabled {
        vec![
            StaticMount {
                route: ASSETS_PATH,
                directory: "dist/assets",
                name: "assets",
            },
            StaticMount {
                route: IMAGES_PATH,
                directory: "dist/images",
                name: "images",
            },
        ]
    } else {
        Vec::new()
    };

    AppDescriptor {
        api_prefix: API_PREFIX,
        cors: CorsConfig {
            allow_origin_regex: CORS_ALLOW_ORIGIN_REGEX,
            allow_credentials: true,
            allow_methods: CORS_METHODS,
            allow_headers: CORS_HEADERS,
        },
        static_mounts,
        frontend_enabled,
    }
}

pub fn server_host() -> String {
    if env::var_os("IPV6").is_some() {
        "::".to_owned()
    } else {
        env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_owned())
    }
}

#[derive(Clone)]
pub struct AppState {
    pub descriptor: AppDescriptor,
    pub version: &'static str,
    pub first_run: bool,
    pub runtime: Option<Arc<AppRuntime>>,
    pub shutdown: Arc<Notify>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            descriptor: create_app(),
            version: VERSION,
            first_run: !PathBuf::from("data/data.db").exists(),
            runtime: None,
            shutdown: Arc::new(Notify::new()),
        }
    }

    pub fn with_runtime(runtime: Arc<AppRuntime>) -> Self {
        Self {
            descriptor: create_app(),
            version: VERSION,
            first_run: runtime.first_run(),
            runtime: Some(runtime),
            shutdown: Arc::new(Notify::new()),
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

fn configured_port(settings: &Settings) -> Result<u16, String> {
    let configured = match env::var("AB_WEBUI_PORT") {
        Ok(value) => value
            .parse::<i64>()
            .map_err(|_| format!("AB_WEBUI_PORT must be an integer, got {value:?}"))?,
        Err(env::VarError::NotPresent) => settings.program.webui_port,
        Err(error) => return Err(format!("failed to read AB_WEBUI_PORT: {error}")),
    };

    u16::try_from(configured)
        .map_err(|_| format!("webui_port must be between 0 and 65535, got {}", configured))
}

async fn shutdown_signal(shutdown: Arc<Notify>) {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            eprintln!("failed to install Ctrl-C handler: {error}");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => eprintln!("failed to install SIGTERM handler: {error}"),
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
        _ = shutdown.notified() => {},
    }
}

pub async fn run() {
    let settings = match Settings::load_or_init() {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("failed to load Rust settings: {error}");
            std::process::exit(1);
        }
    };

    if let Err(error) = setup_logger_with_settings(LogLevel::Info, true, &settings) {
        eprintln!("failed to initialize logging: {error}");
        std::process::exit(1);
    }

    let runtime = match AppRuntime::open(settings.clone()) {
        Ok(runtime) => Arc::new(runtime),
        Err(error) => {
            log::error!("failed to initialize Rust application runtime: {error}");
            std::process::exit(1);
        }
    };

    let startup_runtime = Arc::clone(&runtime);
    match tokio::task::spawn_blocking(move || startup_runtime.startup_program()).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => {
            if !runtime.database_missing {
                log::warn!("AutoBangumi startup did not start the program: {error}");
            }
        }
        Err(error) => {
            log::error!("failed to run startup workflow: {error}");
            std::process::exit(1);
        }
    }

    let host = server_host();
    let port = match configured_port(&settings) {
        Ok(port) => port,
        Err(error) => {
            log::error!("invalid server configuration: {error}");
            std::process::exit(1);
        }
    };

    let address = format!("{host}:{port}");
    let listener = match TcpListener::bind(&address).await {
        Ok(listener) => listener,
        Err(error) => {
            log::error!("failed to bind Rust server on {address}: {error}");
            std::process::exit(1);
        }
    };

    log::info!("AutoBangumi Rust server listening on http://{address}");

    let state = Arc::new(AppState::with_runtime(Arc::clone(&runtime)));
    let shutdown = Arc::clone(&state.shutdown);
    if let Err(error) = axum::serve(
        listener,
        build_router_with_state(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(shutdown))
    .await
    {
        eprintln!("Rust server stopped with an error: {error}");
        std::process::exit(1);
    }

    let _ = runtime.stop_program();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::auth::cookie_value;
    use axum::body::to_bytes;
    use axum::http::header::{AUTHORIZATION, COOKIE};
    use axum::http::Request;
    use serde_json::Value;
    use tower::util::ServiceExt;

    #[test]
    fn app_descriptor_keeps_python_mounts_and_cors_contract() {
        let app = create_app();

        assert_eq!(app.api_prefix, "/api");
        assert_eq!(app.cors.allow_methods, CORS_METHODS);
        assert_eq!(app.cors.allow_headers, CORS_HEADERS);
        assert_eq!(app.static_mounts.is_empty(), !app.frontend_enabled);
    }

    #[tokio::test]
    async fn status_endpoint_is_reachable_before_business_runtime_is_wired() {
        let response = build_router()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/program/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = to_bytes(response.into_body(), 8 * 1024).await.unwrap();
        let payload: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["status"], false);
        assert_eq!(payload["runtime_ready"], false);
        assert!(payload["version"].is_string());
    }

    #[tokio::test]
    async fn authenticated_handlers_keep_runtime_unavailable_response() {
        let response = build_router()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/config/get")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), 8 * 1024).await.unwrap();
        let payload: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            payload["detail"],
            "Rust application runtime is not initialized."
        );
    }

    #[tokio::test]
    async fn unknown_api_route_is_explicitly_not_found() {
        let response = build_router()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/not-real")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn shutdown_signal_returns_when_application_notifies() {
        let shutdown = Arc::new(Notify::new());
        shutdown.notify_one();
        shutdown_signal(shutdown).await;
    }

    #[test]
    fn paths_with_parent_components_are_rejected() {
        assert!(!is_safe_relative_path("../secret"));
        assert!(!is_safe_relative_path("assets/../../secret"));
        assert!(is_safe_relative_path("assets/app.js"));
    }

    #[test]
    fn pure_server_helpers_keep_response_and_path_contracts() {
        assert!(!server_host().is_empty());

        assert_eq!(episode_label(1, 1.0), "S01E01");
        assert_eq!(episode_label(2, 2.5), "S02E2.5");
        assert_eq!(zero_pad("7", 2), "07");
        assert_eq!(zero_pad("123", 2), "123");
        assert_eq!(completed_time(0), "");
        assert!(!completed_time(1_700_000_000).is_empty());

        assert_eq!(
            content_type_for(FsPath::new("index.html")),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            content_type_for(FsPath::new("app.css")),
            "text/css; charset=utf-8"
        );
        assert_eq!(
            content_type_for(FsPath::new("app.js")),
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type_for(FsPath::new("manifest.webmanifest")),
            "application/json; charset=utf-8"
        );
        assert_eq!(content_type_for(FsPath::new("icon.svg")), "image/svg+xml");
        assert_eq!(content_type_for(FsPath::new("icon.png")), "image/png");
        assert_eq!(content_type_for(FsPath::new("icon.jpeg")), "image/jpeg");
        assert_eq!(content_type_for(FsPath::new("icon.ico")), "image/x-icon");
        assert_eq!(
            content_type_for(FsPath::new("unknown.bin")),
            "application/octet-stream"
        );
    }

    #[test]
    fn request_and_cors_helpers_accept_valid_values_and_reject_invalid_values() {
        let mut headers = HeaderMap::new();
        headers.insert(
            COOKIE,
            HeaderValue::from_static("other=x; token=abc; last=z"),
        );
        headers.insert(
            "x-autobangumi-client-host",
            HeaderValue::from_static("127.0.0.1"),
        );
        assert!(require_user(&headers).is_err());
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_static("Bearer bearer-token"),
        );
        headers.remove("x-autobangumi-client-host");
        assert!(require_user(&headers).is_err());
        assert!(require_user(&HeaderMap::new()).is_err());
        assert_eq!(
            cookie_value("token=abc; other=x", "token"),
            Some("abc".to_owned())
        );
        assert_eq!(cookie_value("other=x", "token"), None);
        assert_eq!(cookie_value("token=", "token"), Some(String::new()));

        let mut cors = HeaderMap::new();
        add_cors_headers(&mut cors, Some("http://localhost:7789"));
        assert_eq!(
            cors.get(ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
            "http://localhost:7789"
        );
        assert_eq!(cors.get(ACCESS_CONTROL_ALLOW_CREDENTIALS).unwrap(), "true");
        add_cors_headers(&mut cors, Some("http://evil.example:7789"));
        assert_eq!(
            cors.get(ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
            "http://localhost:7789"
        );
        add_cors_headers(&mut cors, None);
        assert!(cors.get(ACCESS_CONTROL_ALLOW_METHODS).is_some());
    }

    #[test]
    fn settings_port_and_file_serving_helpers_cover_success_and_errors() {
        let settings = Settings::from_config(Config::default(), "test-config.json");
        assert_eq!(configured_port(&settings).unwrap(), 7892);
        assert_eq!(
            serve_file(PathBuf::from("missing-file.js")).status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            serve_file(PathBuf::from("../secret")).status(),
            StatusCode::BAD_REQUEST
        );

        assert_eq!(
            serve_file(PathBuf::from("Cargo.toml")).status(),
            StatusCode::OK
        );
        assert_eq!(serve_frontend_file("").status(), StatusCode::NOT_FOUND);
        assert_eq!(
            serve_frontend_file("../secret").status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            serve_frontend_file("missing.js").status(),
            StatusCode::NOT_FOUND
        );
    }
}
