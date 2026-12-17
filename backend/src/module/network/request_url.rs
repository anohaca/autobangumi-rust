use std::error::Error as StdError;
use std::fmt;
use std::thread;
use std::time::Duration;

use log::{debug, error, warn};
use quick_xml::events::Event;
use quick_xml::Reader;
use regex::Regex;
#[cfg(test)]
use reqwest::blocking::multipart::{Form, Part};
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use serde_json::Value;
use thiserror::Error;
use url::Url;

use super::site::mikan::{rss_channel_title, MikanParseError};
use super::site::rss_parser;
use crate::module::models::torrent::Torrent;

/// 普通 application/x-www-form-urlencoded 表单。
///
/// 使用 Vec 而不是 HashMap，因此：
/// - 保留字段顺序；
/// - 允许重复字段名。
#[cfg(test)]
pub type FormFields = Vec<(String, String)>;

/// 支持的代理类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyKind {
    Http,
    Socks5,
}
/// 独立的代理配置，用来替代原项目中的 settings.proxy。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfig {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl ProxyConfig {
    pub fn http(host: impl Into<String>, port: u16) -> Self {
        Self {
            kind: ProxyKind::Http,
            host: host.into(),
            port,
            username: None,
            password: None,
        }
    }

    pub fn socks5(host: impl Into<String>, port: u16) -> Self {
        Self {
            kind: ProxyKind::Socks5,
            host: host.into(),
            port,
            username: None,
            password: None,
        }
    }

    pub fn with_auth(mut self, username: impl Into<String>, password: impl Into<String>) -> Self {
        self.username = Some(username.into());
        self.password = Some(password.into());
        self
    }

    /// 构造 reqwest 使用的代理 URL。
    ///
    /// 不直接使用：
    ///
    /// ```text
    /// scheme://username:password@host:port
    /// ```
    ///
    /// 这种字符串拼接，因为 username/password 中可能包含 `@`、`:`、
    /// `/`、空格等需要 URL 编码的字符。
    ///
    /// SOCKS5 特意使用 `socks5h://`，使目标域名通过 SOCKS 代理解析，
    /// 对应原 PySocks 配置中的 `rdns=True`。
    pub fn to_proxy_url(&self) -> Result<Url, RequestUrlError> {
        if self.host.trim().is_empty() {
            return Err(RequestUrlError::InvalidProxy(
                "proxy host must not be empty".to_string(),
            ));
        }

        let scheme = match self.kind {
            ProxyKind::Http => "http",
            ProxyKind::Socks5 => "socks5h",
        };

        // 先构造一个合法的绝对 URL，再分别设置 host / port / credentials，
        // 避免自己处理 IPv6、userinfo 百分号编码等细节。
        let mut url = Url::parse(&format!("{scheme}://localhost"))
            .map_err(|error| RequestUrlError::InvalidProxy(error.to_string()))?;

        url.set_host(Some(&self.host))
            .map_err(|error| RequestUrlError::InvalidProxy(error.to_string()))?;

        url.set_port(Some(self.port)).map_err(|_| {
            RequestUrlError::InvalidProxy(format!("cannot set proxy port {}", self.port))
        })?;

        if let Some(username) = self.username.as_deref() {
            url.set_username(username).map_err(|_| {
                RequestUrlError::InvalidProxy("proxy username cannot be encoded".to_string())
            })?;

            // 与“配置了用户名但密码为空”的代理兼容。
            let password = self.password.as_deref().unwrap_or("");

            url.set_password(Some(password)).map_err(|_| {
                RequestUrlError::InvalidProxy("proxy password cannot be encoded".to_string())
            })?;
        }

        Ok(url)
    }
}

