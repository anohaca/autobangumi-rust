use std::fmt;
use std::path::Path;
use std::sync::Arc;

use rusqlite::{params, OptionalExtension};

use super::SqliteConnection;
use crate::module::models::response::ResponseModel;
use crate::module::models::user::{User, UserLogin, UserUpdate};
use crate::module::security::jwt::{get_password_hash, verify_password};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserRepositoryError {
    Storage(String),
}

impl fmt::Display for UserRepositoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Storage(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for UserRepositoryError {}

pub enum UserDatabaseError {
    NotFound {
        status_code: u16,
        detail: &'static str,
    },
    AuthenticationFailed(ResponseModel),
    Repository(UserRepositoryError),
    Password(String),
}

impl fmt::Debug for UserDatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound {
                status_code,
                detail,
            } => f
                .debug_struct("NotFound")
                .field("status_code", status_code)
                .field("detail", detail)
                .finish(),
            Self::AuthenticationFailed(_) => f.write_str("AuthenticationFailed(..)"),
            Self::Repository(error) => f.debug_tuple("Repository").field(error).finish(),
            Self::Password(error) => f.debug_tuple("Password").field(error).finish(),
        }
    }
}

impl fmt::Display for UserDatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { detail, .. } => write!(f, "{detail}"),
            Self::AuthenticationFailed(_) => f.write_str("authentication failed"),
            Self::Repository(error) => write!(f, "repository error: {error}"),
            Self::Password(error) => write!(f, "password error: {error}"),
        }
    }
}

impl std::error::Error for UserDatabaseError {}

impl From<UserRepositoryError> for UserDatabaseError {
    fn from(value: UserRepositoryError) -> Self {
        Self::Repository(value)
    }
}

/// SQLite-backed user repository used by the real HTTP runtime.
///
/// The Python service stores users in the `user` SQLModel table. Keeping the
/// same table and column names lets the Rust service open an existing
/// AutoBangumi database without a second user store.
#[derive(Clone)]
pub struct SqliteUserRepository {
    connection: SqliteConnection,
}

impl SqliteUserRepository {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, UserRepositoryError> {
        let repository = Self {
            connection: SqliteConnection::open(path).map_err(UserRepositoryError::Storage)?,
        };

        repository.ensure_schema()?;

        Ok(repository)
    }

    pub fn open_in_memory() -> Result<Self, UserRepositoryError> {
        let repository = Self {
            connection: SqliteConnection::open_in_memory().map_err(UserRepositoryError::Storage)?,
        };

        repository.ensure_schema()?;

        Ok(repository)
    }

    fn ensure_schema(&self) -> Result<(), UserRepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| UserRepositoryError::Storage("user database lock poisoned".to_owned()))?;

        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS user (
                    id INTEGER NOT NULL PRIMARY KEY,
                    username TEXT NOT NULL UNIQUE,
                    password TEXT NOT NULL
                )",
            )
            .map_err(|error| UserRepositoryError::Storage(error.to_string()))
    }

    fn user_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<User> {
        Ok(User {
            id: Some(row.get(0)?),
            username: row.get(1)?,
            password: row.get(2)?,
        })
    }
}

