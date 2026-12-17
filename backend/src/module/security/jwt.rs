use std::error::Error;
use std::fmt;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use bcrypt::{hash, verify, BcryptError, DEFAULT_COST};
#[cfg(test)]
use bcrypt::{hash_with_salt, Version};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use rand::rngs::OsRng;
use rand::RngCore;
use serde_json::{Map, Number, Value};

/// Python generated the JWT secret once when the module was imported.
///
/// Rust keeps the same process-lifetime behavior, but initializes the secret
/// lazily on first JWT use rather than creating hidden module-import work.
static APP_PWD_KEY: OnceLock<String> = OnceLock::new();

pub type JwtPayload = Map<String, Value>;

pub fn generate_key() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn app_pwd_key() -> &'static str {
    APP_PWD_KEY.get_or_init(generate_key).as_str()
}

/// Deterministic JWT constructor for tests and callers that manage their own
/// application key.
///
/// `expires_delta_seconds` is signed so tests can deliberately create an
/// already-expired token without depending on wall-clock sleeps.
pub fn create_access_token_with_key_at(
    data: &JwtPayload,
    expires_delta_seconds: i64,
    key: &str,
    now: i64,
) -> Result<String, JwtError> {
    let expires_at = now
        .checked_add(expires_delta_seconds)
        .ok_or(JwtError::DurationOverflow)?;

    create_access_token_with_expiration(data, expires_at, key)
}

pub fn create_access_token_with_expiration(
    data: &JwtPayload,
    expires_at: i64,
    key: &str,
) -> Result<String, JwtError> {
    let mut payload = data.clone();

    payload.insert("exp".to_owned(), Value::Number(Number::from(expires_at)));

    let header = Header::new(Algorithm::HS256);

    encode(
        &header,
        &Value::Object(payload),
        &EncodingKey::from_secret(key.as_bytes()),
    )
    .map_err(JwtError::Jwt)
}

pub fn decode_token_with_key(token: &str, key: &str) -> Option<JwtPayload> {
    let mut validation = Validation::new(Algorithm::HS256);

    validation.validate_exp = false;
    validation.validate_aud = false;
    validation.required_spec_claims.clear();

    let decoded = decode::<Value>(
        token,
        &DecodingKey::from_secret(key.as_bytes()),
        &validation,
    )
    .ok()?;

    let payload = decoded.claims.as_object()?.clone();

    let username = payload.get("sub").and_then(Value::as_str)?;

    if username.is_empty() {
        return None;
    }

    Some(payload)
}

pub fn verify_token_with_key_at(
    token: &str,
    key: &str,
    now: i64,
) -> Result<Option<JwtPayload>, JwtError> {
    let Some(payload) = decode_token_with_key(token, key) else {
        return Ok(None);
    };

    let expiration = payload
        .get("exp")
        .ok_or(JwtError::MissingExpiration)
        .and_then(expiration_timestamp)?;

    if now >= expiration {
        return Err(JwtError::TokenExpired);
    }

    Ok(Some(payload))
}

fn expiration_timestamp(value: &Value) -> Result<i64, JwtError> {
    let Value::Number(number) = value else {
        return Err(JwtError::InvalidExpiration);
    };

    if let Some(value) = number.as_i64() {
        return Ok(value);
    }

    if let Some(value) = number.as_u64() {
        return i64::try_from(value).map_err(|_| JwtError::InvalidExpiration);
    }

    if let Some(value) = number.as_f64() {
        if value.is_finite() && value >= i64::MIN as f64 && value <= i64::MAX as f64 {
            return Ok(value as i64);
        }
    }

    Err(JwtError::InvalidExpiration)
}

pub fn current_timestamp() -> Result<i64, JwtError> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| JwtError::Clock(error.to_string()))?;

    i64::try_from(duration.as_secs())
        .map_err(|_| JwtError::Clock("system timestamp overflow".to_owned()))
}

/// Equivalent to Passlib bcrypt verification.
pub fn verify_password(plain_password: &str, hashed_password: &str) -> Result<bool, BcryptError> {
    verify(plain_password, hashed_password)
}

/// Equivalent to Passlib bcrypt hashing using the bcrypt crate default cost.
pub fn get_password_hash(password: &str) -> Result<String, BcryptError> {
    hash(password, DEFAULT_COST)
}