/// Converts the persisted application proxy settings into the explicit
/// request-layer representation. Disabled proxies deliberately return
/// `None`, so the default path remains direct even when a machine has proxy
/// environment variables configured.
pub fn proxy_config_from_settings(
    proxy: &crate::module::models::config::Proxy,
) -> Result<Option<ProxyConfig>, RequestUrlError> {
    if !proxy.enable {
        return Ok(None);
    }

    let port = u16::try_from(proxy.port).map_err(|_| {
        RequestUrlError::InvalidProxy(format!(
            "proxy port must be between 1 and 65535, got {}",
            proxy.port
        ))
    })?;
    if port == 0 {
        return Err(RequestUrlError::InvalidProxy(
            "proxy port must be between 1 and 65535, got 0".to_owned(),
        ));
    }

    let proxy_config = match proxy.r#type.to_ascii_lowercase().as_str() {
        "http" | "https" => ProxyConfig::http(&proxy.host, port),
        "socks5" | "socks5h" => ProxyConfig::socks5(&proxy.host, port),
        kind => {
            return Err(RequestUrlError::InvalidProxy(format!(
                "unsupported proxy type {kind:?}"
            )))
        }
    };

    let username = proxy.username();
    let password = proxy.password();
    Ok(Some(if username.is_empty() {
        proxy_config
    } else {
        proxy_config.with_auth(username, password)
    }))
}

/// RequestUrl 的完整独立配置。
#[derive(Debug, Clone)]
pub struct RequestUrlConfig {
    /// 单次 HTTP 请求超时。
    pub timeout: Duration,

    /// 两次尝试之间的等待时间。
    pub retry_delay: Duration,

    /// None 表示明确不使用代理。
    pub proxy: Option<ProxyConfig>,

    /// 发送给所有请求的默认请求头。
    pub default_headers: HeaderMap,
}

impl Default for RequestUrlConfig {
    fn default() -> Self {
        let mut default_headers = HeaderMap::new();

        default_headers.insert(USER_AGENT, HeaderValue::from_static("Mozilla/5.0"));
        default_headers.insert(ACCEPT, HeaderValue::from_static("application/xml"));

        Self {
            // RSS 服务端可能已经返回响应头，但生成完整 feed 需要数秒。
            // 5 秒会把这种正常的慢响应误判为响应体解码失败。
            timeout: Duration::from_secs(15),
            retry_delay: Duration::from_secs(5),
            proxy: None,
            default_headers,
        }
    }
}

/// multipart/form-data 中的一个文件字段。
///
/// 原 requests 的 `files=` 支持很多动态输入格式；独立 Rust API
/// 使用明确结构表示最常见、也最容易测试的文件上传形式。
#[cfg(test)]
#[derive(Debug, Clone)]
pub struct MultipartFile {
    /// multipart 字段名，例如 "file"。
    pub field_name: String,

    /// 发送给服务器的文件名。
    pub file_name: String,

    /// 文件内容。
    pub bytes: Vec<u8>,

    /// 可选 Content-Type，例如 "image/png"。
    pub mime: Option<String>,
}

#[cfg(test)]
impl MultipartFile {
    pub fn new(
        field_name: impl Into<String>,
        file_name: impl Into<String>,
        bytes: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            field_name: field_name.into(),
            file_name: file_name.into(),
            bytes: bytes.into(),
            mime: None,
        }
    }

    pub fn with_mime(mut self, mime: impl Into<String>) -> Self {
        self.mime = Some(mime.into());
        self
    }
}

