use std::error::Error;
use std::fmt;
use std::thread;
use std::time::Duration;

use log::{debug, error, info, warn};
use reqwest::blocking::multipart::{Form, Part};
use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::module::network::request_url::ProxyConfig;

pub const DEFAULT_AUTH_RETRY: usize = 3;

pub const QB_RETRY_ATTEMPTS: usize = 5;

pub const QB_RETRY_DELAY: Duration = Duration::from_secs(5);

pub const LOGIN_RETRY_DELAY: Duration = Duration::from_secs(5);

pub const CONNECTION_RETRY_DELAY: Duration = Duration::from_secs(10);

pub trait QbApi {
    fn app_version(&self) -> Result<String, QbClientError>;

    fn auth_log_in(&self) -> Result<(), QbClientError>;

    fn auth_log_out(&self) -> Result<(), QbClientError>;

    #[cfg(test)]
    fn app_set_preferences(&self, prefs: &Value) -> Result<Value, QbClientError>;

    #[cfg(test)]
    fn app_preferences(&self) -> Result<Value, QbClientError>;

    fn torrents_create_category(&self, category: &str) -> Result<Value, QbClientError>;

    fn torrents_info(
        &self,
        status_filter: Option<&str>,
        category: Option<&str>,
        tag: Option<&str>,
        hashes: Option<&str>,
    ) -> Result<Vec<Value>, QbClientError>;

    fn torrents_files(&self, torrent_hash: &str) -> Result<Vec<Value>, QbClientError>;

    fn torrents_add(
        &self,
        torrent_urls: Option<&[String]>,
        torrent_files: Option<&[Vec<u8>]>,
        save_path: &str,
        category: &str,
    ) -> Result<String, QbClientError>;

    fn torrents_delete(&self, hashes: &str) -> Result<Value, QbClientError>;

    fn torrents_rename_file(
        &self,
        torrent_hash: &str,
        old_path: &str,
        new_path: &str,
    ) -> Result<Value, QbClientError>;

    #[cfg(test)]
    fn rss_add_feed(&self, url: &str, item_path: &str) -> Result<Value, QbClientError>;

    #[cfg(test)]
    fn rss_remove_item(&self, item_path: &str) -> Result<Value, QbClientError>;

    #[cfg(test)]
    fn rss_items(&self) -> Result<Value, QbClientError>;

    #[cfg(test)]
    fn rss_set_rule(&self, rule_name: &str, rule_def: &Value) -> Result<Value, QbClientError>;

    fn torrents_set_location(
        &self,
        new_location: &str,
        hashes: &str,
    ) -> Result<Value, QbClientError>;

    #[cfg(test)]
    fn rss_rules(&self) -> Result<Value, QbClientError>;

    fn torrents_set_category(&self, category: &str, hashes: &str) -> Result<Value, QbClientError>;

    #[cfg(test)]
    fn rss_remove_rule(&self, rule_name: &str) -> Result<Value, QbClientError>;
}

#[derive(Clone)]
pub struct QbDownloader<C = ReqwestQbApi>
where
    C: QbApi,
{
    client: C,
    api_key_enabled: bool,

    pub host: String,
    pub username: String,
}

impl QbDownloader<ReqwestQbApi> {
    pub fn new_with_proxy(
        host: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
        ssl: bool,
        api_key: impl Into<String>,
        api_key_enable: Option<bool>,
        proxy: Option<ProxyConfig>,
    ) -> Result<Self, QbClientError> {
        let host = host.into();
        let username = username.into();
        let password = password.into();
        let api_key = api_key.into();

        let api_key_enabled = api_key_enable.unwrap_or(!api_key.is_empty());

        let client = ReqwestQbApi::new_with_proxy(
            &host,
            if api_key_enabled {
                None
            } else {
                Some(&username)
            },
            if api_key_enabled {
                None
            } else {
                Some(&password)
            },
            ssl,
            if api_key_enabled {
                Some(&api_key)
            } else {
                None
            },
            proxy,
        )?;

        Ok(Self {
            client,
            api_key_enabled,
            host,
            username,
        })
    }
}

