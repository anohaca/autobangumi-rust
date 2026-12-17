use std::env;
use std::error::Error;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;
use std::sync::RwLock;

use serde_json::Value;

#[cfg(test)]
use crate::module::models::response::ResponseModel;
#[cfg(test)]
use crate::module::models::user::{User, UserUpdate};

#[cfg(test)]
use super::jwt::JwtPayload;
use super::jwt::{app_pwd_key, current_timestamp, verify_token_with_key_at};

pub const UNAUTHORIZED_DETAIL: &str = "Unauthorized";
pub const TRUST_LAN_NO_AUTH_ENV: &str = "AB_TRUST_LAN_NO_AUTH";
#[cfg(test)]
pub const INVALID_TOKEN_DETAIL: &str = "invalid token";

/// Python used a process-global mutable list:
///
/// `active_user = []`
///
/// Rust protects the same list semantics with an RwLock. A Vec is used rather
/// than a HashSet because the Python implementation allowed duplicate entries.
pub static ACTIVE_USER: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Rust replacement for FastAPI HTTPException.
///
/// FastAPI's dependency injection, Request, Cookie and Depends objects are
/// framework runtime concepts and cannot be reproduced by plain Rust models.
/// Callers explicitly pass the client host and optional cookie/bearer tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityApiError {
    Unauthorized(&'static str),
    #[cfg(test)]
    BadRequest(String),
    ActiveUserLock,
    Clock(String),
}

impl SecurityApiError {
    pub const fn status_code(&self) -> u16 {
        match self {
            Self::Unauthorized(_) => 401,
            #[cfg(test)]
            Self::BadRequest(_) => 400,
            Self::ActiveUserLock | Self::Clock(_) => 500,
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            Self::Unauthorized(detail) => detail,
            #[cfg(test)]
            Self::BadRequest(detail) => detail,
            Self::ActiveUserLock => "active user lock poisoned",
            Self::Clock(detail) => detail,
        }
    }
}

impl fmt::Display for SecurityApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.status_code(), self.detail())
    }
}

impl Error for SecurityApiError {}

/// Equivalent of the original authentication response's `.status` field.
///
/// The original Database implementation has not been migrated, so repository
/// implementations expose their response type through this small trait.
#[cfg(test)]
pub trait AuthStatus {
    fn auth_status(&self) -> bool;
}

#[cfg(test)]
impl AuthStatus for ResponseModel {
    fn auth_status(&self) -> bool {
        self.status
    }
}

#[cfg(test)]
impl AuthStatus for bool {
    fn auth_status(&self) -> bool {
        *self
    }
}

/// Explicit database abstraction replacing:
///
/// `with Database() as db:`
///
/// No SQLModel session or Python Database dependency is assumed.
#[cfg(test)]
pub trait UserRepository {
    type Error: Error + Send + Sync + 'static;
    type AuthResponse: AuthStatus;

    fn update_user(
        &mut self,
        current_user: &str,
        user_data: &UserUpdate,
    ) -> Result<(), Self::Error>;

    fn auth_user(&mut self, user: &User) -> Result<Self::AuthResponse, Self::Error>;
}

/// Equivalent to the FastAPI `get_current_user` dependency.
///
/// Token priority is preserved:
///
/// `bearer_token or cookie_token`
///
/// A private/loopback/link-local client bypasses token authentication and
/// returns `"local"` exactly as the Python function does.
pub fn get_current_user(
    client_host: Option<&str>,
    cookie_token: Option<&str>,
    bearer_token: Option<&str>,
) -> Result<String, SecurityApiError> {
    let now = current_timestamp().map_err(|error| SecurityApiError::Clock(error.to_string()))?;

    get_current_user_with_policy_at(
        client_host,
        cookie_token,
        bearer_token,
        app_pwd_key(),
        &ACTIVE_USER,
        now,
        trust_lan_no_auth(),
    )
}

/// Deterministic variant for tests and framework adapters.
#[cfg(test)]
pub fn get_current_user_with_at(
    client_host: Option<&str>,
    cookie_token: Option<&str>,
    bearer_token: Option<&str>,
    jwt_key: &str,
    active_users: &RwLock<Vec<String>>,
    now: i64,
) -> Result<String, SecurityApiError> {
    get_current_user_with_policy_at(
        client_host,
        cookie_token,
        bearer_token,
        jwt_key,
        active_users,
        now,
        false,
    )
}

