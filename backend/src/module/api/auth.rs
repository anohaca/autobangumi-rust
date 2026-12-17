use std::fmt;

use crate::module::api::response::{u_response, ApiResponse, JsonResponse, JsonResponseContent};
use crate::module::models::response::ResponseModel;
use crate::module::models::user::UserUpdate;

pub const TOKEN_COOKIE_NAME: &str = "token";
pub const TOKEN_MAX_AGE: u64 = 86_400;
pub const TOKEN_EXPIRES_SECONDS: u64 = 86_400;

pub trait AuthSecurity: Send + Sync {
    fn auth_user(&self, username: &str, password: &str) -> Result<ResponseModel, String>;

    fn remove_active_user(&self, username: &str) -> Result<(), String>;

    fn update_user_info(&self, user_data: &UserUpdate, old_user: &str) -> Result<bool, String>;

    fn replace_active_user(&self, old_user: &str, new_user: &str) -> Result<(), String>;
}

pub trait AccessTokenProvider: Send + Sync {
    fn create_access_token(&self, subject: &str, expires_seconds: u64) -> Result<String, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    pub key: String,
    pub value: String,
    pub http_only: bool,
    pub max_age: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieOperation {
    Set(Cookie),
    Delete(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResponseCookies {
    pub operations: Vec<CookieOperation>,
}

impl ResponseCookies {
    pub fn set_token(&mut self, token: String) {
        self.operations.push(CookieOperation::Set(Cookie {
            key: TOKEN_COOKIE_NAME.to_owned(),
            value: token,
            http_only: true,
            max_age: Some(TOKEN_MAX_AGE),
        }));
    }

    pub fn delete_token(&mut self) {
        self.operations
            .push(CookieOperation::Delete(TOKEN_COOKIE_NAME.to_owned()));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: String,
}

impl TokenResponse {
    fn bearer(token: String) -> Self {
        Self {
            access_token: token,
            token_type: "bearer".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateUserResponse {
    pub access_token: String,
    pub token_type: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginResponse {
    Token(TokenResponse),
    Error(JsonResponse),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthApiError {
    Security(String),
    Token(String),
}

impl fmt::Display for AuthApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Security(error) => write!(f, "security error: {error}"),
            Self::Token(error) => write!(f, "token error: {error}"),
        }
    }
}

impl std::error::Error for AuthApiError {}

pub struct AuthApi<S, T>
where
    S: AuthSecurity,
    T: AccessTokenProvider,
{
    security: S,
    token_provider: T,
}

impl<S, T> AuthApi<S, T>
where
    S: AuthSecurity,
    T: AccessTokenProvider,
{
    pub fn new(security: S, token_provider: T) -> Self {
        Self {
            security,
            token_provider,
        }
    }

    pub fn login(
        &self,
        username: &str,
        password: &str,
        response: &mut ResponseCookies,
    ) -> Result<LoginResponse, AuthApiError> {
        let auth_response = self
            .security
            .auth_user(username, password)
            .map_err(AuthApiError::Security)?;

        if !auth_response.status {
            return Ok(LoginResponse::Error(u_response(auth_response)));
        }

        let token = self
            .token_provider
            .create_access_token(username, TOKEN_EXPIRES_SECONDS)
            .map_err(AuthApiError::Token)?;

        response.set_token(token.clone());

        Ok(LoginResponse::Token(TokenResponse::bearer(token)))
    }

    pub fn refresh(
        &self,
        current_user: &str,
        response: &mut ResponseCookies,
    ) -> Result<TokenResponse, AuthApiError> {
        let token = self
            .token_provider
            .create_access_token(current_user, TOKEN_EXPIRES_SECONDS)
            .map_err(AuthApiError::Token)?;

        response.set_token(token.clone());

        Ok(TokenResponse::bearer(token))
    }

    pub fn logout(
        &self,
        current_user: &str,
        response: &mut ResponseCookies,
    ) -> Result<JsonResponse, AuthApiError> {
        self.security
            .remove_active_user(current_user)
            .map_err(AuthApiError::Security)?;

        response.delete_token();

        Ok(ApiResponse {
            status_code: 200,
            content: JsonResponseContent {
                msg_en: "Logout successfully.".to_owned(),
                msg_zh: "登出成功。".to_owned(),
            },
        })
    }

    pub fn update_user(
        &self,
        current_user: &str,
        user_data: &UserUpdate,
        response: &mut ResponseCookies,
    ) -> Result<Option<UpdateUserResponse>, AuthApiError> {
        let updated = self
            .security
            .update_user_info(user_data, current_user)
            .map_err(AuthApiError::Security)?;

        if !updated {
            return Ok(None);
        }

        let token_subject = user_data
            .username
            .as_deref()
            .filter(|username| !username.is_empty())
            .unwrap_or(current_user);
        if token_subject != current_user {
            self.security
                .replace_active_user(current_user, token_subject)
                .map_err(AuthApiError::Security)?;
        }

        let token = self
            .token_provider
            .create_access_token(token_subject, TOKEN_EXPIRES_SECONDS)
            .map_err(AuthApiError::Token)?;

        response.set_token(token.clone());

        Ok(Some(UpdateUserResponse {
            access_token: token,
            token_type: "bearer".to_owned(),
            message: "update success".to_owned(),
        }))
    }
}
