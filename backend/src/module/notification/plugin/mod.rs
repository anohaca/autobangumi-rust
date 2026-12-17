use std::error::Error;
use std::fmt;
use std::sync::Arc;

use reqwest::blocking::{
    multipart::{Form, Part},
    Client,
};
use serde_json::Value;

use crate::module::models::bangumi::Notification;
use crate::module::network::request_url::ProxyConfig;
use crate::module::utils::cache_image;

pub mod bark;

pub mod server_chan;

pub mod telegram;

pub mod wecom;

pub use bark::BarkNotification;
pub use server_chan::ServerChanNotification;
pub use telegram::TelegramNotification;
pub use wecom::WecomNotification;

pub use crate::module::utils::BoxError;

pub fn remote_poster_url(notify: &Notification) -> Option<&str> {
    notify
        .poster_source_url
        .as_deref()
        .filter(|value| is_http_url(value))
        .or_else(|| {
            notify
                .poster_path
                .as_deref()
                .filter(|value| is_http_url(value))
        })
}

pub fn poster_reference(notify: &Notification) -> Option<&str> {
    notify
        .poster_source_url
        .as_deref()
        .or(notify.poster_path.as_deref())
}

fn is_http_url(value: &str) -> bool {
    value.starts_with("http://") || value.starts_with("https://")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationHttpResponse {
    pub status_code: u16,
}

impl NotificationHttpResponse {
    pub const fn is_ok(&self) -> bool {
        self.status_code == 200
    }
}

pub fn post_json_notification(
    transport: &dyn NotificationTransport,
    url: &str,
    data: &Value,
    provider: &str,
) -> Result<bool, NotificationPluginError> {
    let response = transport
        .post_json(url, data)
        .map_err(|error| NotificationPluginError::Transport(error.to_string()))?;
    log::debug!("{provider} notification: {}", response.status_code);
    Ok(response.is_ok())
}

pub fn post_multipart_notification(
    transport: &dyn NotificationTransport,
    url: &str,
    data: &Value,
    files: &[NotificationFile],
    provider: &str,
) -> Result<bool, NotificationPluginError> {
    let response = transport
        .post_multipart(url, data, files)
        .map_err(|error| NotificationPluginError::Transport(error.to_string()))?;
    log::debug!("{provider} notification: {}", response.status_code);
    Ok(response.is_ok())
}

pub trait NotificationSpec: Send + Sync + 'static {
    fn new(token: String, chat_id: String) -> Self;

    fn gen_message(notify: &Notification) -> String;

    fn post(
        &self,
        transport: &dyn NotificationTransport,
        notify: &Notification,
    ) -> Result<bool, NotificationPluginError>;
}

pub struct NotificationProvider<S> {
    spec: S,
    transport: Arc<dyn NotificationTransport>,
}

impl<S: NotificationSpec> NotificationProvider<S> {
    pub fn with_transport(
        token: impl Into<String>,
        chat_id: impl Into<String>,
        transport: Arc<dyn NotificationTransport>,
    ) -> Self {
        Self {
            spec: S::new(token.into(), chat_id.into()),
            transport,
        }
    }

    #[cfg(test)]
    pub fn gen_message(notify: &Notification) -> String {
        S::gen_message(notify)
    }

    pub fn post_msg(&self, notify: &Notification) -> Result<bool, NotificationPluginError> {
        self.spec.post(self.transport.as_ref(), notify)
    }
}