impl<C> QbDownloader<C>
where
    C: QbApi,
{
    #[cfg(test)]
    pub fn with_client(
        client: C,
        host: impl Into<String>,
        username: impl Into<String>,
        api_key_enabled: bool,
    ) -> Self {
        Self {
            client,
            api_key_enabled,
            host: host.into(),
            username: username.into(),
        }
    }

    #[cfg(test)]
    pub fn api_key_enabled(&self) -> bool {
        self.api_key_enabled
    }

    pub fn auth(&self) -> bool {
        self.auth_with_sleep(DEFAULT_AUTH_RETRY, thread::sleep)
    }

    pub fn auth_with_sleep<S>(&self, retry: usize, mut sleep: S) -> bool
    where
        S: FnMut(Duration),
    {
        let mut times = 0;

        while times < retry {
            let result = if self.api_key_enabled {
                self.client.app_version().map(|_| ())
            } else {
                self.client.auth_log_in()
            };

            match result {
                Ok(()) => return true,

                Err(QbClientError::LoginFailed) => {
                    error!(
                        "Can't login qBittorrent Server {} by {}, retry in 5 seconds.",
                        self.host, self.username
                    );

                    sleep(LOGIN_RETRY_DELAY);
                    times += 1;
                }

                Err(QbClientError::Forbidden) => {
                    error!("Login refused by qBittorrent Server");

                    info!("Please release the IP in qBittorrent Server");

                    break;
                }

                Err(QbClientError::Connection(_)) => {
                    error!("Cannot connect to qBittorrent Server");

                    info!("Please check the IP and port in WebUI settings");

                    sleep(CONNECTION_RETRY_DELAY);
                    times += 1;
                }

                Err(other) => {
                    error!("Unknown error: {}", other);

                    break;
                }
            }
        }

        false
    }

    pub fn logout(&self) -> Result<(), QbClientError> {
        if self.api_key_enabled {
            return Ok(());
        }

        self.client.auth_log_out()
    }

    pub fn check_host(&self) -> Result<bool, QbClientError> {
        match self.client.app_version() {
            Ok(_) => Ok(true),

            Err(QbClientError::Connection(_)) => Ok(false),

            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    pub fn prefs_init(&self, prefs: &Value) -> Option<Value> {
        retry_qb_operation(|| self.client.app_set_preferences(prefs), thread::sleep)
    }

    #[cfg(test)]
    pub fn get_app_prefs(&self) -> Option<Value> {
        retry_qb_operation(|| self.client.app_preferences(), thread::sleep)
    }

    pub fn add_category(&self, category: &str) -> Result<Value, QbClientError> {
        self.client.torrents_create_category(category)
    }

    pub fn torrents_info(
        &self,
        status_filter: &str,
        category: &str,
        tag: Option<&str>,
    ) -> Result<Vec<Value>, QbClientError> {
        // Worker scheduling owns retry cadence. Keeping a five-minute sleep
        // loop inside this request path makes program stop/restart effectively
        // uninterruptible while qBittorrent is offline.
        self.client.torrents_info(
            (!status_filter.is_empty()).then_some(status_filter),
            (!category.is_empty()).then_some(category),
            tag,
            None,
        )
    }

    pub fn torrents_files(&self, torrent_hash: &str) -> Result<Vec<Value>, QbClientError> {
        self.client.torrents_files(torrent_hash)
    }

    pub fn add_torrents(
        &self,
        torrent_urls: Option<&[String]>,
        torrent_files: Option<&[Vec<u8>]>,
        save_path: &str,
        category: &str,
    ) -> Result<bool, QbClientError> {
        match self
            .client
            .torrents_add(torrent_urls, torrent_files, save_path, category)
        {
            Ok(response) => Ok(torrent_add_response_success(&response)),

            Err(QbClientError::Conflict) => {
                debug!("[Downloader] Torrent already exists in qBittorrent");

                Ok(true)
            }

            Err(error) => Err(error),
        }
    }

    pub fn torrents_delete(&self, hashes: &str) -> Result<Value, QbClientError> {
        self.client.torrents_delete(hashes)
    }

    pub fn torrents_rename_file(
        &self,
        torrent_hash: &str,
        old_path: &str,
        new_path: &str,
    ) -> Result<bool, QbClientError> {
        match self
            .client
            .torrents_rename_file(torrent_hash, old_path, new_path)
        {
            Ok(_) => Ok(true),

            Err(QbClientError::Conflict) => {
                debug!("Conflict409Error: {} >> {}", old_path, new_path);

                Ok(false)
            }

            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    pub fn rss_add_feed(&self, url: &str, item_path: &str) -> Result<(), QbClientError> {
        match self.client.rss_add_feed(url, item_path) {
            Ok(_) => Ok(()),

            Err(QbClientError::Conflict) => {
                warn!("[Downloader] RSS feed {} already exists", url);

                Ok(())
            }

            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    pub fn rss_remove_item(&self, item_path: &str) -> Result<(), QbClientError> {
        match self.client.rss_remove_item(item_path) {
            Ok(_) => Ok(()),

            Err(QbClientError::Conflict) => {
                warn!("[Downloader] RSS item {} does not exist", item_path);

                Ok(())
            }

            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    pub fn rss_get_feeds(&self) -> Result<Value, QbClientError> {
        self.client.rss_items()
    }

    #[cfg(test)]
    pub fn rss_set_rule(&self, rule_name: &str, rule_def: &Value) -> Result<Value, QbClientError> {
        self.client.rss_set_rule(rule_name, rule_def)
    }

    pub fn move_torrent(&self, hashes: &str, new_location: &str) -> Result<Value, QbClientError> {
        self.client.torrents_set_location(new_location, hashes)
    }

    #[cfg(test)]
    pub fn get_download_rule(&self) -> Result<Value, QbClientError> {
        self.client.rss_rules()
    }

    #[cfg(test)]
    pub fn get_torrent_path(&self, hash: &str) -> Result<String, QbClientError> {
        let torrents = self.client.torrents_info(None, None, None, Some(hash))?;

        let first = torrents.first().ok_or(QbClientError::MissingTorrent)?;

        first
            .get("save_path")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or(QbClientError::MissingSavePath)
    }

    pub fn set_category(&self, hash: &str, category: &str) -> Result<(), QbClientError> {
        match self.client.torrents_set_category(category, hash) {
            Ok(_) => Ok(()),

            Err(QbClientError::Conflict) => {
                warn!("[Downloader] Category {} does not exist", category);

                let _ = self.add_category(category)?;

                let _ = self.client.torrents_set_category(category, hash)?;

                Ok(())
            }

            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    pub fn remove_rule(&self, rule_name: &str) -> Result<Value, QbClientError> {
        self.client.rss_remove_rule(rule_name)
    }
}

/// qBittorrent 5.2+ returns a JSON summary from `torrents/add`, while older
/// versions return the literal `Ok.`. A pending item is already accepted by
/// qBittorrent and must be treated as a successful add; otherwise the RSS
/// engine records a retry even though the torrent is downloading.
fn torrent_add_response_success(response: &str) -> bool {
    let response = response.trim();
    if response == "Ok." {
        return true;
    }

    let Ok(summary) = serde_json::from_str::<Value>(response) else {
        return false;
    };

    let count = |name: &str| summary.get(name).and_then(Value::as_u64).unwrap_or(0);
    count("failure_count") == 0 && count("success_count") + count("pending_count") > 0
}

/// Static counterpart to Python's `@qb_connect_failed_wait`.
///
/// It retries at most five times with a short bounded delay. The final
/// failure returns immediately instead of sleeping once more after exhaustion.
pub fn retry_qb_operation<T, E, F, S>(mut operation: F, mut sleep: S) -> Option<T>
where
    E: fmt::Display,
    F: FnMut() -> Result<T, E>,
    S: FnMut(Duration),
{
    for attempt in 0..QB_RETRY_ATTEMPTS {
        match operation() {
            Ok(value) => return Some(value),
            Err(error) => {
                warn!("{}", error);
                if attempt + 1 < QB_RETRY_ATTEMPTS {
                    warn!("Cannot connect to qBittorrent. Retry shortly...");
                    sleep(QB_RETRY_DELAY);
                }
            }
        }
    }

    None
}

#[derive(Clone)]
pub struct ReqwestQbApi {
    client: Client,
    base_url: String,
    username: Option<String>,
    password: Option<String>,
}

impl ReqwestQbApi {
    #[cfg(test)]
    pub fn new(
        host: &str,
        username: Option<&str>,
        password: Option<&str>,
        verify_webui_certificate: bool,
        api_key: Option<&str>,
    ) -> Result<Self, QbClientError> {
        Self::new_with_proxy(
            host,
            username,
            password,
            verify_webui_certificate,
            api_key,
            None,
        )
    }

    pub fn new_with_proxy(
        host: &str,
        username: Option<&str>,
        password: Option<&str>,
        verify_webui_certificate: bool,
        api_key: Option<&str>,
        proxy: Option<ProxyConfig>,
    ) -> Result<Self, QbClientError> {
        let mut headers = HeaderMap::new();

        if let Some(api_key) = api_key.filter(|key| !key.is_empty()) {
            let value = HeaderValue::from_str(&format!("Bearer {api_key}"))
                .map_err(|error| QbClientError::Other(error.to_string()))?;

            headers.insert(AUTHORIZATION, value);
        }

        let mut builder = Client::builder()
            .default_headers(headers)
            .cookie_store(true)
            .connect_timeout(Duration::from_millis(3_100))
            .timeout(Duration::from_secs(10))
            .danger_accept_invalid_certs(!verify_webui_certificate)
            .no_proxy();

        if let Some(proxy) = proxy {
            let proxy_url = proxy
                .to_proxy_url()
                .map_err(|error| QbClientError::Other(error.to_string()))?;
            let proxy = reqwest::Proxy::all(proxy_url.as_str())
                .map_err(|error| QbClientError::Other(error.to_string()))?;
            builder = builder.proxy(proxy);
        }

        let client = builder.build().map_err(map_reqwest_error)?;

        let base_url = normalize_host(host);

        Ok(Self {
            client,
            base_url,
            username: username.map(str::to_owned),
            password: password.map(str::to_owned),
        })
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}/api/v2/{}", self.base_url, path.trim_start_matches('/'))
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Response, QbClientError> {
        let response = self
            .client
            .get(self.endpoint(path))
            .query(query)
            .send()
            .map_err(map_reqwest_error)?;

        check_response(response)
    }

    fn post_form(&self, path: &str, form: &[(String, String)]) -> Result<Response, QbClientError> {
        let response = self
            .client
            .post(self.endpoint(path))
            .form(form)
            .send()
            .map_err(map_reqwest_error)?;

        check_response(response)
    }

    fn post_empty(&self, path: &str) -> Result<Response, QbClientError> {
        let response = self
            .client
            .post(self.endpoint(path))
            .send()
            .map_err(map_reqwest_error)?;

        check_response(response)
    }

    fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, QbClientError> {
        self.get(path, query)?.json().map_err(map_reqwest_error)
    }

    fn post_form_value(
        &self,
        path: &str,
        form: &[(String, String)],
    ) -> Result<Value, QbClientError> {
        self.post_form(path, form)?;
        Ok(Value::Null)
    }
}

impl QbApi for ReqwestQbApi {
    fn app_version(&self) -> Result<String, QbClientError> {
        self.get("app/version", &[])?
            .text()
            .map_err(map_reqwest_error)
    }

    fn auth_log_in(&self) -> Result<(), QbClientError> {
        let username = self.username.as_deref().unwrap_or_default();

        let password = self.password.as_deref().unwrap_or_default();

        let response = self.post_form(
            "auth/login",
            &[
                ("username".to_owned(), username.to_owned()),
                ("password".to_owned(), password.to_owned()),
            ],
        )?;

        let text = response.text().map_err(map_reqwest_error)?;

        if text.trim() == "Ok." {
            Ok(())
        } else {
            Err(QbClientError::LoginFailed)
        }
    }

    fn auth_log_out(&self) -> Result<(), QbClientError> {
        let _ = self.post_empty("auth/logout")?;

        Ok(())
    }

    #[cfg(test)]
    fn app_set_preferences(&self, prefs: &Value) -> Result<Value, QbClientError> {
        let _ = self.post_form(
            "app/setPreferences",
            &[("json".to_owned(), prefs.to_string())],
        )?;

        Ok(Value::Null)
    }

    #[cfg(test)]
    fn app_preferences(&self) -> Result<Value, QbClientError> {
        self.get_json("app/preferences", &[])
    }

    fn torrents_create_category(&self, category: &str) -> Result<Value, QbClientError> {
        self.post_form_value(
            "torrents/createCategory",
            &[("category".to_owned(), category.to_owned())],
        )
    }

    fn torrents_info(
        &self,
        status_filter: Option<&str>,
        category: Option<&str>,
        tag: Option<&str>,
        hashes: Option<&str>,
    ) -> Result<Vec<Value>, QbClientError> {
        let mut query: Vec<(&str, String)> = Vec::new();

        if let Some(value) = status_filter {
            query.push(("filter", value.to_owned()));
        }

        if let Some(value) = category {
            query.push(("category", value.to_owned()));
        }

        if let Some(value) = tag {
            query.push(("tag", value.to_owned()));
        }

        if let Some(value) = hashes {
            query.push(("hashes", value.to_owned()));
        }

        self.get_json("torrents/info", &query)
    }

    fn torrents_files(&self, torrent_hash: &str) -> Result<Vec<Value>, QbClientError> {
        self.get_json("torrents/files", &[("hash", torrent_hash.to_owned())])
    }

    fn torrents_add(
        &self,
        torrent_urls: Option<&[String]>,
        torrent_files: Option<&[Vec<u8>]>,
        save_path: &str,
        category: &str,
    ) -> Result<String, QbClientError> {
        let mut form = Form::new()
            .text("savepath", save_path.to_owned())
            .text("category", category.to_owned())
            .text("paused", "false")
            .text("autoTMM", "false")
            .text("contentLayout", "NoSubFolder");

        if let Some(urls) = torrent_urls {
            if !urls.is_empty() {
                form = form.text("urls", urls.join("\n"));
            }
        }

        if let Some(files) = torrent_files {
            for (index, bytes) in files.iter().enumerate() {
                let part =
                    Part::bytes(bytes.clone()).file_name(format!("autobangumi-{index}.torrent"));

                form = form.part("torrents", part);
            }
        }

        let response = self
            .client
            .post(self.endpoint("torrents/add"))
            .multipart(form)
            .send()
            .map_err(map_reqwest_error)?;

        check_response(response)?.text().map_err(map_reqwest_error)
    }

    fn torrents_delete(&self, hashes: &str) -> Result<Value, QbClientError> {
        self.post_form_value(
            "torrents/delete",
            &[
                ("hashes".to_owned(), hashes.to_owned()),
                ("deleteFiles".to_owned(), "true".to_owned()),
            ],
        )
    }

    fn torrents_rename_file(
        &self,
        torrent_hash: &str,
        old_path: &str,
        new_path: &str,
    ) -> Result<Value, QbClientError> {
        self.post_form_value(
            "torrents/renameFile",
            &[
                ("hash".to_owned(), torrent_hash.to_owned()),
                ("oldPath".to_owned(), old_path.to_owned()),
                ("newPath".to_owned(), new_path.to_owned()),
            ],
        )
    }

    #[cfg(test)]
    fn rss_add_feed(&self, url: &str, item_path: &str) -> Result<Value, QbClientError> {
        self.post_form_value(
            "rss/addFeed",
            &[
                ("url".to_owned(), url.to_owned()),
                ("path".to_owned(), item_path.to_owned()),
            ],
        )
    }

    #[cfg(test)]
    fn rss_remove_item(&self, item_path: &str) -> Result<Value, QbClientError> {
        self.post_form_value(
            "rss/removeItem",
            &[("path".to_owned(), item_path.to_owned())],
        )
    }

    #[cfg(test)]
    fn rss_items(&self) -> Result<Value, QbClientError> {
        self.get_json("rss/items", &[])
    }

    #[cfg(test)]
    fn rss_set_rule(&self, rule_name: &str, rule_def: &Value) -> Result<Value, QbClientError> {
        self.post_form_value(
            "rss/setRule",
            &[
                ("ruleName".to_owned(), rule_name.to_owned()),
                ("ruleDef".to_owned(), rule_def.to_string()),
            ],
        )
    }

    fn torrents_set_location(
        &self,
        new_location: &str,
        hashes: &str,
    ) -> Result<Value, QbClientError> {
        self.post_form_value(
            "torrents/setLocation",
            &[
                ("location".to_owned(), new_location.to_owned()),
                ("hashes".to_owned(), hashes.to_owned()),
            ],
        )
    }

    #[cfg(test)]
    fn rss_rules(&self) -> Result<Value, QbClientError> {
        self.get_json("rss/rules", &[])
    }

    fn torrents_set_category(&self, category: &str, hashes: &str) -> Result<Value, QbClientError> {
        self.post_form_value(
            "torrents/setCategory",
            &[
                ("category".to_owned(), category.to_owned()),
                ("hashes".to_owned(), hashes.to_owned()),
            ],
        )
    }

    #[cfg(test)]
    fn rss_remove_rule(&self, rule_name: &str) -> Result<Value, QbClientError> {
        self.post_form_value(
            "rss/removeRule",
            &[("ruleName".to_owned(), rule_name.to_owned())],
        )
    }
}

fn normalize_host(host: &str) -> String {
    let host = host.trim_end_matches('/');

    if host.starts_with("http://") || host.starts_with("https://") {
        host.to_owned()
    } else {
        format!("http://{host}")
    }
}

fn map_reqwest_error(error: reqwest::Error) -> QbClientError {
    if error.is_connect() || error.is_timeout() {
        QbClientError::Connection(error.to_string())
    } else {
        QbClientError::Request(error)
    }
}

fn check_response(response: Response) -> Result<Response, QbClientError> {
    match response.status().as_u16() {
        403 => Err(QbClientError::Forbidden),

        409 => Err(QbClientError::Conflict),

        _ if !response.status().is_success() => {
            Err(QbClientError::HttpStatus(response.status().as_u16()))
        }

        _ => Ok(response),
    }
}

#[derive(Debug)]
pub enum QbClientError {
    LoginFailed,
    Forbidden,
    Conflict,
    Connection(String),
    HttpStatus(u16),
    Request(reqwest::Error),
    #[cfg(test)]
    MissingTorrent,
    #[cfg(test)]
    MissingSavePath,
    RetryExhausted,
    Other(String),
}

impl fmt::Display for QbClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LoginFailed => f.write_str("qBittorrent login failed"),

            Self::Forbidden => f.write_str("qBittorrent returned HTTP 403"),

            Self::Conflict => f.write_str("qBittorrent returned HTTP 409"),

            Self::Connection(error) => {
                write!(f, "qBittorrent connection error: {error}")
            }

            Self::HttpStatus(status) => {
                write!(f, "qBittorrent returned HTTP {status}")
            }

            Self::Request(error) => {
                write!(f, "qBittorrent request error: {error}")
            }

            #[cfg(test)]
            Self::MissingTorrent => f.write_str("qBittorrent returned no torrent"),

            #[cfg(test)]
            Self::MissingSavePath => f.write_str("qBittorrent torrent has no save_path"),

            Self::RetryExhausted => f.write_str("qBittorrent retry attempts exhausted"),

            Self::Other(error) => {
                write!(f, "qBittorrent error: {error}")
            }
        }
    }
}

impl Error for QbClientError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Request(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mockito::{Matcher, Server};
    use serde_json::json;
    use std::cell::{Cell, RefCell};

    struct MockApi {
        login_results: RefCell<Vec<Result<(), QbClientError>>>,

        version_result: RefCell<Result<String, QbClientError>>,

        add_result: RefCell<Result<String, QbClientError>>,

        category_results: RefCell<Vec<Result<Value, QbClientError>>>,

        info: RefCell<Vec<Value>>,

        info_calls: Cell<usize>,

        info_error: Cell<bool>,
    }

    impl MockApi {
        fn ok() -> Self {
            Self {
                login_results: RefCell::new(vec![Ok(())]),

                version_result: RefCell::new(Ok("4.6.0".to_owned())),

                add_result: RefCell::new(Ok("Ok.".to_owned())),

                category_results: RefCell::new(vec![Ok(Value::Null)]),

                info: RefCell::new(vec![json!({
                    "save_path":
                        "/downloads/Bangumi"
                })]),

                info_calls: Cell::new(0),

                info_error: Cell::new(false),
            }
        }
    }

    impl QbApi for MockApi {
        fn app_version(&self) -> Result<String, QbClientError> {
            match &*self.version_result.borrow() {
                Ok(value) => Ok(value.clone()),

                Err(error) => Err(QbClientError::Other(error.to_string())),
            }
        }

        fn auth_log_in(&self) -> Result<(), QbClientError> {
            let mut values = self.login_results.borrow_mut();

            if values.is_empty() {
                return Ok(());
            }

            values.remove(0)
        }

        fn auth_log_out(&self) -> Result<(), QbClientError> {
            Ok(())
        }

        fn app_set_preferences(&self, _prefs: &Value) -> Result<Value, QbClientError> {
            Ok(Value::Null)
        }

        fn app_preferences(&self) -> Result<Value, QbClientError> {
            Ok(json!({
                "save_path":
                    "/downloads"
            }))
        }

        fn torrents_create_category(&self, _category: &str) -> Result<Value, QbClientError> {
            Ok(Value::Null)
        }

        fn torrents_info(
            &self,
            _status_filter: Option<&str>,
            _category: Option<&str>,
            _tag: Option<&str>,
            _hashes: Option<&str>,
        ) -> Result<Vec<Value>, QbClientError> {
            self.info_calls.set(self.info_calls.get() + 1);
            if self.info_error.get() {
                return Err(QbClientError::Connection("offline".to_owned()));
            }
            Ok(self.info.borrow().clone())
        }

        fn torrents_files(&self, _torrent_hash: &str) -> Result<Vec<Value>, QbClientError> {
            Ok(Vec::new())
        }

        fn torrents_add(
            &self,
            _torrent_urls: Option<&[String]>,
            _torrent_files: Option<&[Vec<u8>]>,
            _save_path: &str,
            _category: &str,
        ) -> Result<String, QbClientError> {
            match &*self.add_result.borrow() {
                Ok(value) => Ok(value.clone()),

                Err(QbClientError::Conflict) => Err(QbClientError::Conflict),

                Err(error) => Err(QbClientError::Other(error.to_string())),
            }
        }

        fn torrents_delete(&self, _hashes: &str) -> Result<Value, QbClientError> {
            Ok(Value::Null)
        }

        fn torrents_rename_file(
            &self,
            _torrent_hash: &str,
            _old_path: &str,
            _new_path: &str,
        ) -> Result<Value, QbClientError> {
            Ok(Value::Null)
        }

        fn rss_add_feed(&self, _url: &str, _item_path: &str) -> Result<Value, QbClientError> {
            Ok(Value::Null)
        }

        fn rss_remove_item(&self, _item_path: &str) -> Result<Value, QbClientError> {
            Ok(Value::Null)
        }

        fn rss_items(&self) -> Result<Value, QbClientError> {
            Ok(json!({}))
        }

        fn rss_set_rule(
            &self,
            _rule_name: &str,
            _rule_def: &Value,
        ) -> Result<Value, QbClientError> {
            Ok(Value::Null)
        }

        fn torrents_set_location(
            &self,
            _new_location: &str,
            _hashes: &str,
        ) -> Result<Value, QbClientError> {
            Ok(Value::Null)
        }

        fn rss_rules(&self) -> Result<Value, QbClientError> {
            Ok(json!({}))
        }

        fn torrents_set_category(
            &self,
            _category: &str,
            _hashes: &str,
        ) -> Result<Value, QbClientError> {
            let mut values = self.category_results.borrow_mut();

            if values.is_empty() {
                return Ok(Value::Null);
            }

            values.remove(0)
        }

        fn rss_remove_rule(&self, _rule_name: &str) -> Result<Value, QbClientError> {
            Ok(Value::Null)
        }
    }

    #[test]
    fn auth_retries_login_failure_without_real_sleep() {
        let mut api = MockApi::ok();

        api.login_results = RefCell::new(vec![Err(QbClientError::LoginFailed), Ok(())]);

        let downloader = QbDownloader::with_client(api, "localhost", "admin", false);

        let sleeps = Cell::new(0);

        let authenticated = downloader.auth_with_sleep(3, |duration| {
            assert_eq!(duration, LOGIN_RETRY_DELAY);

            sleeps.set(sleeps.get() + 1);
        });

        assert!(authenticated);
        assert_eq!(sleeps.get(), 1);
    }

    #[test]
    fn conflict_when_adding_torrent_is_success() {
        let mut api = MockApi::ok();

        api.add_result = RefCell::new(Err(QbClientError::Conflict));

        let downloader = QbDownloader::with_client(api, "localhost", "admin", false);

        assert!(downloader
            .add_torrents(
                Some(&["magnet:?xt=test".to_owned(),]),
                None,
                "/downloads",
                "Bangumi",
            )
            .unwrap());
    }

    #[test]
    fn json_pending_torrent_add_is_success() {
        let mut api = MockApi::ok();

        api.add_result = RefCell::new(Ok(
            r#"{"added_torrent_ids":[],"failure_count":0,"pending_count":1,"success_count":0}"#
                .to_owned(),
        ));

        let downloader = QbDownloader::with_client(api, "localhost", "admin", false);

        assert!(downloader
            .add_torrents(
                Some(&["https://example.com/test.torrent".to_owned(),]),
                None,
                "/downloads",
                "Bangumi",
            )
            .unwrap());
    }

    #[test]
    fn json_torrent_add_with_failures_is_not_success() {
        let mut api = MockApi::ok();

        api.add_result = RefCell::new(Ok(
            r#"{"added_torrent_ids":[],"failure_count":1,"pending_count":0,"success_count":0}"#
                .to_owned(),
        ));

        let downloader = QbDownloader::with_client(api, "localhost", "admin", false);

        assert!(!downloader
            .add_torrents(
                Some(&["https://example.com/test.torrent".to_owned(),]),
                None,
                "/downloads",
                "Bangumi",
            )
            .unwrap());
    }

    #[test]
    fn torrent_info_failure_returns_without_internal_long_retry() {
        let api = MockApi::ok();
        api.info_error.set(true);
        let downloader = QbDownloader::with_client(api, "localhost", "admin", false);

        assert!(downloader
            .torrents_info("completed", "Bangumi", None)
            .is_err());
        assert_eq!(downloader.client.info_calls.get(), 1);
    }

    #[test]
    fn decorated_retry_stops_after_five_attempts() {
        let attempts = Cell::new(0);

        let sleeps = Cell::new(0);

        let result: Option<()> = retry_qb_operation(
            || {
                attempts.set(attempts.get() + 1);

                Err::<(), &'static str>("offline")
            },
            |duration| {
                assert_eq!(duration, QB_RETRY_DELAY);

                sleeps.set(sleeps.get() + 1);
            },
        );

        assert!(result.is_none());

        assert_eq!(attempts.get(), QB_RETRY_ATTEMPTS);

        assert_eq!(sleeps.get(), QB_RETRY_ATTEMPTS - 1);
    }

    #[test]
    fn get_torrent_path_reads_first_save_path() {
        let downloader = QbDownloader::with_client(MockApi::ok(), "localhost", "admin", false);

        assert_eq!(
            downloader.get_torrent_path("hash").unwrap(),
            "/downloads/Bangumi"
        );
    }

    #[test]
    fn api_key_flag_defaults_are_expressible() {
        let downloader = QbDownloader::with_client(MockApi::ok(), "localhost", "admin", true);

        assert!(downloader.api_key_enabled());
    }

    #[test]
    fn reqwest_api_covers_qbittorrent_endpoints() {
        let mut server = Server::new();
        let responses = [
            ("GET", "/api/v2/app/version", "4.6.0"),
            ("POST", "/api/v2/auth/login", "Ok."),
            ("POST", "/api/v2/auth/logout", ""),
            ("POST", "/api/v2/app/setPreferences", ""),
            ("GET", "/api/v2/app/preferences", "{}"),
            ("POST", "/api/v2/torrents/createCategory", ""),
            ("GET", "/api/v2/torrents/info", "[]"),
            ("GET", "/api/v2/torrents/files", "[]"),
            ("POST", "/api/v2/torrents/add", "Ok."),
            ("POST", "/api/v2/torrents/delete", ""),
            ("POST", "/api/v2/torrents/renameFile", ""),
            ("POST", "/api/v2/rss/addFeed", ""),
            ("POST", "/api/v2/rss/removeItem", ""),
            ("GET", "/api/v2/rss/items", "{}"),
            ("POST", "/api/v2/rss/setRule", ""),
            ("POST", "/api/v2/torrents/setLocation", ""),
            ("GET", "/api/v2/rss/rules", "{}"),
            ("POST", "/api/v2/torrents/setCategory", ""),
            ("POST", "/api/v2/rss/removeRule", ""),
            ("POST", "/api/v2/torrents/addTags", ""),
        ];
        let _mocks = responses
            .into_iter()
            .map(|(method, path, body)| {
                let mock = server.mock(method, path).with_status(200).with_body(body);
                if path.ends_with("/torrents/info") {
                    mock.match_query(Matcher::AllOf(vec![
                        Matcher::UrlEncoded("filter".to_owned(), "all".to_owned()),
                        Matcher::UrlEncoded("category".to_owned(), "Bangumi".to_owned()),
                        Matcher::UrlEncoded("tag".to_owned(), "tag".to_owned()),
                        Matcher::UrlEncoded("hashes".to_owned(), "hash".to_owned()),
                    ]))
                    .create()
                } else if path.ends_with("/torrents/files") {
                    mock.match_query(Matcher::UrlEncoded("hash".to_owned(), "hash".to_owned()))
                        .create()
                } else if path.ends_with("/auth/login") {
                    mock.match_body(Matcher::AllOf(vec![
                        Matcher::UrlEncoded("username".to_owned(), "user".to_owned()),
                        Matcher::UrlEncoded("password".to_owned(), "pass".to_owned()),
                    ]))
                    .create()
                } else {
                    mock.create()
                }
            })
            .collect::<Vec<_>>();
        let api = ReqwestQbApi::new(&server.url(), Some("user"), Some("pass"), true, None).unwrap();

        assert_eq!(api.app_version().unwrap(), "4.6.0");
        api.auth_log_in().unwrap();
        api.auth_log_out().unwrap();
        api.app_set_preferences(&json!({"save_path": "/downloads"}))
            .unwrap();
        assert_eq!(api.app_preferences().unwrap(), json!({}));
        api.torrents_create_category("Bangumi").unwrap();
        assert!(api
            .torrents_info(Some("all"), Some("Bangumi"), Some("tag"), Some("hash"))
            .unwrap()
            .is_empty());
        assert!(api.torrents_files("hash").unwrap().is_empty());
        assert_eq!(
            api.torrents_add(
                Some(&["magnet:?xt=test".to_owned()]),
                Some(&[b"torrent".to_vec()]),
                "/downloads",
                "Bangumi",
            )
            .unwrap(),
            "Ok."
        );
        api.torrents_delete("hash").unwrap();
        api.torrents_rename_file("hash", "old", "new").unwrap();
        api.rss_add_feed("https://example.com/rss", "Feed").unwrap();
        api.rss_remove_item("Feed").unwrap();
        assert_eq!(api.rss_items().unwrap(), json!({}));
        api.rss_set_rule("rule", &json!({"enabled": true})).unwrap();
        api.torrents_set_location("/new", "hash").unwrap();
        assert_eq!(api.rss_rules().unwrap(), json!({}));
        api.torrents_set_category("Bangumi", "hash").unwrap();
        api.rss_remove_rule("rule").unwrap();
    }

    #[test]
    fn reqwest_api_maps_http_statuses_and_login_text() {
        let mut forbidden_server = Server::new();
        let _forbidden = forbidden_server
            .mock("GET", "/api/v2/app/version")
            .with_status(403)
            .create();
        let forbidden = ReqwestQbApi::new(&forbidden_server.url(), None, None, true, None).unwrap();
        assert!(matches!(
            forbidden.app_version(),
            Err(QbClientError::Forbidden)
        ));

        let mut login_server = Server::new();
        let _login = login_server
            .mock("POST", "/api/v2/auth/login")
            .with_status(200)
            .with_body("fail")
            .create();
        let login =
            ReqwestQbApi::new(&login_server.url(), Some("user"), Some("pass"), true, None).unwrap();
        assert!(matches!(
            login.auth_log_in(),
            Err(QbClientError::LoginFailed)
        ));

        let mut conflict_server = Server::new();
        let _conflict = conflict_server
            .mock("POST", "/api/v2/auth/logout")
            .with_status(409)
            .create();
        let conflict = ReqwestQbApi::new(&conflict_server.url(), None, None, true, None).unwrap();
        assert!(matches!(
            conflict.auth_log_out(),
            Err(QbClientError::Conflict)
        ));
    }

    #[test]
    fn cloned_reqwest_api_reuses_authenticated_cookie_session() {
        let mut server = Server::new();
        let _login = server
            .mock("POST", "/api/v2/auth/login")
            .with_status(200)
            .with_header("set-cookie", "SID=shared-session; Path=/")
            .with_body("Ok.")
            .create();
        let _version = server
            .mock("GET", "/api/v2/app/version")
            .match_header("cookie", "SID=shared-session")
            .with_status(200)
            .with_body("4.6.0")
            .create();
        let api = ReqwestQbApi::new(&server.url(), Some("user"), Some("pass"), true, None).unwrap();

        api.auth_log_in().unwrap();
        let cloned = api.clone();

        assert_eq!(cloned.app_version().unwrap(), "4.6.0");
    }
}