/// RequestUrl 的错误类型。
///
/// 原 Python 代码大量使用 `None` 隐藏具体错误；这里改成 Result，
/// 让调用者可以区分代理配置错误、client 构建错误、请求错误等。
#[derive(Debug, Error)]
pub enum RequestUrlError {
    #[error("failed to build HTTP client: {0}")]
    ClientBuild(#[source] reqwest::Error),

    #[error("invalid proxy configuration: {0}")]
    InvalidProxy(String),

    #[error("request to {url} failed after {attempts} attempt(s): {source}")]
    RequestFailed {
        url: String,
        attempts: usize,

        #[source]
        source: reqwest::Error,
    },

    #[error("failed to build multipart field `{field}`: {source}")]
    #[cfg(test)]
    Multipart {
        field: String,

        #[source]
        source: reqwest::Error,
    },
}

/// 原 Python RequestURL 的 Rust 对应实现。
///
/// `reqwest::blocking::Client` 内部维护连接池，因此应该复用一个
/// RequestUrl 实例，而不是为每次请求重新构造。
///
/// Rust 中不需要 `__enter__` / `__exit__`：Client、Response 等资源
/// 在离开作用域时由 Drop/RAII 自动释放。
#[derive(Debug, Clone)]
pub struct RequestUrl {
    client: Client,
    config: RequestUrlConfig,
}

impl RequestUrl {
    /// 根据配置创建 HTTP client。
    pub fn new(config: RequestUrlConfig) -> Result<Self, RequestUrlError> {
        let mut builder = Client::builder()
            .timeout(config.timeout)
            .default_headers(config.default_headers.clone())
            // 独立项目只接受 ProxyConfig 作为代理来源。
            // 这样测试和部署不会因为机器环境变量中的代理而产生
            // 隐式行为。
            .no_proxy();

        if let Some(proxy_config) = &config.proxy {
            let proxy_url = proxy_config.to_proxy_url()?;

            // Proxy::all 等价于原 requests Session 中同时配置
            // "http" 和 "https"。
            let proxy =
                reqwest::Proxy::all(proxy_url.as_str()).map_err(RequestUrlError::ClientBuild)?;

            builder = builder.proxy(proxy);
        }

        let client = builder.build().map_err(RequestUrlError::ClientBuild)?;

        Ok(Self { client, config })
    }

    /// GET 请求。
    ///
    /// `retry` 保留原 Python 参数的实际语义：
    ///
    /// - retry = 3 -> 最多请求 3 次；
    /// - retry = 1 -> 请求 1 次；
    /// - retry = 0 -> 仍然请求 1 次。
    ///
    /// 最后一条很重要，因为原 Python 的 `while True` 也会在 retry=0
    /// 时先执行一次请求。
    pub fn get_url(&self, url: &str, retry: usize) -> Result<Response, RequestUrlError> {
        self.send_with_retry(url, retry, || self.client.get(url))
    }

    /// POST application/x-www-form-urlencoded。
    #[cfg(test)]
    pub fn post_url(
        &self,
        url: &str,
        data: &[(String, String)],
        retry: usize,
    ) -> Result<Response, RequestUrlError> {
        self.send_with_retry(url, retry, || self.client.post(url).form(data))
    }

    /// HEAD 检查，与 Python 版本一样只返回 bool。
    ///
    /// 如果没有 scheme，会自动补 `http://`。
    #[cfg(test)]
    pub fn check_url(&self, url: &str) -> bool {
        self.check_url_result(url).is_ok()
    }

    /// check_url 的可诊断版本。
    ///
    /// 测试或业务代码需要知道具体失败原因时可以使用这个方法。
    #[cfg(test)]
    pub fn check_url_result(&self, url: &str) -> Result<(), RequestUrlError> {
        let normalized = if url.contains("://") {
            url.to_string()
        } else {
            format!("http://{url}")
        };

        match self
            .client
            .head(&normalized)
            .send()
            .and_then(Response::error_for_status)
        {
            Ok(_) => Ok(()),

            Err(source) => {
                debug!("[Network] Cannot connect to {normalized}: {source}");

                Err(RequestUrlError::RequestFailed {
                    url: normalized,
                    attempts: 1,
                    source,
                })
            }
        }
    }

