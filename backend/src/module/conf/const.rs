use serde_json::Value;
use std::error::Error;
use std::fmt;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvTransform {
    String,
    Integer,
    Boolean,
    Lowercase,
    SplitPipe,
    UrlQueryToken,
    UrlNetloc,
    ConstantBoolean(bool),
    ConstantString(&'static str),
    SplitPart {
        delimiter: char,
        index: usize,
        value_type: SplitValueType,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitValueType {
    String,
    Integer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvBinding {
    pub section: &'static str,
    pub env: &'static str,
    pub attr: &'static str,
    pub transform: EnvTransform,
}

/// Flattened representation of the complete Python `ENV_TO_ATTR` mapping.
///
/// Repeated environment names preserve Python list-valued mappings such as
/// `AB_RSS`, `AB_HTTP_PROXY`, and `AB_SOCKS`.
pub const ENV_TO_ATTR: &[EnvBinding] = &[
    EnvBinding {
        section: "program",
        env: "AB_INTERVAL_TIME",
        attr: "rss_time",
        transform: EnvTransform::Integer,
    },
    EnvBinding {
        section: "program",
        env: "AB_RENAME_FREQ",
        attr: "rename_time",
        transform: EnvTransform::Integer,
    },
    EnvBinding {
        section: "program",
        env: "AB_WEBUI_PORT",
        attr: "webui_port",
        transform: EnvTransform::Integer,
    },
    EnvBinding {
        section: "downloader",
        env: "AB_DOWNLOADER_HOST",
        attr: "host",
        transform: EnvTransform::String,
    },
    EnvBinding {
        section: "downloader",
        env: "AB_DOWNLOADER_USERNAME",
        attr: "username",
        transform: EnvTransform::String,
    },
    EnvBinding {
        section: "downloader",
        env: "AB_DOWNLOADER_PASSWORD",
        attr: "password",
        transform: EnvTransform::String,
    },
    EnvBinding {
        section: "downloader",
        env: "AB_DOWNLOADER_API_KEY_ENABLE",
        attr: "api_key_enable",
        transform: EnvTransform::Boolean,
    },
    EnvBinding {
        section: "downloader",
        env: "AB_DOWNLOADER_API_KEY",
        attr: "api_key",
        transform: EnvTransform::String,
    },
    EnvBinding {
        section: "downloader",
        env: "AB_DOWNLOAD_PATH",
        attr: "path",
        transform: EnvTransform::String,
    },
    EnvBinding {
        section: "rss_parser",
        env: "AB_RSS_COLLECTOR",
        attr: "enable",
        transform: EnvTransform::Boolean,
    },
    EnvBinding {
        section: "rss_parser",
        env: "AB_RSS",
        attr: "token",
        transform: EnvTransform::UrlQueryToken,
    },
    EnvBinding {
        section: "rss_parser",
        env: "AB_RSS",
        attr: "custom_url",
        transform: EnvTransform::UrlNetloc,
    },
    EnvBinding {
        section: "rss_parser",
        env: "AB_NOT_CONTAIN",
        attr: "filter",
        transform: EnvTransform::SplitPipe,
    },
    EnvBinding {
        section: "rss_parser",
        env: "AB_LANGUAGE",
        attr: "language",
        transform: EnvTransform::String,
    },
    EnvBinding {
        section: "rss_parser",
        env: "AB_ENABLE_TMDB",
        attr: "enable_tmdb",
        transform: EnvTransform::Boolean,
    },
    EnvBinding {
        section: "bangumi_manage",
        env: "AB_RENAME",
        attr: "enable",
        transform: EnvTransform::Boolean,
    },
    EnvBinding {
        section: "bangumi_manage",
        env: "AB_METHOD",
        attr: "rename_method",
        transform: EnvTransform::Lowercase,
    },
    EnvBinding {
        section: "bangumi_manage",
        env: "AB_GROUP_TAG",
        attr: "group_tag",
        transform: EnvTransform::Boolean,
    },
    EnvBinding {
        section: "bangumi_manage",
        env: "AB_EP_COMPLETE",
        attr: "eps_complete",
        transform: EnvTransform::Boolean,
    },
    EnvBinding {
        section: "bangumi_manage",
        env: "AB_REMOVE_BAD_BT",
        attr: "remove_bad_torrent",
        transform: EnvTransform::Boolean,
    },
    EnvBinding {
        section: "log",
        env: "AB_DEBUG_MODE",
        attr: "debug_enable",
        transform: EnvTransform::Boolean,
    },
    EnvBinding {
        section: "proxy",
        env: "AB_HTTP_PROXY",
        attr: "enable",
        transform: EnvTransform::ConstantBoolean(true),
    },
    EnvBinding {
        section: "proxy",
        env: "AB_HTTP_PROXY",
        attr: "type",
        transform: EnvTransform::ConstantString("http"),
    },
    EnvBinding {
        section: "proxy",
        env: "AB_HTTP_PROXY",
        attr: "host",
        transform: EnvTransform::SplitPart {
            delimiter: ':',
            index: 0,
            value_type: SplitValueType::String,
        },
    },
    EnvBinding {
        section: "proxy",
        env: "AB_HTTP_PROXY",
        attr: "port",
        transform: EnvTransform::SplitPart {
            delimiter: ':',
            index: 1,
            value_type: SplitValueType::Integer,
        },
    },
    EnvBinding {
        section: "proxy",
        env: "AB_SOCKS",
        attr: "enable",
        transform: EnvTransform::ConstantBoolean(true),
    },
    EnvBinding {
        section: "proxy",
        env: "AB_SOCKS",
        attr: "type",
        transform: EnvTransform::ConstantString("socks"),
    },
    EnvBinding {
        section: "proxy",
        env: "AB_SOCKS",
        attr: "host",
        transform: EnvTransform::SplitPart {
            delimiter: ',',
            index: 0,
            value_type: SplitValueType::String,
        },
    },
    EnvBinding {
        section: "proxy",
        env: "AB_SOCKS",
        attr: "port",
        transform: EnvTransform::SplitPart {
            delimiter: ',',
            index: 1,
            value_type: SplitValueType::Integer,
        },
    },
    EnvBinding {
        section: "proxy",
        env: "AB_SOCKS",
        attr: "username",
        transform: EnvTransform::SplitPart {
            delimiter: ',',
            index: 2,
            value_type: SplitValueType::String,
        },
    },
    EnvBinding {
        section: "proxy",
        env: "AB_SOCKS",
        attr: "password",
        transform: EnvTransform::SplitPart {
            delimiter: ',',
            index: 3,
            value_type: SplitValueType::String,
        },
    },
];

pub fn env_bool(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "t")
}

pub fn convert_env_value(binding: &EnvBinding, raw: &str) -> Result<Value, EnvConvertError> {
    match binding.transform {
        EnvTransform::String => Ok(Value::String(raw.to_owned())),

        EnvTransform::Integer => parse_integer(binding.env, raw),

        EnvTransform::Boolean => Ok(Value::Bool(env_bool(raw))),

        EnvTransform::Lowercase => Ok(Value::String(raw.to_ascii_lowercase())),

        EnvTransform::SplitPipe => Ok(Value::Array(
            raw.split('|')
                .map(|item| Value::String(item.to_owned()))
                .collect(),
        )),

        EnvTransform::UrlQueryToken => {
            let parsed = Url::parse(raw).map_err(|source| EnvConvertError::InvalidUrl {
                env: binding.env,
                value: raw.to_owned(),
                message: source.to_string(),
            })?;

            let token = parsed
                .query_pairs()
                .find(|(key, _)| key == "token")
                .map(|(_, value)| Value::String(value.into_owned()))
                .unwrap_or(Value::Null);

            Ok(token)
        }

        EnvTransform::UrlNetloc => {
            let parsed = Url::parse(raw).map_err(|source| EnvConvertError::InvalidUrl {
                env: binding.env,
                value: raw.to_owned(),
                message: source.to_string(),
            })?;

            let host = parsed.host_str().unwrap_or_default();

            let netloc = match parsed.port() {
                Some(port) => {
                    format!("{host}:{port}")
                }
                None => host.to_owned(),
            };

            Ok(Value::String(netloc))
        }

        EnvTransform::ConstantBoolean(value) => Ok(Value::Bool(value)),

        EnvTransform::ConstantString(value) => Ok(Value::String(value.to_owned())),

        EnvTransform::SplitPart {
            delimiter,
            index,
            value_type,
        } => {
            let part =
                raw.split(delimiter)
                    .nth(index)
                    .ok_or_else(|| EnvConvertError::MissingPart {
                        env: binding.env,
                        value: raw.to_owned(),
                        delimiter,
                        index,
                    })?;

            match value_type {
                SplitValueType::String => Ok(Value::String(part.to_owned())),

                SplitValueType::Integer => parse_integer(binding.env, part),
            }
        }
    }
}

fn parse_integer(env: &'static str, value: &str) -> Result<Value, EnvConvertError> {
    let parsed = value
        .parse::<i64>()
        .map_err(|_| EnvConvertError::InvalidInteger {
            env,
            value: value.to_owned(),
        })?;

    Ok(Value::Number(parsed.into()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvConvertError {
    InvalidInteger {
        env: &'static str,
        value: String,
    },
    InvalidUrl {
        env: &'static str,
        value: String,
        message: String,
    },
    MissingPart {
        env: &'static str,
        value: String,
        delimiter: char,
        index: usize,
    },
}

impl fmt::Display for EnvConvertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInteger { env, value } => {
                write!(
                    f,
                    "{env} must contain an integer, \
                     got {value:?}"
                )
            }

            Self::InvalidUrl {
                env,
                value,
                message,
            } => {
                write!(
                    f,
                    "{env} contains invalid URL \
                     {value:?}: {message}"
                )
            }

            Self::MissingPart {
                env,
                value,
                delimiter,
                index,
            } => {
                write!(
                    f,
                    "{env} value {value:?} has no \
                     part {index} separated by \
                     {delimiter:?}"
                )
            }
        }
    }
}

impl Error for EnvConvertError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boolean_conversion_matches_python_lambda() {
        assert!(env_bool("true"));
        assert!(env_bool("TRUE"));
        assert!(env_bool("1"));
        assert!(env_bool("t"));

        assert!(!env_bool("yes"));
        assert!(!env_bool("false"));
    }

    #[test]
    fn integer_conversion_is_checked() {
        let binding = ENV_TO_ATTR
            .iter()
            .find(|binding| binding.env == "AB_WEBUI_PORT")
            .unwrap();

        assert_eq!(convert_env_value(binding, "7893",).unwrap(), 7893);

        assert!(convert_env_value(binding, "not-a-number",).is_err());
    }

    #[test]
    fn rss_url_conversion_extracts_token_and_host() {
        let bindings = ENV_TO_ATTR
            .iter()
            .filter(|binding| binding.env == "AB_RSS")
            .collect::<Vec<_>>();

        let token = convert_env_value(
            bindings[0],
            "https://mikanani.me/RSS/MyBangumi?token=abc123",
        )
        .unwrap();

        let host = convert_env_value(
            bindings[1],
            "https://mikanani.me/RSS/MyBangumi?token=abc123",
        )
        .unwrap();

        assert_eq!(token, "abc123");

        assert_eq!(host, "mikanani.me");
    }
}