impl SqliteUserRepository {
    pub fn find_by_username(&self, username: &str) -> Result<Option<User>, UserRepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| UserRepositoryError::Storage("user database lock poisoned".to_owned()))?;

        connection
            .query_row(
                "SELECT id, username, password FROM user WHERE username = ?1 LIMIT 1",
                params![username],
                Self::user_from_row,
            )
            .optional()
            .map_err(|error| UserRepositoryError::Storage(error.to_string()))
    }

    pub fn list_users(&self) -> Result<Vec<User>, UserRepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| UserRepositoryError::Storage("user database lock poisoned".to_owned()))?;
        let mut statement = connection
            .prepare("SELECT id, username, password FROM user ORDER BY id")
            .map_err(|error| UserRepositoryError::Storage(error.to_string()))?;

        let rows = statement
            .query_map([], Self::user_from_row)
            .map_err(|error| UserRepositoryError::Storage(error.to_string()))?;

        rows.map(|row| row.map_err(|error| UserRepositoryError::Storage(error.to_string())))
            .collect()
    }

    pub fn update_by_username(
        &self,
        username: &str,
        new_username: Option<&str>,
        new_password: Option<&str>,
    ) -> Result<Option<User>, UserRepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| UserRepositoryError::Storage("user database lock poisoned".to_owned()))?;

        let changed = connection
            .execute(
                "UPDATE user
                 SET username = COALESCE(?1, username),
                     password = COALESCE(?2, password)
                 WHERE username = ?3",
                params![new_username, new_password, username],
            )
            .map_err(|error| UserRepositoryError::Storage(error.to_string()))?;

        if changed == 0 {
            return Ok(None);
        }

        let lookup = new_username.unwrap_or(username);

        connection
            .query_row(
                "SELECT id, username, password FROM user WHERE username = ?1 LIMIT 1",
                params![lookup],
                Self::user_from_row,
            )
            .optional()
            .map_err(|error| UserRepositoryError::Storage(error.to_string()))
    }

    pub fn insert_new_user(
        &self,
        username: String,
        password: String,
    ) -> Result<User, UserRepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| UserRepositoryError::Storage("user database lock poisoned".to_owned()))?;

        connection
            .execute(
                "INSERT INTO user (username, password) VALUES (?1, ?2)",
                params![&username, &password],
            )
            .map_err(|error| UserRepositoryError::Storage(error.to_string()))?;

        Ok(User {
            id: Some(connection.last_insert_rowid()),
            username,
            password,
        })
    }
}

pub struct UserDatabase {
    repository: Arc<SqliteUserRepository>,
}

impl UserDatabase {
    pub fn new(repository: Arc<SqliteUserRepository>) -> Self {
        Self { repository }
    }

    #[cfg(test)]
    pub fn get_user(&self, username: &str) -> Result<User, UserDatabaseError> {
        self.repository
            .find_by_username(username)?
            .ok_or(UserDatabaseError::NotFound {
                status_code: 404,
                detail: "User not found",
            })
    }

    pub fn auth_user(&self, user: &UserLogin) -> Result<ResponseModel, UserDatabaseError> {
        if user.password.is_empty() {
            return Err(UserDatabaseError::AuthenticationFailed(ResponseModel {
                status_code: 401,
                status: false,
                msg_en: "Incorrect password format".to_owned(),
                msg_zh: "密码格式不正确".to_owned(),
            }));
        }

        let result = self.repository.find_by_username(&user.username)?;

        let Some(result) = result else {
            return Err(UserDatabaseError::AuthenticationFailed(ResponseModel {
                status_code: 401,
                status: false,
                msg_en: "User not found".to_owned(),
                msg_zh: "用户不存在".to_owned(),
            }));
        };

        let verified = verify_password(&user.password, &result.password)
            .map_err(|error| UserDatabaseError::Password(error.to_string()))?;

        if !verified {
            return Err(UserDatabaseError::AuthenticationFailed(ResponseModel {
                status_code: 401,
                status: false,
                msg_en: "Incorrect password".to_owned(),
                msg_zh: "密码错误".to_owned(),
            }));
        }

        Ok(ResponseModel {
            status_code: 200,
            status: true,
            msg_en: "Login successfully".to_owned(),
            msg_zh: "登录成功".to_owned(),
        })
    }

    pub fn update_user(
        &self,
        username: &str,
        update_user: &UserUpdate,
    ) -> Result<User, UserDatabaseError> {
        let new_username = update_user
            .username
            .as_deref()
            .filter(|value| !value.is_empty());

        let password_hash = update_user
            .password
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(get_password_hash)
            .transpose()
            .map_err(|error| UserDatabaseError::Password(error.to_string()))?;

        self.repository
            .update_by_username(username, new_username, password_hash.as_deref())?
            .ok_or(UserDatabaseError::NotFound {
                status_code: 404,
                detail: "User not found",
            })
    }