    /// POST multipart/form-data。
    ///
    /// 与原 Python post_form 一样，该方法不自动重试。
    ///
    /// 对上传操作默认不重试也是更安全的行为，因为服务端可能已经
    /// 接收到一部分甚至完整请求，而客户端只是没有收到响应。
    #[cfg(test)]
    pub fn post_form(
        &self,
        url: &str,
        data: &[(String, String)],
        files: &[MultipartFile],
    ) -> Result<Response, RequestUrlError> {
        let mut form = Form::new();

        for (key, value) in data {
            form = form.text(key.clone(), value.clone());
        }

        for file in files {
            let mut part = Part::bytes(file.bytes.clone()).file_name(file.file_name.clone());

            if let Some(mime) = file.mime.as_deref() {
                part = part
                    .mime_str(mime)
                    .map_err(|source| RequestUrlError::Multipart {
                        field: file.field_name.clone(),
                        source,
                    })?;
            }

            form = form.part(file.field_name.clone(), part);
        }

        self.client
            .post(url)
            .multipart(form)
            .send()
            .and_then(Response::error_for_status)
            .map_err(|source| {
                warn!("[Network] Cannot connect to {url}: {source}");

                RequestUrlError::RequestFailed {
                    url: url.to_string(),
                    attempts: 1,
                    source,
                }
            })
    }

    fn send_with_retry<F>(
        &self,
        url: &str,
        retry: usize,
        mut build_request: F,
    ) -> Result<Response, RequestUrlError>
    where
        F: FnMut() -> RequestBuilder,
    {
        // 与 Python 实际行为一致：
        // retry 表示最多总尝试次数，但最少会尝试一次。
        let max_attempts = retry.max(1);

        let mut last_error = None;

        for attempt in 1..=max_attempts {
            let result = build_request()
                .send()
                // requests.raise_for_status() 的对应行为。
                .and_then(Response::error_for_status);

            match result {
                Ok(response) => {
                    debug!(
                        "[Network] Successfully connected to {url}. \
                         Status: {}",
                        response.status()
                    );

                    return Ok(response);
                }

                Err(source) => {
                    debug!(
                        "[Network] Cannot connect to {url} \
                         (attempt {attempt}/{max_attempts}): \
                         {source}"
                    );

                    last_error = Some(source);

                    if attempt < max_attempts {
                        warn!(
                            "[Network] Cannot connect to {url}. \
                             Retrying after {:?}.",
                            self.config.retry_delay
                        );

                        if !self.config.retry_delay.is_zero() {
                            thread::sleep(self.config.retry_delay);
                        }
                    }
                }
            }
        }

        // max_attempts >= 1，因此这里必然已经记录过一次 reqwest error。
        let source = last_error.expect("max_attempts is always at least one");

        error!(
            "[Network] Unable to connect to {url} after \
             {max_attempts} attempt(s): {source}"
        );

        Err(RequestUrlError::RequestFailed {
            url: url.to_string(),
            attempts: max_attempts,
            source,
        })
    }
}
pub const DEFAULT_RETRY: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlDocument {
    source: String,
}

impl XmlDocument {
    pub fn parse(source: impl Into<String>) -> Result<Self, RequestError> {
        let source = source.into();
        validate_xml(&source)?;

        Ok(Self { source })
    }

    pub fn as_str(&self) -> &str {
        &self.source
    }
}

impl AsRef<str> for XmlDocument {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

fn validate_xml(source: &str) -> Result<(), RequestError> {
    let mut reader = Reader::from_str(source);
    let mut buffer = Vec::new();

    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Eof) => return Ok(()),
            Ok(_) => {}
            Err(error) => {
                return Err(RequestError::InvalidXml(error.to_string()));
            }
        }

        buffer.clear();
    }
}

