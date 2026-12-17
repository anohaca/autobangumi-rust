use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;

/// SQLModel metadata from the Python implementation.
///
/// Table:
/// - name: `user`
/// - primary key: `id`
///
/// Validation:
/// - username length: 4..=20 characters
/// - username characters: ASCII `a-z`, `A-Z`, `0-9`, `_`
/// - password minimum length: 8 characters
pub const USERNAME_MIN_LENGTH: usize = 4;
pub const USERNAME_MAX_LENGTH: usize = 20;
pub const USERNAME_PATTERN: &str = r"^[a-zA-Z0-9_]+$";
pub const PASSWORD_MIN_LENGTH: usize = 8;

fn default_username() -> String {
    "admin".to_owned()
}

fn default_password() -> String {
    "adminadmin".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserValidationError {
    UsernameTooShort { min: usize, actual: usize },
    UsernameTooLong { max: usize, actual: usize },
    InvalidUsernameCharacter,
    PasswordTooShort { min: usize, actual: usize },
}

impl fmt::Display for UserValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UsernameTooShort { min, actual } => {
                write!(
                    f,
                    "username must contain at least {min} characters; got {actual}"
                )
            }
            Self::UsernameTooLong { max, actual } => {
                write!(
                    f,
                    "username must contain at most {max} characters; got {actual}"
                )
            }
            Self::InvalidUsernameCharacter => {
                write!(f, "username must match {USERNAME_PATTERN}")
            }
            Self::PasswordTooShort { min, actual } => {
                write!(
                    f,
                    "password must contain at least {min} characters; got {actual}"
                )
            }
        }
    }
}

impl Error for UserValidationError {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct User {
    /// Python declared `int` with `default=None`.
    /// `Option<i64>` preserves the unsaved/new-row state explicitly.
    #[serde(default)]
    pub id: Option<i64>,

    #[serde(default = "default_username")]
    pub username: String,

    #[serde(default = "default_password")]
    pub password: String,
}

impl Default for User {
    fn default() -> Self {
        Self {
            id: None,
            username: default_username(),
            password: default_password(),
        }
    }
}

impl User {
    pub fn new(
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Result<Self, UserValidationError> {
        let user = Self {
            id: None,
            username: username.into(),
            password: password.into(),
        };
        user.validate()?;
        Ok(user)
    }

    pub fn validate(&self) -> Result<(), UserValidationError> {
        validate_username(&self.username)?;
        validate_password(&self.password)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserUpdate {
    #[serde(default)]
    pub username: Option<String>,

    #[serde(default)]
    pub password: Option<String>,
}

impl UserUpdate {
    pub fn validate(&self) -> Result<(), UserValidationError> {
        if let Some(username) = &self.username {
            validate_username(username)?;
        }

        if let Some(password) = &self.password {
            validate_password(password)?;
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserLogin {
    pub username: String,
    pub password: String,
}

pub fn validate_username(username: &str) -> Result<(), UserValidationError> {
    let length = username.chars().count();

    if length < USERNAME_MIN_LENGTH {
        return Err(UserValidationError::UsernameTooShort {
            min: USERNAME_MIN_LENGTH,
            actual: length,
        });
    }

    if length > USERNAME_MAX_LENGTH {
        return Err(UserValidationError::UsernameTooLong {
            max: USERNAME_MAX_LENGTH,
            actual: length,
        });
    }

    if !username
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(UserValidationError::InvalidUsernameCharacter);
    }

    Ok(())
}

pub fn validate_password(password: &str) -> Result<(), UserValidationError> {
    let length = password.chars().count();

    if length < PASSWORD_MIN_LENGTH {
        return Err(UserValidationError::PasswordTooShort {
            min: PASSWORD_MIN_LENGTH,
            actual: length,
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_user_is_valid() {
        assert!(User::default().validate().is_ok());
    }

    #[test]
    fn username_length_is_validated() {
        assert!(validate_username("abc").is_err());
        assert!(validate_username("abcd").is_ok());
        assert!(validate_username("abcdefghijklmnopqrstu").is_err());
    }

    #[test]
    fn username_character_set_is_validated() {
        assert!(validate_username("admin_123").is_ok());
        assert!(validate_username("admin-name").is_err());
        assert!(validate_username("管理员").is_err());
    }

    #[test]
    fn password_length_is_validated() {
        assert!(validate_password("1234567").is_err());
        assert!(validate_password("12345678").is_ok());
    }

    #[test]
    fn user_update_validates_only_present_values() {
        assert!(UserUpdate::default().validate().is_ok());

        let update = UserUpdate {
            username: Some("bad!".to_owned()),
            password: None,
        };
        assert!(update.validate().is_err());
    }
}
