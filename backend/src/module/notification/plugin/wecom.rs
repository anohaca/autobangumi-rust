use serde_json::json;

use crate::module::models::bangumi::Notification;

use super::{
    post_json_notification, poster_reference, python_optional_string, remote_poster_url,
    NotificationPluginError, NotificationProvider, NotificationSpec, NotificationTransport,
};

pub const MIKAN_PLACEHOLDER: &str = "https://mikanani.me";

pub const DEFAULT_PICTURE: &str =
    "https://article.biliimg.com/bfs/article/d8bcd0408bf32594fd82f27de7d2c685829d1b2e.png";

pub type WecomNotification = NotificationProvider<WecomSpec>;

pub struct WecomSpec {
    /// Python uses chat_id directly as the push URL.
    notification_url: String,
    token: String,
}

impl NotificationSpec for WecomSpec {
    fn new(token: String, chat_id: String) -> Self {
        Self {
            notification_url: chat_id,
            token,
        }
    }

    fn gen_message(notify: &Notification) -> String {
        format!(
            "番剧名称：{}\n季度： 第{}季\n更新集数： 第{}集\n{}",
            notify.official_title,
            notify.season,
            notify.episode,
            python_optional_string(poster_reference(notify),),
        )
    }

    fn post(
        &self,
        transport: &dyn NotificationTransport,
        notify: &Notification,
    ) -> Result<bool, NotificationPluginError> {
        let title = format!("【番剧更新】{}", notify.official_title,);

        let msg = Self::gen_message(notify);

        let picurl = match remote_poster_url(notify) {
            Some(MIKAN_PLACEHOLDER) => Some(DEFAULT_PICTURE),

            other => other,
        };

        let data = json!({
            "key":
                self.token,
            "type":
                "news",
            "title":
                title,
            "msg":
                msg,
            "picurl":
                picurl,
        });

        post_json_notification(transport, &self.notification_url, &data, "Wecom")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::notification::plugin::{
        BoxError, NotificationFile, NotificationHttpResponse,
    };
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    struct MockTransport {
        payload: Mutex<Option<Value>>,
    }

    impl NotificationTransport for MockTransport {
        fn post_json(&self, url: &str, data: &Value) -> Result<NotificationHttpResponse, BoxError> {
            assert_eq!(url, "https://push.example/api");

            *self.payload.lock().unwrap() = Some(data.clone());

            Ok(NotificationHttpResponse { status_code: 200 })
        }

        fn post_multipart(
            &self,
            _url: &str,
            _data: &Value,
            _files: &[NotificationFile],
        ) -> Result<NotificationHttpResponse, BoxError> {
            panic!("Wecom must not use multipart");
        }
    }

    #[test]
    fn mikan_root_uses_default_picture() {
        let transport = Arc::new(MockTransport {
            payload: Mutex::new(None),
        });

        let notifier =
            WecomNotification::with_transport("key", "https://push.example/api", transport.clone());

        let notify = Notification {
            official_title: "Anime".to_owned(),

            season: 1,

            episode: 2,

            poster_path: Some(MIKAN_PLACEHOLDER.to_owned()),

            poster_source_url: None,
        };

        assert!(notifier.post_msg(&notify,).unwrap());

        let payload = transport.payload.lock().unwrap().clone().unwrap();

        assert_eq!(payload["picurl"], DEFAULT_PICTURE);

        assert_eq!(payload["title"], "【番剧更新】Anime");

        assert_eq!(payload["type"], "news");
    }

    #[test]
    fn missing_poster_is_json_null() {
        let transport = Arc::new(MockTransport {
            payload: Mutex::new(None),
        });

        let notifier =
            WecomNotification::with_transport("key", "https://push.example/api", transport.clone());

        notifier
            .post_msg(&Notification {
                official_title: "Anime".to_owned(),
                season: 1,
                episode: 1,
                poster_path: None,
                poster_source_url: None,
            })
            .unwrap();

        assert!(transport.payload.lock().unwrap().as_ref().unwrap()["picurl"].is_null());
    }

    #[test]
    fn local_poster_uses_public_source_url_for_picture() {
        let transport = Arc::new(MockTransport {
            payload: Mutex::new(None),
        });
        let notifier =
            WecomNotification::with_transport("key", "https://push.example/api", transport.clone());
        let notify = Notification {
            official_title: "Anime".to_owned(),
            season: 1,
            episode: 1,
            poster_path: Some("posters/local.jpg".to_owned()),
            poster_source_url: Some("https://cdn.example/poster.jpg".to_owned()),
        };

        assert!(notifier.post_msg(&notify).unwrap());

        let payload = transport.payload.lock().unwrap().clone().unwrap();
        assert_eq!(payload["picurl"], "https://cdn.example/poster.jpg");
    }

    #[test]
    fn message_preserves_python_none_string() {
        let notify = Notification {
            official_title: "Anime".to_owned(),
            season: 3,
            episode: 7,
            poster_path: None,
            poster_source_url: None,
        };

        assert_eq!(
            WecomNotification::gen_message(&notify,),
            "番剧名称：Anime\n季度： 第3季\n更新集数： 第7集\nNone"
        );
    }
}