impl RequestUrl {
    /// Python:
    /// `get_torrents(url, filter=None, limit=None, retry=3)`
    ///
    /// Rust 无默认参数，因此 filter/limit/retry 显式传入。
    ///
    /// `filter=None` means no additional title filter. Application defaults
    /// are supplied by the RSS service wrapper instead of process-global
    /// settings, keeping this network client configuration-independent.
    pub fn get_torrents(
        &self,
        url: &str,
        filter: Option<&str>,
        limit: Option<i64>,
        retry: usize,
    ) -> Result<Vec<Torrent>, RequestError> {
        let xml = match self.get_xml(url, retry) {
            Ok(xml) => xml,
            Err(error @ (RequestError::Transport(_) | RequestError::Response(_))) => {
                // Python converted a failed HTTP request into
                // an empty torrent list. Keep malformed XML and invalid
                // filters as real errors, but do not turn a transient feed
                // outage into a failed whole RSS cycle.
                warn!("[Network] Failed to get torrents from {url}: {error}");
                return Ok(Vec::new());
            }
            Err(error) => return Err(error),
        };

        let filter = filter.unwrap_or_default();

        torrents_from_xml(&xml, filter, limit)
    }

    fn get_decoded<T, F>(&self, url: &str, retry: usize, decode: F) -> Result<T, RequestError>
    where
        F: Fn(Response) -> Result<T, reqwest::Error>,
    {
        let max_attempts = retry.max(1);
        let mut last_error = None;

        for attempt in 1..=max_attempts {
            let result = self
                .client
                .get(url)
                .send()
                .and_then(Response::error_for_status);

            match result {
                Ok(response) => match decode(response) {
                    Ok(value) => return Ok(value),
                    Err(error) => {
                        debug!(
                            "[Network] Failed to read response from {url} \
                             (attempt {attempt}/{max_attempts}): {error}"
                        );
                        last_error = Some(RequestError::Response(error));
                    }
                },
                Err(error) => {
                    debug!(
                        "[Network] Cannot connect to {url} \
                         (attempt {attempt}/{max_attempts}): {error}"
                    );
                    last_error = Some(RequestError::Transport(error.to_string()));
                }
            }

            if attempt < max_attempts && !self.config.retry_delay.is_zero() {
                thread::sleep(self.config.retry_delay);
            }
        }

        Err(last_error.expect("max_attempts is always at least one"))
    }

    #[cfg(test)]
    fn post_decoded<T, F>(
        &self,
        url: &str,
        data: &[(String, String)],
        retry: usize,
        decode: F,
    ) -> Result<T, RequestError>
    where
        F: FnOnce(Response) -> Result<T, reqwest::Error>,
    {
        let response = self
            .post_url(url, data, retry)
            .map_err(|error| RequestError::Transport(error.to_string()))?;
        decode(response).map_err(RequestError::Response)
    }

    pub fn get_xml(&self, url: &str, retry: usize) -> Result<XmlDocument, RequestError> {
        let text = self.get_decoded(url, retry, |response| response.text())?;
        XmlDocument::parse(text)
    }

    pub fn get_json(&self, url: &str) -> Result<Value, RequestError> {
        self.get_decoded(url, DEFAULT_RETRY, |response| response.json::<Value>())
    }

    #[cfg(test)]
    pub fn post_json(&self, url: &str, data: &Value) -> Result<Value, RequestError> {
        let fields = form_fields_from_json(data)?;
        self.post_decoded(url, &fields, DEFAULT_RETRY, |response| {
            response.json::<Value>()
        })
    }

    /// 对应 Python `post_data`：
    /// Python 实际返回 requests.Response，而不是其类型注解中的 dict。
    #[cfg(test)]
    pub fn post_data(&self, url: &str, data: &Value) -> Result<Response, RequestError> {
        let fields = form_fields_from_json(data)?;
        self.post_url(url, &fields, DEFAULT_RETRY)
            .map_err(|error| RequestError::Transport(error.to_string()))
    }

    /// 保留已有 RequestUrl::post_form API。
    ///
    /// data uses a JSON object for the original Python dict. Files use the
    /// existing explicit MultipartFile representation.
    #[cfg(test)]
    pub fn post_files(
        &self,
        url: &str,
        data: &Value,
        files: &[MultipartFile],
    ) -> Result<Response, RequestError> {
        let fields = form_fields_from_json(data)?;
        self.post_form(url, &fields, files)
            .map_err(|error| RequestError::Transport(error.to_string()))
    }