    pub fn add_default_user(&self) -> Result<(), UserDatabaseError> {
        let users = self.repository.list_users()?;

        if !users.is_empty() {
            return Ok(());
        }

        let password = get_password_hash("adminadmin")
            .map_err(|error| UserDatabaseError::Password(error.to_string()))?;

        self.repository
            .insert_new_user("admin".to_owned(), password)?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_repository_creates_and_updates_python_compatible_user_rows() {
        let repository = SqliteUserRepository::open_in_memory().unwrap();

        let inserted = repository
            .insert_new_user("tester".to_owned(), "password-hash".to_owned())
            .unwrap();

        assert_eq!(inserted.username, "tester");
        assert_eq!(repository.list_users().unwrap().len(), 1);
        assert_eq!(
            repository
                .find_by_username("tester")
                .unwrap()
                .unwrap()
                .password,
            "password-hash"
        );

        let updated = repository
            .update_by_username("tester", Some("renamed"), Some("new-hash"))
            .unwrap()
            .unwrap();

        assert_eq!(updated.username, "renamed");
        assert_eq!(updated.password, "new-hash");
        assert!(repository.find_by_username("tester").unwrap().is_none());
    }

    #[test]
    fn sqlite_repository_reuses_an_existing_user_table() {
        let repository = SqliteUserRepository::open_in_memory().unwrap();
        repository
            .insert_new_user("admin".to_owned(), "existing-hash".to_owned())
            .unwrap();

        let reopened = repository.clone();
        let user = reopened.find_by_username("admin").unwrap().unwrap();

        assert_eq!(user.password, "existing-hash");
    }

    #[test]
    fn sqlite_repository_and_database_cover_auth_and_update() {
        let repository = SqliteUserRepository::open_in_memory().unwrap();
        let database = UserDatabase::new(Arc::new(repository));

        database.add_default_user().unwrap();
        assert_eq!(database.get_user("admin").unwrap().username, "admin");
        assert!(database.add_default_user().is_ok());

        let success = database
            .auth_user(&UserLogin {
                username: "admin".to_owned(),
                password: "adminadmin".to_owned(),
            })
            .unwrap();
        assert!(success.status);
        assert!(database
            .auth_user(&UserLogin {
                username: "admin".to_owned(),
                password: "wrongpass".to_owned(),
            })
            .is_err());
        assert!(database
            .auth_user(&UserLogin {
                username: "unknown".to_owned(),
                password: "adminadmin".to_owned(),
            })
            .is_err());
        assert!(database
            .auth_user(&UserLogin {
                username: "admin".to_owned(),
                password: String::new(),
            })
            .is_err());

        let updated = database
            .update_user(
                "admin",
                &UserUpdate {
                    username: Some("operator".to_owned()),
                    password: Some("newpassword".to_owned()),
                },
            )
            .unwrap();
        assert_eq!(updated.username, "operator");
        assert!(database.get_user("admin").is_err());
        assert!(database
            .auth_user(&UserLogin {
                username: "operator".to_owned(),
                password: "newpassword".to_owned(),
            })
            .is_ok());
        assert!(database
            .update_user("missing", &UserUpdate::default())
            .is_err());
    }

    #[test]
    fn sqlite_repository_handles_missing_updates() {
        let repository = SqliteUserRepository::open_in_memory().unwrap();
        assert!(repository
            .update_by_username("missing", None, None)
            .unwrap()
            .is_none());
        let inserted = repository
            .insert_new_user("first".to_owned(), "hash".to_owned())
            .unwrap();
        assert_eq!(
            repository.find_by_username("first").unwrap(),
            Some(inserted)
        );
    }
}