impl<S: NotificationSpec> NotificationClient for NotificationProvider<S> {
    fn post_msg(&self, notify: &Notification) -> Result<bool, NotificationPluginError> {
        self.post_msg(notify)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationFile {
    pub field_name: String,
    pub file_name: String,
    pub bytes: Vec<u8>,
}

impl NotificationFile {
    pub fn new(
        field_name: impl Into<String>,
        file_name: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Self {
        Self {
            field_name: field_name.into(),
            file_name: file_name.into(),
            bytes,
        }
    }
}

/// Explicit replacement for the old dynamic HTTP inheritance.
///
/// Each notification plugin performs exactly one HTTP send per `post_msg`,
/// matching the source files; this layer deliberately adds no hidden retry.
pub trait NotificationTransport: Send + Sync {
    fn post_json(&self, url: &str, data: &Value) -> Result<NotificationHttpResponse, BoxError>;

    fn post_multipart(
        &self,
        url: &str,
        data: &Value,
        files: &[NotificationFile],
    ) -> Result<NotificationHttpResponse, BoxError>;
}

#[derive(Clone)]
pub struct ReqwestNotificationTransport {
    client: Client,
}

impl ReqwestNotificationTransport {
    pub fn new_with_proxy(proxy: Option<ProxyConfig>) -> Result<Self, NotificationPluginError> {
        let mut builder = Client::builder().no_proxy();
        if let Some(proxy) = proxy {
            let proxy_url = proxy
                .to_proxy_url()
                .map_err(|error| NotificationPluginError::Transport(error.to_string()))?;
            let proxy = reqwest::Proxy::all(proxy_url.as_str())
                .map_err(|error| NotificationPluginError::Transport(error.to_string()))?;
            builder = builder.proxy(proxy);
        }

        Ok(Self {
            client: builder
                .build()
                .map_err(|error| NotificationPluginError::Transport(error.to_string()))?,
        })
    }
}

impl NotificationTransport for ReqwestNotificationTransport {
    fn post_json(&self, url: &str, data: &Value) -> Result<NotificationHttpResponse, BoxError> {
        let response = self
            .client
            .post(url)
            .json(data)
            .send()
            .map_err(|error| Box::new(error) as BoxError)?;

        Ok(NotificationHttpResponse {
            status_code: response.status().as_u16(),
        })
    }

    fn post_multipart(
        &self,
        url: &str,
        data: &Value,
        files: &[NotificationFile],
    ) -> Result<NotificationHttpResponse, BoxError> {
        let mut form = Form::new();

        let object = data.as_object().ok_or_else(|| {
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "multipart data must be a JSON object",
            )) as BoxError
        })?;

        for (key, value) in object {
            form = form.text(key.clone(), python_form_string(value));
        }

        for file in files {
            let part = Part::bytes(file.bytes.clone()).file_name(file.file_name.clone());

            form = form.part(file.field_name.clone(), part);
        }

        let response = self
            .client
            .post(url)
            .multipart(form)
            .send()
            .map_err(|error| Box::new(error) as BoxError)?;

        Ok(NotificationHttpResponse {
            status_code: response.status().as_u16(),
        })
    }
}

pub trait NotificationImageLoader: Send + Sync {
    fn load_image(&self, path: Option<&str>) -> Result<Option<Vec<u8>>, BoxError>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FileImageLoader;

impl NotificationImageLoader for FileImageLoader {
    fn load_image(&self, path: Option<&str>) -> Result<Option<Vec<u8>>, BoxError> {
        cache_image::load_image(path).map_err(|error| Box::new(error) as BoxError)
    }
}

/// Object-safe common interface replacing the dynamic Python notifier classes.
pub trait NotificationClient: Send + Sync {
    fn post_msg(&self, notify: &Notification) -> Result<bool, NotificationPluginError>;

    fn enter(&mut self) -> Result<(), NotificationPluginError> {
        Ok(())
    }

    fn exit(&mut self) -> Result<(), NotificationPluginError> {
        Ok(())
    }
}

pub fn python_optional_string(value: Option<&str>) -> String {
    value
        .map(str::to_owned)
        .unwrap_or_else(|| "None".to_owned())
}

fn python_form_string(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),

        Value::Bool(true) => "True".to_owned(),

        Value::Bool(false) => "False".to_owned(),

        Value::String(value) => value.clone(),

        Value::Number(value) => value.to_string(),

        other => other.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationPluginError {
    Transport(String),
    Image(String),
}

impl fmt::Display for NotificationPluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(error) => {
                write!(f, "notification transport error: {error}")
            }

            Self::Image(error) => {
                write!(f, "notification image error: {error}")
            }
        }
    }
}

impl Error for NotificationPluginError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_none_string_matches_f_string() {
        assert_eq!(python_optional_string(None,), "None");

        assert_eq!(python_optional_string(Some("poster.jpg",),), "poster.jpg");
    }

    #[test]
    fn http_response_only_accepts_200() {
        assert!(NotificationHttpResponse { status_code: 200 }.is_ok());

        assert!(!NotificationHttpResponse { status_code: 201 }.is_ok());
    }

    #[test]
    fn form_conversion_and_plugin_errors_match_python_values() {
        assert_eq!(python_form_string(&Value::Null), "None");
        assert_eq!(python_form_string(&Value::Bool(true)), "True");
        assert_eq!(python_form_string(&Value::Bool(false)), "False");
        assert_eq!(
            python_form_string(&Value::String("text".to_owned())),
            "text"
        );
        assert_eq!(python_form_string(&serde_json::json!(12)), "12");
        assert_eq!(python_form_string(&serde_json::json!([1, 2])), "[1,2]");

        let file = NotificationFile::new("image", "cover.jpg", vec![1, 2, 3]);
        assert_eq!(file.field_name, "image");
        assert_eq!(file.file_name, "cover.jpg");
        assert_eq!(file.bytes, vec![1, 2, 3]);

        assert!(NotificationPluginError::Transport("x".to_owned())
            .to_string()
            .contains("transport"));
        assert!(NotificationPluginError::Image("x".to_owned())
            .to_string()
            .contains("image"));
    }

    struct DummyClient;
    impl NotificationClient for DummyClient {
        fn post_msg(&self, _: &Notification) -> Result<bool, NotificationPluginError> {
            Ok(true)
        }
    }

    #[test]
    fn notification_client_default_lifecycle_is_noop() {
        let mut client = DummyClient;
        assert!(client.enter().is_ok());
        assert!(client.exit().is_ok());
        assert!(client
            .post_msg(&Notification::new("Anime", 1, 1, None))
            .unwrap());
    }
}
