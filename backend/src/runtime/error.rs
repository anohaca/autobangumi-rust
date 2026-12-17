use std::fmt::Display;

use thiserror::Error;

pub type RuntimeResult<T> = Result<T, RuntimeError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeMessage {
    pub msg_en: String,
    pub msg_zh: String,
}

impl RuntimeMessage {
    pub fn new(msg_en: impl Into<String>, msg_zh: impl Into<String>) -> Self {
        Self {
            msg_en: msg_en.into(),
            msg_zh: msg_zh.into(),
        }
    }
}

pub(crate) trait RuntimeResultExt<T> {
    fn runtime_error(self) -> RuntimeResult<T>;
}

impl<T, E: Display> RuntimeResultExt<T> for Result<T, E> {
    fn runtime_error(self) -> RuntimeResult<T> {
        self.map_err(|error| RuntimeError::Message(error.to_string()))
    }
}

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("{msg_en}")]
    Business {
        status_code: u16,
        msg_en: String,
        msg_zh: String,
    },
    #[error("{0} lock poisoned")]
    Lock(&'static str),
    #[error("{0}")]
    Storage(String),
    #[error("{0}")]
    Network(String),
    #[error("{0}")]
    Downloader(String),
    #[error("{0}")]
    Config(String),
    #[error("{0}")]
    Message(String),
}

impl RuntimeError {
    pub(crate) fn business(
        status_code: u16,
        msg_en: impl Into<String>,
        msg_zh: impl Into<String>,
    ) -> Self {
        Self::Business {
            status_code,
            msg_en: msg_en.into(),
            msg_zh: msg_zh.into(),
        }
    }

    pub(crate) fn not_acceptable(msg_en: impl Into<String>, msg_zh: impl Into<String>) -> Self {
        Self::business(406, msg_en, msg_zh)
    }

    pub(crate) fn storage(error: impl Display) -> Self {
        Self::Storage(error.to_string())
    }

    pub(crate) fn network(error: impl Display) -> Self {
        Self::Network(error.to_string())
    }

    pub(crate) fn downloader(error: impl Display) -> Self {
        Self::Downloader(error.to_string())
    }

    pub(crate) fn config(error: impl Display) -> Self {
        Self::Config(error.to_string())
    }
}

impl From<String> for RuntimeError {
    fn from(error: String) -> Self {
        Self::Message(error)
    }
}

impl From<&str> for RuntimeError {
    fn from(error: &str) -> Self {
        Self::Message(error.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_error_categories_preserve_public_error_text() {
        assert_eq!(
            RuntimeError::Lock("settings").to_string(),
            "settings lock poisoned"
        );
        assert_eq!(RuntimeError::storage("db failed").to_string(), "db failed");
        assert_eq!(
            RuntimeError::network("network failed").to_string(),
            "network failed"
        );
        assert_eq!(
            RuntimeError::downloader("downloader failed").to_string(),
            "downloader failed"
        );
        assert_eq!(
            RuntimeError::config("config failed").to_string(),
            "config failed"
        );
        assert_eq!(
            RuntimeError::from("plain failure").to_string(),
            "plain failure"
        );
    }

    #[test]
    fn runtime_result_extension_keeps_legacy_message() {
        let result: Result<(), std::io::Error> = Err(std::io::Error::other("legacy failure"));
        let error = result.runtime_error().unwrap_err();
        assert!(matches!(error, RuntimeError::Message(_)));
        assert_eq!(error.to_string(), "legacy failure");
    }
}