    pub fn get_html(&self, url: &str) -> Result<String, RequestError> {
        self.get_decoded(url, DEFAULT_RETRY, |response| response.text())
    }

    pub fn get_content(&self, url: &str) -> Result<Vec<u8>, RequestError> {
        self.get_decoded(url, DEFAULT_RETRY, |response| {
            response.bytes().map(|bytes| bytes.to_vec())
        })
    }

    #[cfg(test)]
    pub fn check_connection(&self, url: &str) -> Result<bool, RequestError> {
        Ok(self.check_url(url))
    }

    pub fn get_rss_title(&self, url: &str) -> Result<String, RequestError> {
        let xml = match self.get_xml(url, DEFAULT_RETRY) {
            Ok(xml) => xml,
            Err(error @ (RequestError::Transport(_) | RequestError::Response(_))) => {
                warn!("[Network] Failed to get RSS title from {url}: {error}");
                return Ok(String::new());
            }
            Err(error) => return Err(error),
        };
        rss_channel_title(xml.as_str()).map_err(RequestError::Mikan)
    }
}

/// 无网络的 RSS -> Torrent 核心逻辑。
///
/// Python 的过滤语义是：
/// `re.search(filter, title) is None` 时才保留 Torrent。
///
/// limit 检查发生在 push 之后，因此原 Python 中 limit=0 或负数时，
/// 如果至少存在一个通过过滤的 Torrent，仍然会返回第一个；这里保留该行为。
pub fn torrents_from_xml(
    xml: &XmlDocument,
    filter: &str,
    limit: Option<i64>,
) -> Result<Vec<Torrent>, RequestError> {
    let matcher = Regex::new(filter).map_err(RequestError::Regex)?;

    let (titles, urls, homepages) = rss_parser(xml.as_str()).map_err(RequestError::Mikan)?;

    let mut torrents = Vec::new();

    for ((title, torrent_url), homepage) in titles
        .into_iter()
        .zip(urls.into_iter())
        .zip(homepages.into_iter())
    {
        if matcher.is_match(&title) {
            continue;
        }

        let torrent_url = torrent_url.ok_or_else(|| RequestError::MissingTorrentUrl {
            title: title.clone(),
        })?;

        torrents.push(Torrent {
            name: title,
            url: torrent_url,
            homepage: Some(homepage),
            ..Torrent::default()
        });

        if let Some(limit) = limit {
            if torrents.len() as i64 >= limit {
                break;
            }
        }
    }

    Ok(torrents)
}

#[cfg(test)]
fn form_fields_from_json(data: &Value) -> Result<FormFields, RequestError> {
    let object = data.as_object().ok_or_else(|| {
        RequestError::InvalidFormData("form data must be a JSON object".to_owned())
    })?;

    object
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::Null => String::new(),
                Value::String(value) => value.clone(),
                Value::Bool(value) => value.to_string(),
                Value::Number(value) => value.to_string(),
                Value::Array(_) | Value::Object(_) => serde_json::to_string(value)
                    .map_err(|error| RequestError::InvalidFormData(error.to_string()))?,
            };

            Ok((key.clone(), value))
        })
        .collect()
}

