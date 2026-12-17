use serde_json::json;

use crate::module::models::bangumi::Notification;

use super::{
    post_json_notification, post_multipart_notification, FileImageLoader, NotificationFile,
    NotificationImageLoader, NotificationPluginError, NotificationProvider, NotificationSpec,
    NotificationTransport,
};

pub type TelegramNotification = NotificationProvider<TelegramSpec>;

pub struct TelegramSpec {
    photo_url: String,
    message_url: String,
    chat_id: String,
    image_loader: std::sync::Arc<dyn NotificationImageLoader>,
}

impl NotificationSpec for TelegramSpec {
    fn new(token: String, chat_id: String) -> Self {
        Self {
            photo_url: format!("https://api.telegram.org/bot{token}/sendPhoto"),
            message_url: format!("https://api.telegram.org/bot{token}/sendMessage"),
            chat_id,
            image_loader: std::sync::Arc::new(FileImageLoader),
        }
    }

    fn gen_message(notify: &Notification) -> String {
        format!(
            "番剧名称：{}\n季度： 第{}季\n更新集数： 第{}集",
            notify.official_title, notify.season, notify.episode,
        )
    }

    fn post(
        &self,
        transport: &dyn NotificationTransport,
        notify: &Notification,
    ) -> Result<bool, NotificationPluginError> {
        let text = Self::gen_message(notify);

        let data = json!({
            "chat_id":
                self.chat_id,
            "caption":
                text,
            "text":
                text,
            "disable_notification":
                true,
        });

        let photo = self
            .image_loader
            .load_image(notify.poster_path.as_deref())
            .map_err(|error| NotificationPluginError::Image(error.to_string()))?;

        if let Some(photo) = photo.filter(|bytes| !bytes.is_empty()) {
            post_multipart_notification(
                transport,
                &self.photo_url,
                &data,
                &[NotificationFile::new("photo", "photo", photo)],
                "Telegram",
            )
        } else {
            post_json_notification(transport, &self.message_url, &data, "Telegram")
        }
    }
}

impl NotificationProvider<TelegramSpec> {
    pub fn with_dependencies(
        token: impl AsRef<str>,
        chat_id: impl Into<String>,
        transport: std::sync::Arc<dyn NotificationTransport>,
        image_loader: std::sync::Arc<dyn NotificationImageLoader>,
    ) -> Self {
        Self {
            spec: TelegramSpec {
                photo_url: format!("https://api.telegram.org/bot{}/sendPhoto", token.as_ref()),
                message_url: format!("https://api.telegram.org/bot{}/sendMessage", token.as_ref()),
                chat_id: chat_id.into(),
                image_loader,
            },
            transport,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::notification::plugin::{BoxError, NotificationHttpResponse};
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    struct MockLoader {
        bytes: Option<Vec<u8>>,
    }

    impl NotificationImageLoader for MockLoader {
        fn load_image(&self, _path: Option<&str>) -> Result<Option<Vec<u8>>, BoxError> {
            Ok(self.bytes.clone())
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Call {
        Json,
        Multipart,
    }

    struct MockTransport {
        call: Mutex<Option<Call>>,
    }

    impl NotificationTransport for MockTransport {
        fn post_json(&self, url: &str, data: &Value) -> Result<NotificationHttpResponse, BoxError> {
            assert_eq!(url, "https://api.telegram.org/bottoken/sendMessage");

            assert_eq!(data["chat_id"], "123");

            assert_eq!(data["disable_notification"], true);

            *self.call.lock().unwrap() = Some(Call::Json);

            Ok(NotificationHttpResponse { status_code: 200 })
        }

        fn post_multipart(
            &self,
            url: &str,
            data: &Value,
            files: &[NotificationFile],
        ) -> Result<NotificationHttpResponse, BoxError> {
            assert_eq!(url, "https://api.telegram.org/bottoken/sendPhoto");

            assert_eq!(data["chat_id"], "123");

            assert_eq!(files.len(), 1);

            assert_eq!(files[0].field_name, "photo");

            assert_eq!(files[0].bytes, b"image");

            *self.call.lock().unwrap() = Some(Call::Multipart);

            Ok(NotificationHttpResponse { status_code: 200 })
        }
    }

    fn notify() -> Notification {
        Notification {
            official_title: "Anime".to_owned(),

            season: 1,

            episode: 2,

            poster_path: Some("posters/a.jpg".to_owned()),

            poster_source_url: None,
        }
    }

    #[test]
    fn message_matches_python() {
        assert_eq!(
            TelegramNotification::gen_message(&notify(),),
            "番剧名称：Anime\n季度： 第1季\n更新集数： 第2集"
        );
    }

    #[test]
    fn photo_uses_multipart_endpoint() {
        let transport = Arc::new(MockTransport {
            call: Mutex::new(None),
        });

        let notifier = TelegramNotification::with_dependencies(
            "token",
            "123",
            transport.clone(),
            Arc::new(MockLoader {
                bytes: Some(b"image".to_vec()),
            }),
        );

        assert!(notifier.post_msg(&notify(),).unwrap());

        assert_eq!(*transport.call.lock().unwrap(), Some(Call::Multipart));
    }

    #[test]
    fn missing_photo_uses_message_endpoint() {
        let transport = Arc::new(MockTransport {
            call: Mutex::new(None),
        });

        let notifier = TelegramNotification::with_dependencies(
            "token",
            "123",
            transport.clone(),
            Arc::new(MockLoader { bytes: None }),
        );

        assert!(notifier.post_msg(&notify(),).unwrap());

        assert_eq!(*transport.call.lock().unwrap(), Some(Call::Json));
    }

    #[test]
    fn empty_photo_bytes_are_falsy_like_python() {
        let transport = Arc::new(MockTransport {
            call: Mutex::new(None),
        });

        let notifier = TelegramNotification::with_dependencies(
            "token",
            "123",
            transport.clone(),
            Arc::new(MockLoader {
                bytes: Some(Vec::new()),
            }),
        );

        notifier.post_msg(&notify()).unwrap();

        assert_eq!(*transport.call.lock().unwrap(), Some(Call::Json));
    }
}
