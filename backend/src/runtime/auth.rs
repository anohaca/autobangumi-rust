use std::env;
use std::sync::Arc;

use cookie::{Cookie, SameSite};

use serde_json::{Map, Value};

use crate::module::api::auth::{
    AccessTokenProvider, AuthApi, AuthSecurity, LoginResponse, ResponseCookies, TokenResponse,
    UpdateUserResponse,
};
use crate::module::database::user::{SqliteUserRepository, UserDatabase, UserDatabaseError};
use crate::module::models::response::ResponseModel;
use crate::module::models::user::{UserLogin, UserUpdate};
use crate::module::security::api::ACTIVE_USER;
use crate::module::security::jwt::{create_access_token_with_key_at, current_timestamp};

use super::AppRuntime;

impl AppRuntime {
    pub fn auth_api(&self) -> AuthApi<SqliteAuthSecurity, RuntimeTokenProvider> {
        AuthApi::new(
            SqliteAuthSecurity {
                users: Arc::clone(&self.users),
            },
            RuntimeTokenProvider {
                key: Arc::clone(&self.jwt_key),
            },
        )
    }
}

#[derive(Clone)]
pub struct SqliteAuthSecurity {
    pub(super) users: Arc<SqliteUserRepository>,
}

impl AuthSecurity for SqliteAuthSecurity {
    fn auth_user(&self, username: &str, password: &str) -> Result<ResponseModel, String> {
        let database = UserDatabase::new(Arc::clone(&self.users));
        let user = UserLogin {
            username: username.to_owned(),
            password: password.to_owned(),
        };

        match database.auth_user(&user) {
            Ok(response) if response.status => {
                ACTIVE_USER
                    .write()
                    .map_err(|_| "active user lock poisoned".to_owned())?
                    .push(username.to_owned());
                Ok(response)
            }
            Ok(response) => Ok(response),
            Err(UserDatabaseError::AuthenticationFailed(response)) => Ok(response),
            Err(error) => Err(error.to_string()),
        }
    }

    fn remove_active_user(&self, username: &str) -> Result<(), String> {
        let mut users = ACTIVE_USER
            .write()
            .map_err(|_| "active user lock poisoned".to_owned())?;
        users.retain(|active| active != username);
        Ok(())
    }

    fn update_user_info(&self, user_data: &UserUpdate, old_user: &str) -> Result<bool, String> {
        user_data.validate().map_err(|error| error.to_string())?;
        let database = UserDatabase::new(Arc::clone(&self.users));
        database
            .update_user(old_user, user_data)
            .map(|_| true)
            .map_err(|error| error.to_string())
    }

    fn replace_active_user(&self, old_user: &str, new_user: &str) -> Result<(), String> {
        let mut users = ACTIVE_USER
            .write()
            .map_err(|_| "active user lock poisoned".to_owned())?;
        for active in users.iter_mut() {
            if active == old_user {
                *active = new_user.to_owned();
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct RuntimeTokenProvider {
    pub(super) key: Arc<str>,
}

impl AccessTokenProvider for RuntimeTokenProvider {
    fn create_access_token(&self, subject: &str, expires_seconds: u64) -> Result<String, String> {
        let expires_seconds = i64::try_from(expires_seconds)
            .map_err(|_| "token lifetime exceeds supported range".to_owned())?;
        let now = current_timestamp().map_err(|error| error.to_string())?;
        let mut data = Map::new();
        data.insert("sub".to_owned(), Value::String(subject.to_owned()));

        create_access_token_with_key_at(&data, expires_seconds, &self.key, now)
            .map_err(|error| error.to_string())
    }
}

pub fn token_payload(token: &TokenResponse) -> Value {
    serde_json::json!({
        "access_token": token.access_token,
        "token_type": token.token_type,
    })
}

pub fn update_user_payload(response: &UpdateUserResponse) -> Value {
    serde_json::json!({
        "access_token": response.access_token,
        "token_type": response.token_type,
        "message": response.message,
    })
}

pub fn login_response_payload(response: &LoginResponse) -> (u16, Value) {
    match response {
        LoginResponse::Token(token) => (200, token_payload(token)),
        LoginResponse::Error(response) => (
            response.status_code as u16,
            serde_json::json!({
                "msg_en": response.content.msg_en,
                "msg_zh": response.content.msg_zh,
            }),
        ),
    }
}

pub fn response_cookies_header(cookies: &ResponseCookies) -> Vec<String> {
    let secure = secure_auth_cookie();
    cookies
        .operations
        .iter()
        .map(|operation| match operation {
            crate::module::api::auth::CookieOperation::Set(cookie) => {
                Cookie::build((cookie.key.clone(), cookie.value.clone()))
                    .http_only(cookie.http_only)
                    .same_site(SameSite::Lax)
                    .secure(secure)
                    .path("/")
                    .max_age(cookie::time::Duration::seconds(
                        i64::try_from(cookie.max_age.unwrap_or(0)).unwrap_or(i64::MAX),
                    ))
                    .build()
                    .to_string()
            }
            crate::module::api::auth::CookieOperation::Delete(key) => {
                Cookie::build((key.clone(), String::new()))
                    .http_only(true)
                    .same_site(SameSite::Lax)
                    .secure(secure)
                    .path("/")
                    .max_age(cookie::time::Duration::ZERO)
                    .build()
                    .to_string()
            }
        })
        .collect()
}

fn secure_auth_cookie() -> bool {
    env::var("AB_COOKIE_SECURE").ok().is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}