/// Deterministic bcrypt entry point.
///
/// Production `get_password_hash` intentionally uses a random salt, as the
/// Python Passlib implementation did. Tests can supply a fixed 16-byte salt
/// here to obtain a stable hash without mocking the operating-system RNG.
#[cfg(test)]
pub fn get_password_hash_with_salt(
    password: &str,
    cost: u32,
    salt: [u8; 16],
) -> Result<String, BcryptError> {
    let parts = hash_with_salt(password, cost, salt)?;

    Ok(parts.format_for_version(Version::TwoB))
}

#[derive(Debug)]
pub enum JwtError {
    Jwt(jsonwebtoken::errors::Error),
    TokenExpired,
    MissingExpiration,
    InvalidExpiration,
    DurationOverflow,
    Clock(String),
}

impl fmt::Display for JwtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Jwt(error) => {
                write!(f, "JWT error: {error}")
            }
            Self::TokenExpired => f.write_str("Token expired"),
            Self::MissingExpiration => f.write_str("JWT has no exp claim"),
            Self::InvalidExpiration => f.write_str("JWT exp claim is invalid"),
            Self::DurationOverflow => f.write_str("JWT expiration duration overflow"),
            Self::Clock(error) => {
                write!(f, "system clock error: {error}")
            }
        }
    }
}

impl Error for JwtError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Jwt(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KEY: &str = "deterministic-unit-test-secret-key";

    const OTHER_KEY: &str = "different-unit-test-secret-key";

    const NOW: i64 = 1_700_000_000;

    fn payload_with_sub() -> JwtPayload {
        let mut payload = Map::new();

        payload.insert("sub".to_owned(), json!("admin"));

        payload.insert("role".to_owned(), json!("user"));

        payload
    }

    #[test]
    fn valid_token_round_trip() {
        let payload = payload_with_sub();

        let token = create_access_token_with_key_at(&payload, 60, KEY, NOW).unwrap();

        let verified = verify_token_with_key_at(&token, KEY, NOW + 30)
            .unwrap()
            .unwrap();

        assert_eq!(verified.get("sub").and_then(Value::as_str), Some("admin"));

        assert_eq!(verified.get("role").and_then(Value::as_str), Some("user"));

        assert_eq!(verified.get("exp").and_then(Value::as_i64), Some(NOW + 60));
    }

    #[test]
    fn token_without_sub_decodes_to_none() {
        let mut payload = Map::new();

        payload.insert("role".to_owned(), json!("user"));

        let token = create_access_token_with_key_at(&payload, 60, KEY, NOW).unwrap();

        assert_eq!(decode_token_with_key(&token, KEY,), None);

        assert_eq!(
            verify_token_with_key_at(&token, KEY, NOW + 1,).unwrap(),
            None
        );
    }

    #[test]
    fn expired_token_is_rejected() {
        let payload = payload_with_sub();

        let token = create_access_token_with_key_at(&payload, 10, KEY, NOW).unwrap();

        let result = verify_token_with_key_at(&token, KEY, NOW + 10);

        assert!(matches!(result, Err(JwtError::TokenExpired)));
    }

    #[test]
    fn wrong_signature_returns_none() {
        let payload = payload_with_sub();

        let token = create_access_token_with_key_at(&payload, 60, KEY, NOW).unwrap();

        assert_eq!(
            verify_token_with_key_at(&token, OTHER_KEY, NOW + 1,).unwrap(),
            None
        );
    }

    #[test]
    fn malformed_token_returns_none() {
        assert_eq!(
            verify_token_with_key_at("this-is-not-a-jwt", KEY, NOW,).unwrap(),
            None
        );
    }

    #[test]
    fn deterministic_bcrypt_hashing_uses_fixed_salt() {
        let salt = [7_u8; 16];

        let first = get_password_hash_with_salt("adminadmin", 4, salt).unwrap();

        let second = get_password_hash_with_salt("adminadmin", 4, salt).unwrap();

        assert_eq!(first, second);

        assert!(verify_password("adminadmin", &first,).unwrap());

        assert!(!verify_password("wrong-password", &first,).unwrap());
    }

    #[test]
    fn generated_key_has_urlsafe_token_shape() {
        let key = generate_key();

        assert!(!key.is_empty());

        assert!(key.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        }));
    }
}
