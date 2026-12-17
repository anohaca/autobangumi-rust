use std::error::Error;
use std::fmt;
use std::sync::Arc;

use log::{debug, warn};

use crate::module::models::bangumi::Notification;
use crate::module::models::config::Notification as NotificationConfig;
use crate::module::network::request_url::ProxyConfig;

use super::plugin::{
    BarkNotification, BoxError, FileImageLoader, NotificationClient, NotificationImageLoader,
    NotificationPluginError, NotificationTransport, ReqwestNotificationTransport,
    ServerChanNotification, TelegramNotification, WecomNotification,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientType {
    Telegram,
    ServerChan,
    Bark,
    Wecom,
}

/// Rust equivalent of Python `getClient`.
///
/// Slack is not part of the configured notification router; this implementation
/// preserves the unsupported-type behavior.
pub fn get_client(notification_type: &str) -> Option<ClientType> {
    match notification_type.to_ascii_lowercase().as_str() {
        "telegram" => Some(ClientType::Telegram),

        "server-chan" => Some(ClientType::ServerChan),

        "bark" => Some(ClientType::Bark),

        "wecom" => Some(ClientType::Wecom),

        _ => None,
    }
}

/// Explicit replacement for:
///
/// `with Database() as db:
///      db.bangumi.match_posters(...)`
///
/// The Database implementation is not assumed to exist in Rust.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationPoster {
    pub local_path: Option<String>,
    pub source_url: Option<String>,
}

pub trait PosterRepository: Send + Sync {
    fn match_posters(&self, official_title: &str) -> Result<NotificationPoster, BoxError>;
}

pub fn build_notifier_with_proxy(
    notification_type: &str,
    token: &str,
    chat_id: &str,
    proxy: Option<ProxyConfig>,
) -> Result<Box<dyn NotificationClient>, NotificationError> {
    let transport = Arc::new(
        ReqwestNotificationTransport::new_with_proxy(proxy).map_err(NotificationError::Plugin)?,
    );

    let image_loader: Arc<dyn NotificationImageLoader> = Arc::new(FileImageLoader);

    build_notifier_with_dependencies(notification_type, token, chat_id, transport, image_loader)
}

pub fn build_notifier_with_dependencies(
    notification_type: &str,
    token: &str,
    chat_id: &str,
    transport: Arc<dyn NotificationTransport>,
    image_loader: Arc<dyn NotificationImageLoader>,
) -> Result<Box<dyn NotificationClient>, NotificationError> {
    let client_type = get_client(notification_type)
        .ok_or_else(|| NotificationError::UnsupportedType(notification_type.to_owned()))?;

    let notifier: Box<dyn NotificationClient> = match client_type {
        ClientType::Telegram => Box::new(TelegramNotification::with_dependencies(
            token,
            chat_id,
            transport,
            image_loader,
        )),

        ClientType::ServerChan => {
            Box::new(ServerChanNotification::with_transport(token, "", transport))
        }

        ClientType::Bark => Box::new(BarkNotification::with_transport(token, "", transport)),

        ClientType::Wecom => Box::new(WecomNotification::with_transport(token, chat_id, transport)),
    };

    Ok(notifier)
}