#[derive(Debug)]
pub enum RequestError {
    Transport(String),
    Response(reqwest::Error),
    InvalidXml(String),
    Regex(regex::Error),
    Mikan(MikanParseError),
    SettingsNotInitialized,
    #[cfg(test)]
    InvalidFormData(String),
    MissingTorrentUrl {
        title: String,
    },
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(error) => {
                write!(f, "request failed: {error}")
            }
            Self::Response(error) => {
                write!(f, "failed to read response: {error}")
            }
            Self::InvalidXml(error) => {
                write!(f, "invalid XML: {error}")
            }
            Self::Regex(error) => {
                write!(f, "invalid RSS filter regex: {error}")
            }
            Self::Mikan(error) => {
                write!(f, "failed to parse Mikan RSS: {error}")
            }
            Self::SettingsNotInitialized => f.write_str(
                "global settings are not initialized; \
                     pass a filter explicitly or initialize conf::Settings",
            ),
            #[cfg(test)]
            Self::InvalidFormData(error) => {
                write!(f, "invalid form data: {error}")
            }
            Self::MissingTorrentUrl { title } => {
                write!(
                    f,
                    "RSS enclosure for torrent {title:?} has no url attribute"
                )
            }
        }
    }
}

impl StdError for RequestError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Response(error) => Some(error),
            Self::Regex(error) => Some(error),
            Self::Mikan(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::network::request_url::RequestUrlConfig;
    use mockito::Server;
    use serde_json::json;
    use std::io;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const RSS: &str = r#"
        <rss version="2.0">
          <channel>
            <title>Test Feed</title>
            <item>
              <title>[Group] Anime 01 1080p</title>
              <link>https://mikan.example/Home/Episode/1</link>
              <enclosure
                url="https://mikan.example/Download/1.torrent"
                type="application/x-bittorrent"
              />
            </item>
            <item>
              <title>[Group] Anime 02 720p</title>
              <link>https://mikan.example/Home/Episode/2</link>
              <enclosure
                url="https://mikan.example/Download/2.torrent"
                type="application/x-bittorrent"
              />
            </item>
            <item>
              <title>[Group] Anime 03 1080p</title>
              <link>https://mikan.example/Download/3.torrent</link>
            </item>
          </channel>
        </rss>
    "#;

    #[test]
    fn xml_parser_accepts_valid_rss() {
        let document = XmlDocument::parse(RSS).unwrap();
        assert!(document.as_str().contains("<channel>"));
    }

    #[test]
    fn xml_parser_rejects_invalid_xml() {
        let result = XmlDocument::parse("<rss><channel></rss>");
        assert!(result.is_err());
    }

    #[test]
    fn torrent_filter_excludes_regex_matches() {
        let document = XmlDocument::parse(RSS).unwrap();

        let torrents = torrents_from_xml(&document, r"720p", None).unwrap();

        assert_eq!(torrents.len(), 2);
        assert_eq!(torrents[0].name, "[Group] Anime 01 1080p");
        assert_eq!(torrents[0].url, "https://mikan.example/Download/1.torrent");
        assert_eq!(
            torrents[0].homepage.as_deref(),
            Some("https://mikan.example/Home/Episode/1")
        );

        assert_eq!(torrents[1].name, "[Group] Anime 03 1080p");
        assert_eq!(torrents[1].homepage.as_deref(), Some(""));
    }

    #[test]
    fn torrent_limit_stops_after_requested_count() {
        let document = XmlDocument::parse(RSS).unwrap();

        let torrents = torrents_from_xml(&document, r"720p", Some(1)).unwrap();

        assert_eq!(torrents.len(), 1);
        assert_eq!(torrents[0].name, "[Group] Anime 01 1080p");
    }

    #[test]
    fn zero_limit_preserves_python_push_then_check_behavior() {
        let document = XmlDocument::parse(RSS).unwrap();

        let torrents = torrents_from_xml(&document, r"720p", Some(0)).unwrap();

        assert_eq!(torrents.len(), 1);
    }

    #[test]
    fn regex_filter_supports_python_style_alternation() {
        let document = XmlDocument::parse(RSS).unwrap();

        let torrents = torrents_from_xml(&document, r"720p|Anime 03", None).unwrap();

        assert_eq!(torrents.len(), 1);
        assert_eq!(torrents[0].name, "[Group] Anime 01 1080p");
    }

    #[test]
    fn request_url_covers_http_content_and_form_facades() {
        let mut server = Server::new();
        let _feed = server
            .mock("GET", "/feed")
            .with_status(200)
            .with_body(RSS)
            .create();
        let _json = server
            .mock("GET", "/json")
            .with_status(200)
            .with_body(r#"{"ok":true}"#)
            .create();
        let _post_json = server
            .mock("POST", "/post-json")
            .with_status(200)
            .with_body(r#"{"posted":true}"#)
            .create();
        let _post_data = server
            .mock("POST", "/post-data")
            .with_status(200)
            .with_body("data")
            .create();
        let _post_files = server
            .mock("POST", "/post-files")
            .with_status(200)
            .with_body("files")
            .create();
        let _html = server
            .mock("GET", "/html")
            .with_status(200)
            .with_body("<html>ok</html>")
            .create();
        let _bytes = server
            .mock("GET", "/bytes")
            .with_status(200)
            .with_body("binary")
            .create();
        let _check = server.mock("HEAD", "/check").with_status(200).create();

        let config = RequestUrlConfig {
            timeout: std::time::Duration::from_secs(2),
            retry_delay: std::time::Duration::from_millis(1),
            ..RequestUrlConfig::default()
        };
        let request = RequestUrl::new(config).unwrap();
        let base = server.url();

        let torrents = request
            .get_torrents(&format!("{base}/feed"), Some("720p"), Some(1), 1)
            .unwrap();
        assert_eq!(torrents.len(), 1);
        assert_eq!(
            request.get_rss_title(&format!("{base}/feed")).unwrap(),
            "Test Feed"
        );
        assert_eq!(
            request.get_json(&format!("{base}/json")).unwrap(),
            json!({"ok": true})
        );
        assert_eq!(
            request
                .post_json(
                    &format!("{base}/post-json"),
                    &json!({"enabled": true, "count": 2})
                )
                .unwrap(),
            json!({"posted": true})
        );
        assert!(request
            .post_json(&format!("{base}/post-json"), &json!("invalid"))
            .is_err());
        assert_eq!(
            request
                .post_data(&format!("{base}/post-data"), &json!({"name": "value"}))
                .unwrap()
                .text()
                .unwrap(),
            "data"
        );
        let file =
            MultipartFile::new("file", "test.txt", b"content".to_vec()).with_mime("text/plain");
        assert_eq!(
            request
                .post_files(
                    &format!("{base}/post-files"),
                    &json!({"name": "value"}),
                    &[file]
                )
                .unwrap()
                .text()
                .unwrap(),
            "files"
        );
        assert_eq!(
            request.get_html(&format!("{base}/html")).unwrap(),
            "<html>ok</html>"
        );
        assert_eq!(
            request.get_content(&format!("{base}/bytes")).unwrap(),
            b"binary"
        );
        assert!(request.check_connection(&format!("{base}/check")).unwrap());
    }

    #[test]
    fn get_xml_retries_when_response_body_read_fails() {
        let mut server = Server::new();
        let body_attempts = Arc::new(AtomicUsize::new(0));
        let body_attempts_for_mock = Arc::clone(&body_attempts);

        let _feed = server
            .mock("GET", "/flaky-feed")
            .with_chunked_body(move |writer| {
                if body_attempts_for_mock.fetch_add(1, Ordering::SeqCst) == 0 {
                    writer.write_all(b"<rss>")?;
                    return Err(io::Error::new(
                        io::ErrorKind::ConnectionReset,
                        "simulated response body reset",
                    ));
                }

                writer.write_all(RSS.as_bytes())
            })
            .create();

        let config = RequestUrlConfig {
            retry_delay: Duration::ZERO,
            ..RequestUrlConfig::default()
        };
        let request = RequestUrl::new(config).unwrap();
        let xml = request
            .get_xml(&format!("{}/flaky-feed", server.url()), 2)
            .unwrap();

        assert_eq!(xml.as_str(), RSS);
        assert_eq!(body_attempts.load(Ordering::SeqCst), 2);
    }
}