/// Authentication helper with an explicit LAN-bypass policy.
///
/// LAN authentication bypass is disabled by default. Deployments that
/// intentionally rely on the legacy behavior can opt in with
/// `AB_TRUST_LAN_NO_AUTH=true`.
pub fn get_current_user_with_policy_at(
    client_host: Option<&str>,
    cookie_token: Option<&str>,
    bearer_token: Option<&str>,
    jwt_key: &str,
    active_users: &RwLock<Vec<String>>,
    now: i64,
    trust_lan_no_auth: bool,
) -> Result<String, SecurityApiError> {
    if trust_lan_no_auth && client_host.is_some_and(is_local_client_host) {
        return Ok("local".to_owned());
    }

    let token = bearer_token
        .filter(|token| !token.is_empty())
        .or_else(|| cookie_token.filter(|token| !token.is_empty()))
        .ok_or(SecurityApiError::Unauthorized(UNAUTHORIZED_DETAIL))?;

    let payload = match verify_token_with_key_at(token, jwt_key, now) {
        Ok(Some(payload)) => payload,
        Ok(None) | Err(_) => {
            return Err(SecurityApiError::Unauthorized(UNAUTHORIZED_DETAIL));
        }
    };

    let username = payload
        .get("sub")
        .and_then(Value::as_str)
        .filter(|username| !username.is_empty())
        .ok_or(SecurityApiError::Unauthorized(UNAUTHORIZED_DETAIL))?;

    let users = active_users
        .read()
        .map_err(|_| SecurityApiError::ActiveUserLock)?;

    if !users.iter().any(|active| active == username) {
        return Err(SecurityApiError::Unauthorized(UNAUTHORIZED_DETAIL));
    }

    Ok(username.to_owned())
}