/// Equivalent to Python `send_test_notification`.
///
/// Unsupported notification types were Python ValueError; Rust returns an
/// explicit `NotificationError::UnsupportedType`.
pub fn send_test_notification(
    config: &NotificationConfig,
    proxy: Option<ProxyConfig>,
    poster_path: Option<&str>,
) -> Result<bool, NotificationError> {
    let token = config.token();

    let chat_id = config.chat_id();
    let notifier = build_notifier_with_proxy(&config.r#type, &token, &chat_id, proxy)?;

    send_test_notification_with_notifier(notifier.as_ref(), poster_path)
}

pub fn send_test_notification_with_notifier(
    notifier: &dyn NotificationClient,
    poster_path: Option<&str>,
) -> Result<bool, NotificationError> {
    let notify = Notification {
        official_title: "AutoBangumi 测试通知".to_owned(),

        season: 1,

        episode: 1,

        poster_path: poster_path
            .filter(|value| !is_http_url(value))
            .map(str::to_owned),

        poster_source_url: poster_path
            .filter(|value| is_http_url(value))
            .map(str::to_owned),
    };

    notifier
        .post_msg(&notify)
        .map_err(NotificationError::Plugin)
}

/// Rust replacement for Python `PostNotification`.
///
/// Python constructed its Database dependency implicitly. Rust requires a
/// `PosterRepository` to be provided explicitly.
pub struct PostNotification {
    notifier: Box<dyn NotificationClient>,

    poster_repository: Arc<dyn PosterRepository>,
}

impl PostNotification {
    pub fn new(
        config: &NotificationConfig,
        proxy: Option<ProxyConfig>,
        poster_repository: Arc<dyn PosterRepository>,
    ) -> Result<Self, NotificationError> {
        let token = config.token();
        let chat_id = config.chat_id();
        let notifier = build_notifier_with_proxy(&config.r#type, &token, &chat_id, proxy)?;

        Ok(Self {
            notifier,
            poster_repository,
        })
    }

    #[cfg(test)]
    pub fn with_dependencies(
        notifier: Box<dyn NotificationClient>,
        poster_repository: Arc<dyn PosterRepository>,
    ) -> Self {
        Self {
            notifier,
            poster_repository,
        }
    }

    /// Equivalent to `_get_poster`.
    ///
    /// Database failures were outside the Python `send_msg` try/except block,
    /// so they remain real Rust errors instead of being converted to false.
    pub fn get_poster(&self, notify: &mut Notification) -> Result<(), NotificationError> {
        let poster = self
            .poster_repository
            .match_posters(&notify.official_title)
            .map_err(|error| NotificationError::PosterRepository(error.to_string()))?;

        notify.poster_path = poster.local_path;

        notify.poster_source_url = poster.source_url;

        Ok(())
    }

    /// Exact Python return semantics:
    ///
    /// - poster/database failure -> exception -> Rust Err
    /// - notifier raises -> Python returns False -> Rust Ok(Some(false))
    /// - notifier returns either True OR False normally -> Python ignores the
    ///   return value and falls through -> Rust Ok(None)
    ///
    /// The surprising successful `None` behavior is preserved deliberately.
    pub fn send_msg(&self, notify: &mut Notification) -> Result<Option<bool>, NotificationError> {
        self.get_poster(notify)?;

        match self.notifier.post_msg(notify) {
            Ok(_) => {
                debug!("Send notification: {}", notify.official_title);

                Ok(None)
            }

            Err(error) => {
                warn!("Failed to send notification: {}", error);

                Ok(Some(false))
            }
        }
    }

    /// Static Rust counterpart of Python context-manager `__enter__`.
    pub fn enter(&mut self) -> Result<&mut Self, NotificationError> {
        self.notifier.enter().map_err(NotificationError::Plugin)?;

        Ok(self)
    }

    /// Static Rust counterpart of Python context-manager `__exit__`.
    pub fn exit(&mut self) -> Result<(), NotificationError> {
        self.notifier.exit().map_err(NotificationError::Plugin)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationError {
    UnsupportedType(String),
    SettingsNotInitialized,
    PosterRepository(String),
    Plugin(NotificationPluginError),
}

impl fmt::Display for NotificationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedType(value) => {
                write!(f, "Unsupported notification type: {value}")
            }

            Self::SettingsNotInitialized => f.write_str("global settings are not initialized"),

            Self::PosterRepository(error) => {
                write!(f, "poster lookup failed: {error}")
            }

            Self::Plugin(error) => {
                write!(f, "notification plugin failed: {error}")
            }
        }
    }
}

fn is_http_url(value: &str) -> bool {
    value.starts_with("http://") || value.starts_with("https://")
}

impl Error for NotificationError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Plugin(error) => Some(error),

            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::notification::plugin::{NotificationFile, NotificationHttpResponse};
    use std::io;

    struct StaticNotifier {
        result: Result<bool, NotificationPluginError>,
    }

    impl NotificationClient for StaticNotifier {
        fn post_msg(&self, _notify: &Notification) -> Result<bool, NotificationPluginError> {
            self.result.clone()
        }
    }

    struct MockRepository {
        local_path: Option<String>,
        source_url: Option<String>,
        fail: bool,
    }

    impl PosterRepository for MockRepository {
        fn match_posters(&self, _official_title: &str) -> Result<NotificationPoster, BoxError> {
            if self.fail {
                return Err(Box::new(io::Error::other("database failed")));
            }

            Ok(NotificationPoster {
                local_path: self.local_path.clone(),
                source_url: self.source_url.clone(),
            })
        }
    }

    #[test]
    fn routing_is_case_insensitive() {
        assert_eq!(get_client("TELEGRAM"), Some(ClientType::Telegram));

        assert_eq!(get_client("Server-Chan"), Some(ClientType::ServerChan));

        assert_eq!(get_client("BARK"), Some(ClientType::Bark));

        assert_eq!(get_client("weCOM"), Some(ClientType::Wecom));
    }

    #[test]
    fn slack_is_not_part_of_python_router() {
        assert_eq!(get_client("slack"), None);
    }

    #[test]
    fn test_notification_uses_expected_fields() {
        struct InspectNotifier;

        impl NotificationClient for InspectNotifier {
            fn post_msg(&self, notify: &Notification) -> Result<bool, NotificationPluginError> {
                assert_eq!(notify.official_title, "AutoBangumi 测试通知");

                assert_eq!(notify.season, 1);

                assert_eq!(notify.episode, 1);

                assert_eq!(notify.poster_path.as_deref(), Some("poster.jpg"));

                Ok(true)
            }
        }

        assert!(
            send_test_notification_with_notifier(&InspectNotifier, Some("poster.jpg",),).unwrap()
        );
    }

    #[test]
    fn post_notification_updates_poster() {
        let post = PostNotification::with_dependencies(
            Box::new(StaticNotifier { result: Ok(true) }),
            Arc::new(MockRepository {
                local_path: Some("poster.jpg".to_owned()),
                source_url: Some("https://example.com/poster.jpg".to_owned()),
                fail: false,
            }),
        );

        let mut notify = Notification {
            official_title: "Anime".to_owned(),
            season: 1,
            episode: 2,
            poster_path: None,
            poster_source_url: None,
        };

        assert_eq!(post.send_msg(&mut notify,).unwrap(), None);

        assert_eq!(notify.poster_path.as_deref(), Some("poster.jpg"));
        assert_eq!(
            notify.poster_source_url.as_deref(),
            Some("https://example.com/poster.jpg")
        );
    }

    #[test]
    fn notifier_exception_becomes_false() {
        let post = PostNotification::with_dependencies(
            Box::new(StaticNotifier {
                result: Err(NotificationPluginError::Transport("offline".to_owned())),
            }),
            Arc::new(MockRepository {
                local_path: None,
                source_url: None,
                fail: false,
            }),
        );

        let mut notify = Notification {
            official_title: "Anime".to_owned(),
            season: 1,
            episode: 2,
            poster_path: None,
            poster_source_url: None,
        };

        assert_eq!(post.send_msg(&mut notify,).unwrap(), Some(false));
    }

    #[test]
    fn poster_repository_error_is_not_swallowed() {
        let post = PostNotification::with_dependencies(
            Box::new(StaticNotifier { result: Ok(true) }),
            Arc::new(MockRepository {
                local_path: None,
                source_url: None,
                fail: true,
            }),
        );

        let mut notify = Notification {
            official_title: "Anime".to_owned(),
            season: 1,
            episode: 1,
            poster_path: None,
            poster_source_url: None,
        };

        assert!(matches!(
            post.send_msg(&mut notify,),
            Err(NotificationError::PosterRepository(_))
        ));
    }

    #[test]
    fn notifier_factory_covers_supported_and_unsupported_types() {
        struct NoopTransport;
        impl NotificationTransport for NoopTransport {
            fn post_json(
                &self,
                _: &str,
                _: &serde_json::Value,
            ) -> Result<NotificationHttpResponse, BoxError> {
                Ok(NotificationHttpResponse { status_code: 200 })
            }

            fn post_multipart(
                &self,
                _: &str,
                _: &serde_json::Value,
                _: &[NotificationFile],
            ) -> Result<NotificationHttpResponse, BoxError> {
                Ok(NotificationHttpResponse { status_code: 200 })
            }
        }

        struct NoopLoader;
        impl NotificationImageLoader for NoopLoader {
            fn load_image(&self, _: Option<&str>) -> Result<Option<Vec<u8>>, BoxError> {
                Ok(None)
            }
        }

        for kind in ["telegram", "server-chan", "bark", "wecom"] {
            assert!(build_notifier_with_dependencies(
                kind,
                "token",
                "chat",
                Arc::new(NoopTransport),
                Arc::new(NoopLoader),
            )
            .is_ok());
        }
        assert!(matches!(
            build_notifier_with_dependencies(
                "slack",
                "token",
                "chat",
                Arc::new(NoopTransport),
                Arc::new(NoopLoader),
            ),
            Err(NotificationError::UnsupportedType(_))
        ));
    }

    #[test]
    fn notification_lifecycle_and_error_display_are_explicit() {
        let mut post = PostNotification::with_dependencies(
            Box::new(StaticNotifier { result: Ok(true) }),
            Arc::new(MockRepository {
                local_path: None,
                source_url: None,
                fail: false,
            }),
        );
        assert!(post.enter().is_ok());
        assert!(post.exit().is_ok());
        assert!(NotificationError::UnsupportedType("slack".to_owned())
            .to_string()
            .contains("slack"));
        assert!(NotificationError::SettingsNotInitialized
            .to_string()
            .contains("settings"));
        assert!(NotificationError::PosterRepository("db".to_owned())
            .to_string()
            .contains("poster"));
    }
}
