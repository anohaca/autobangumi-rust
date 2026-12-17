use std::sync::Arc;

use axum::extract::{Form, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

use crate::module::models::user::UserUpdate;
use crate::runtime::{login_response_payload, token_payload, update_user_payload};
use crate::server::auth::{runtime_handle, AuthenticatedRuntime};
use crate::server::response::{detail_response, json_response, with_cookies};
use crate::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct LoginForm {
    username: String,
    password: String,
}

pub(crate) const PREFIX: &str = "/auth";
pub(crate) const TAG: &str = "auth";

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/login", post(login_handler))
        .route("/refresh_token", post(refresh_token_handler))
        .route("/logout", post(logout_handler))
        .route("/update", post(update_user_handler))
}

pub(crate) async fn login_handler(
    State(state): State<Arc<AppState>>,
    Form(form): Form<LoginForm>,
) -> Response {
    let runtime = match runtime_handle(&state) {
        Ok(runtime) => runtime,
        Err(error) => return error.into_response(),
    };

    let username = form.username;
    let password = form.password;
    match tokio::task::spawn_blocking(move || {
        let mut cookies = crate::module::api::auth::ResponseCookies::default();
        let result = runtime.auth_api().login(&username, &password, &mut cookies);
        (result, cookies)
    })
    .await
    {
        Ok((Ok(result), cookies)) => {
            let (status_code, payload) = login_response_payload(&result);
            with_cookies(json_response(status_code, payload), &cookies)
        }
        Ok((Err(error), _)) => detail_response(StatusCode::INTERNAL_SERVER_ERROR.as_u16(), error),
        Err(error) => detail_response(StatusCode::INTERNAL_SERVER_ERROR.as_u16(), error),
    }
}

pub(crate) async fn refresh_token_handler(
    AuthenticatedRuntime(runtime, current_user): AuthenticatedRuntime,
) -> Response {
    match tokio::task::spawn_blocking(move || {
        let mut cookies = crate::module::api::auth::ResponseCookies::default();
        let result = runtime.auth_api().refresh(&current_user, &mut cookies);
        (result, cookies)
    })
    .await
    {
        Ok((Ok(result), cookies)) => {
            with_cookies(json_response(200, token_payload(&result)), &cookies)
        }
        Ok((Err(error), _)) => detail_response(StatusCode::INTERNAL_SERVER_ERROR.as_u16(), error),
        Err(error) => detail_response(StatusCode::INTERNAL_SERVER_ERROR.as_u16(), error),
    }
}

pub(crate) async fn logout_handler(
    AuthenticatedRuntime(runtime, current_user): AuthenticatedRuntime,
) -> Response {
    match tokio::task::spawn_blocking(move || {
        let mut cookies = crate::module::api::auth::ResponseCookies::default();
        let result = runtime.auth_api().logout(&current_user, &mut cookies);
        (result, cookies)
    })
    .await
    {
        Ok((Ok(result), cookies)) => with_cookies(
            json_response(
                result.status_code as u16,
                serde_json::json!({
                    "msg_en": result.content.msg_en,
                    "msg_zh": result.content.msg_zh,
                }),
            ),
            &cookies,
        ),
        Ok((Err(error), _)) => detail_response(StatusCode::INTERNAL_SERVER_ERROR.as_u16(), error),
        Err(error) => detail_response(StatusCode::INTERNAL_SERVER_ERROR.as_u16(), error),
    }
}

pub(crate) async fn update_user_handler(
    AuthenticatedRuntime(runtime, current_user): AuthenticatedRuntime,
    Json(user_data): Json<UserUpdate>,
) -> Response {
    if current_user == "local" {
        return detail_response(401, "Account updates require authenticated user identity");
    }
    match tokio::task::spawn_blocking(move || {
        let mut cookies = crate::module::api::auth::ResponseCookies::default();
        let result = runtime
            .auth_api()
            .update_user(&current_user, &user_data, &mut cookies);
        (result, cookies)
    })
    .await
    {
        Ok((Ok(Some(result)), cookies)) => {
            with_cookies(json_response(200, update_user_payload(&result)), &cookies)
        }
        Ok((Ok(None), _)) => detail_response(StatusCode::NOT_FOUND.as_u16(), "User not found"),
        Ok((Err(error), _)) => detail_response(StatusCode::BAD_REQUEST.as_u16(), error),
        Err(error) => detail_response(StatusCode::INTERNAL_SERVER_ERROR.as_u16(), error),
    }
}