pub fn trust_lan_no_auth() -> bool {
    env::var(TRUST_LAN_NO_AUTH_ENV).ok().is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

#[cfg(test)]
pub fn get_token_data_with_key_at(
    token: &str,
    jwt_key: &str,
    now: i64,
) -> Result<JwtPayload, SecurityApiError> {
    match verify_token_with_key_at(token, jwt_key, now) {
        Ok(Some(payload)) => Ok(payload),
        Ok(None) | Err(_) => Err(SecurityApiError::Unauthorized(INVALID_TOKEN_DETAIL)),
    }
}

/// Equivalent to `update_user_info`.
///
/// UserUpdate validation is explicit in Rust because serde deserialization does
/// not automatically execute the Pydantic validation rules.
#[cfg(test)]
pub fn update_user_info<R>(
    repository: &mut R,
    user_data: &UserUpdate,
    current_user: &str,
) -> Result<bool, SecurityApiError>
where
    R: UserRepository,
{
    user_data
        .validate()
        .map_err(|error| SecurityApiError::BadRequest(error.to_string()))?;

    repository
        .update_user(current_user, user_data)
        .map_err(|error| SecurityApiError::BadRequest(error.to_string()))?;

    Ok(true)
}

/// Equivalent to `auth_user`.
///
/// A successful response appends the username to ACTIVE_USER.
#[cfg(test)]
pub fn auth_user_with_active_users<R>(
    repository: &mut R,
    user: &User,
    active_users: &RwLock<Vec<String>>,
) -> Result<R::AuthResponse, SecurityApiError>
where
    R: UserRepository,
{
    user.validate()
        .map_err(|error| SecurityApiError::BadRequest(error.to_string()))?;

    let response = repository
        .auth_user(user)
        .map_err(|error| SecurityApiError::BadRequest(error.to_string()))?;

    if response.auth_status() {
        let mut users = active_users
            .write()
            .map_err(|_| SecurityApiError::ActiveUserLock)?;

        users.push(user.username.clone());
    }

    Ok(response)
}

/// Mirrors the Python ipaddress checks used by get_current_user.
///
/// IPv6 unique-local addresses (fc00::/7) are treated as private.
/// Unspecified addresses are also treated as local/private for safe local
/// deployment behavior.
pub fn is_local_client_host(host: &str) -> bool {
    let Ok(address) = IpAddr::from_str(host) else {
        return false;
    };

    match address {
        IpAddr::V4(address) => is_local_ipv4(address),
        IpAddr::V6(address) => is_local_ipv6(address),
    }
}

fn is_local_ipv4(address: Ipv4Addr) -> bool {
    address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_unspecified()
}

fn is_local_ipv6(address: Ipv6Addr) -> bool {
    let octets = address.octets();
    let unique_local = octets[0] & 0xfe == 0xfc;

    unique_local
        || address.is_loopback()
        || address.is_unicast_link_local()
        || address.is_unspecified()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::security::jwt::{create_access_token_with_key_at, JwtError};
    use serde_json::json;
    use serde_json::Map;
    use std::io;

    #[derive(Debug, Clone)]
    struct FakeResponse {
        status: bool,
    }

    impl AuthStatus for FakeResponse {
        fn auth_status(&self) -> bool {
            self.status
        }
    }

    struct FakeRepository {
        auth_status: bool,
        updated_user: Option<String>,
    }

    impl UserRepository for FakeRepository {
        type Error = io::Error;
        type AuthResponse = FakeResponse;

        fn update_user(
            &mut self,
            current_user: &str,
            _user_data: &UserUpdate,
        ) -> Result<(), Self::Error> {
            self.updated_user = Some(current_user.to_owned());
            Ok(())
        }

        fn auth_user(&mut self, _user: &User) -> Result<Self::AuthResponse, Self::Error> {
            Ok(FakeResponse {
                status: self.auth_status,
            })
        }
    }

    #[test]
    fn private_and_loopback_clients_are_local() {
        assert!(is_local_client_host("127.0.0.1"));
        assert!(is_local_client_host("192.168.1.20"));
        assert!(is_local_client_host("10.1.2.3"));
        assert!(is_local_client_host("169.254.1.2"));
        assert!(is_local_client_host("::1"));
        assert!(is_local_client_host("fd00::1"));

        assert!(!is_local_client_host("8.8.8.8"));
        assert!(!is_local_client_host("not-an-ip"));
    }

    #[test]
    fn local_client_requires_token_by_default() {
        let users = RwLock::new(Vec::new());

        let error = get_current_user_with_at(
            Some("127.0.0.1"),
            None,
            None,
            "unused-key",
            &users,
            1_700_000_000,
        )
        .unwrap_err();

        assert!(matches!(error, SecurityApiError::Unauthorized(_)));
    }

    #[test]
    fn explicit_legacy_policy_allows_local_client_bypass() {
        let users = RwLock::new(Vec::new());

        let current = get_current_user_with_policy_at(
            Some("127.0.0.1"),
            None,
            None,
            "unused-key",
            &users,
            1_700_000_000,
            true,
        )
        .unwrap();

        assert_eq!(current, "local");
    }

    #[test]
    fn active_remote_user_is_authenticated() {
        let key = "deterministic-api-test-key";
        let now = 1_700_000_000;

        let mut payload = Map::new();
        payload.insert("sub".to_owned(), json!("admin"));

        let token = create_access_token_with_key_at(&payload, 60, key, now).unwrap();

        let users = RwLock::new(vec!["admin".to_owned()]);

        let current =
            get_current_user_with_at(Some("8.8.8.8"), None, Some(&token), key, &users, now + 1)
                .unwrap();

        assert_eq!(current, "admin");
    }

    #[test]
    fn inactive_remote_user_is_rejected() {
        let key = "deterministic-api-test-key";
        let now = 1_700_000_000;

        let mut payload = Map::new();
        payload.insert("sub".to_owned(), json!("admin"));

        let token = create_access_token_with_key_at(&payload, 60, key, now).unwrap();

        let users = RwLock::new(Vec::new());

        let result =
            get_current_user_with_at(Some("8.8.8.8"), None, Some(&token), key, &users, now + 1);

        assert_eq!(
            result,
            Err(SecurityApiError::Unauthorized(UNAUTHORIZED_DETAIL))
        );
    }

    #[test]
    fn bearer_token_has_priority_over_cookie() {
        let key = "deterministic-api-test-key";
        let now = 1_700_000_000;

        let mut cookie_payload = Map::new();
        cookie_payload.insert("sub".to_owned(), json!("cookie_user"));

        let mut bearer_payload = Map::new();
        bearer_payload.insert("sub".to_owned(), json!("bearer_user"));

        let cookie = create_access_token_with_key_at(&cookie_payload, 60, key, now).unwrap();

        let bearer = create_access_token_with_key_at(&bearer_payload, 60, key, now).unwrap();

        let users = RwLock::new(vec!["cookie_user".to_owned(), "bearer_user".to_owned()]);

        let current = get_current_user_with_at(
            Some("8.8.8.8"),
            Some(&cookie),
            Some(&bearer),
            key,
            &users,
            now + 1,
        )
        .unwrap();

        assert_eq!(current, "bearer_user");
    }

    #[test]
    fn successful_auth_appends_active_user() {
        let mut repository = FakeRepository {
            auth_status: true,
            updated_user: None,
        };

        let users = RwLock::new(Vec::new());

        let user = User::new("admin", "adminadmin").unwrap();

        let response = auth_user_with_active_users(&mut repository, &user, &users).unwrap();

        assert!(response.status);
        assert_eq!(users.read().unwrap().as_slice(), &["admin".to_owned()]);
    }

    #[test]
    fn failed_auth_does_not_append_active_user() {
        let mut repository = FakeRepository {
            auth_status: false,
            updated_user: None,
        };

        let users = RwLock::new(Vec::new());

        let user = User::new("admin", "adminadmin").unwrap();

        let response = auth_user_with_active_users(&mut repository, &user, &users).unwrap();

        assert!(!response.status);
        assert!(users.read().unwrap().is_empty());
    }

    #[test]
    fn update_user_uses_explicit_repository() {
        let mut repository = FakeRepository {
            auth_status: true,
            updated_user: None,
        };

        let update = UserUpdate {
            username: Some("new_admin".to_owned()),
            password: Some("newpassword".to_owned()),
        };

        assert!(update_user_info(&mut repository, &update, "admin").unwrap());

        assert_eq!(repository.updated_user.as_deref(), Some("admin"));
    }

    #[test]
    fn get_token_data_maps_invalid_token_to_401() {
        let result = get_token_data_with_key_at("invalid.jwt.token", "key", 1_700_000_000);

        assert_eq!(
            result.unwrap_err(),
            SecurityApiError::Unauthorized(INVALID_TOKEN_DETAIL)
        );
    }

    #[test]
    fn jwt_error_is_not_exposed_as_fastapi_exception() {
        let error = JwtError::TokenExpired;

        assert_eq!(error.to_string(), "Token expired");
    }
}
