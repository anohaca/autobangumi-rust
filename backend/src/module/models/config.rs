use serde::{de, Deserialize, Deserializer, Serialize};
use std::env;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Program {
    #[serde(deserialize_with = "deserialize_i64")]
    pub rss_time: i64,
    #[serde(deserialize_with = "deserialize_i64")]
    pub rename_time: i64,
    #[serde(deserialize_with = "deserialize_i64")]
    pub webui_port: i64,
}

impl Default for Program {
    fn default() -> Self {
        Self {
            rss_time: 900,
            rename_time: 60,
            webui_port: 7892,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Downloader {
    #[serde(rename = "type")]
    pub r#type: String,
    #[serde(rename = "host", alias = "host_")]
    pub host_: String,
    #[serde(rename = "username", alias = "username_")]
    pub username_: String,
    #[serde(rename = "password", alias = "password_")]
    pub password_: String,
    pub api_key_enable: bool,
    #[serde(rename = "api_key", alias = "api_key_")]
    pub api_key_: String,
    pub path: String,
    pub ssl: bool,
}

impl Default for Downloader {
    fn default() -> Self {
        Self {
            r#type: "qbittorrent".to_owned(),
            host_: "172.17.0.1:8080".to_owned(),
            username_: "admin".to_owned(),
            password_: "adminadmin".to_owned(),
            api_key_enable: false,
            api_key_: String::new(),
            path: "/downloads/Bangumi".to_owned(),
            ssl: false,
        }
    }
}

impl Downloader {
    pub fn host(&self) -> String {
        expand_env_vars(&self.host_)
    }

    pub fn username(&self) -> String {
        expand_env_vars(&self.username_)
    }

    pub fn password(&self) -> String {
        expand_env_vars(&self.password_)
    }

    pub fn api_key(&self) -> String {
        expand_env_vars(&self.api_key_)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RSSParser {
    pub enable: bool,
    pub filter: Vec<String>,
    pub language: String,
}

impl Default for RSSParser {
    fn default() -> Self {
        Self {
            enable: true,
            filter: vec!["720".to_owned(), r"\d+-\d".to_owned()],
            language: "zh".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct BangumiManage {
    pub enable: bool,
    pub eps_complete: bool,
    pub rename_method: String,
    pub group_tag: bool,
    pub remove_bad_torrent: bool,
}

impl Default for BangumiManage {
    fn default() -> Self {
        Self {
            enable: true,
            eps_complete: false,
            rename_method: "pn".to_owned(),
            group_tag: false,
            remove_bad_torrent: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Log {
    pub debug_enable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Proxy {
    pub enable: bool,
    #[serde(rename = "type")]
    pub r#type: String,
    pub host: String,
    #[serde(deserialize_with = "deserialize_i64")]
    pub port: i64,
    #[serde(rename = "username", alias = "username_")]
    pub username_: String,
    #[serde(rename = "password", alias = "password_")]
    pub password_: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum IntegerOrString {
    Integer(i64),
    String(String),
}

fn deserialize_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    match IntegerOrString::deserialize(deserializer)? {
        IntegerOrString::Integer(value) => Ok(value),
        IntegerOrString::String(value) => value.parse::<i64>().map_err(de::Error::custom),
    }
}

impl Default for Proxy {
    fn default() -> Self {
        Self {
            enable: false,
            r#type: "http".to_owned(),
            host: String::new(),
            port: 0,
            username_: String::new(),
            password_: String::new(),
        }
    }
}

impl Proxy {
    pub fn username(&self) -> String {
        expand_env_vars(&self.username_)
    }

    pub fn password(&self) -> String {
        expand_env_vars(&self.password_)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Notification {
    pub enable: bool,
    #[serde(rename = "type")]
    pub r#type: String,
    #[serde(rename = "token", alias = "token_")]
    pub token_: String,
    #[serde(rename = "chat_id", alias = "chat_id_")]
    pub chat_id_: String,
}

impl Default for Notification {
    fn default() -> Self {
        Self {
            enable: false,
            r#type: "telegram".to_owned(),
            token_: String::new(),
            chat_id_: String::new(),
        }
    }
}

impl Notification {
    pub fn token(&self) -> String {
        expand_env_vars(&self.token_)
    }

    pub fn chat_id(&self) -> String {
        expand_env_vars(&self.chat_id_)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Config {
    pub program: Program,
    pub downloader: Downloader,
    pub rss_parser: RSSParser,
    pub bangumi_manage: BangumiManage,
    pub log: Log,
    pub proxy: Proxy,
    pub notification: Notification,
}

/// Supports shell-style variable forms and preserves missing variables.
pub fn expand_env_vars(input: &str) -> String {
    expand_env_vars_with(input, |name| env::var(name).ok())
}

fn expand_env_vars_with<F>(input: &str, mut lookup: F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    let bytes = input.as_bytes();
    let mut result = String::with_capacity(input.len());
    let mut literal_start = 0usize;
    let mut index = 0usize;

    while index < bytes.len() {
        if bytes[index] != b'$' {
            index += 1;
            continue;
        }

        result.push_str(&input[literal_start..index]);

        if index + 1 >= bytes.len() {
            result.push('$');
            index += 1;
            literal_start = index;
            continue;
        }

        if bytes[index + 1] == b'{' {
            let name_start = index + 2;
            let mut end = name_start;

            while end < bytes.len() && bytes[end] != b'}' {
                end += 1;
            }

            if end == bytes.len() {
                result.push('$');
                index += 1;
                literal_start = index;
                continue;
            }

            let name = &input[name_start..end];
            let expression_end = end + 1;

            if let Some(value) = lookup(name) {
                result.push_str(&value);
            } else {
                result.push_str(&input[index..expression_end]);
            }

            index = expression_end;
            literal_start = index;
            continue;
        }

        let name_start = index + 1;
        let mut end = name_start;

        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }

        if end == name_start {
            result.push('$');
            index += 1;
            literal_start = index;
            continue;
        }

        let name = &input[name_start..end];

        if let Some(value) = lookup(name) {
            result.push_str(&value);
        } else {
            result.push_str(&input[index..end]);
        }

        index = end;
        literal_start = index;
    }

    result.push_str(&input[literal_start..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_defaults_match_python() {
        let value = Program::default();
        assert_eq!(value.rss_time, 900);
        assert_eq!(value.rename_time, 60);
        assert_eq!(value.webui_port, 7892);
    }

    #[test]
    fn numeric_config_values_accept_strings_from_legacy_webui() {
        let program: Program =
            serde_json::from_str(r#"{"rss_time":"900","rename_time":"60","webui_port":"7892"}"#)
                .unwrap();
        let proxy: Proxy = serde_json::from_str(
            r#"{"enable":true,"type":"http","host":"127.0.0.1","port":"6152"}"#,
        )
        .unwrap();

        assert_eq!(program.webui_port, 7892);
        assert_eq!(proxy.port, 6152);
    }

    #[test]
    fn downloader_defaults_match_python() {
        let value = Downloader::default();
        assert_eq!(value.r#type, "qbittorrent");
        assert_eq!(value.host_, "172.17.0.1:8080");
        assert_eq!(value.username_, "admin");
        assert_eq!(value.password_, "adminadmin");
        assert!(!value.api_key_enable);
        assert_eq!(value.api_key_, "");
        assert_eq!(value.path, "/downloads/Bangumi");
        assert!(!value.ssl);
    }

    #[test]
    fn rss_parser_defaults_match_python() {
        let value = RSSParser::default();
        assert!(value.enable);
        assert_eq!(value.filter, vec!["720", r"\d+-\d"]);
        assert_eq!(value.language, "zh");
    }

    #[test]
    fn config_defaults_match_python() {
        let value = Config::default();
        assert!(value.rss_parser.enable);
        assert!(value.bangumi_manage.enable);
        assert!(!value.log.debug_enable);
        assert!(!value.proxy.enable);
        assert!(!value.notification.enable);
    }

    #[test]
    fn expands_braced_environment_variable() {
        let expanded =
            expand_env_vars_with(concat!("http://$", "{AB_HOST}:8080"), |name| match name {
                "AB_HOST" => Some("example.internal".to_owned()),
                _ => None,
            });
        assert_eq!(expanded, "http://example.internal:8080");
    }

    #[test]
    fn expands_unbraced_environment_variable() {
        let expanded = expand_env_vars_with("$AB_USER:$AB_PASSWORD", |name| match name {
            "AB_USER" => Some("alice".to_owned()),
            "AB_PASSWORD" => Some("secret".to_owned()),
            _ => None,
        });
        assert_eq!(expanded, "alice:secret");
    }

    #[test]
    fn missing_environment_variable_is_preserved() {
        let expanded = expand_env_vars_with(concat!("$", "{MISSING}/$ALSO_MISSING"), |_| None);
        assert_eq!(expanded, concat!("$", "{MISSING}/$ALSO_MISSING"));
    }
}
