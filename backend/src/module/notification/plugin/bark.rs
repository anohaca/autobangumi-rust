use serde_json::{Map, Value};

use crate::module::models::bangumi::Notification;

use super::{
    post_json_notification, remote_poster_url, NotificationPluginError, NotificationProvider,
    NotificationSpec, NotificationTransport,
};

pub const NOTIFICATION_URL: &str = "https://api.day.app/push";

pub type BarkNotification = NotificationProvider<BarkSpec>;

pub struct BarkSpec {
    token: String,
    notification_url: String,
}

impl NotificationSpec for BarkSpec {
    fn new(token: String, _chat_id: String) -> Self {
        Self {
            token,
            notification_url: NOTIFICATION_URL.to_owned(),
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

        let mut data = Map::new();

        data.insert(
            "title".to_owned(),
            Value::String(notify.official_title.clone()),
        );

        data.insert("body".to_owned(), Value::String(text));

        data.insert("device_key".to_owned(), Value::String(self.token.clone()));

        if let Some(poster_url) = remote_poster_url(notify) {
            data.insert("icon".to_owned(), Value::String(poster_url.to_owned()));
        }

        post_json_notification(
            transport,
            &self.notification_url,
            &Value::Object(data),
            "Bark",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::notification::plugin::{
        BoxError, NotificationFile, NotificationHttpResponse,
    };
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    struct MockTransport {
        status: u16,

        payload: Mutex<Option<Value>>,
    }

    impl NotificationTransport for MockTransport {
        fn post_json(&self, url: &str, data: &Value) -> Result<NotificationHttpResponse, BoxError> {
            assert_eq!(url, NOTIFICATION_URL);

            *self.payload.lock().unwrap() = Some(data.clone());

            Ok(NotificationHttpResponse {
                status_code: self.status,
            })
        }

        fn post_multipart(
            &self,
            _url: &str,
            _data: &Value,
            _files: &[NotificationFile],
        ) -> Result<NotificationHttpResponse, BoxError> {
            panic!("Bark must not use multipart");
        }
    }

    fn notify() -> Notification {
        Notification {
            official_title: "测试动画".to_owned(),

            season: 2,

            episode: 3,

            poster_path: Some("posters/local.jpg".to_owned()),

            poster_source_url: Some("https://example.com/poster.jpg".to_owned()),
        }
    }

    #[test]
    fn message_matches_python_format() {
        assert_eq!(
            BarkNotification::gen_message(&notify(),),
            "番剧名称：测试动画\n季度： 第2季\n更新集数： 第3集"
        );
    }

    #[test]
    fn payload_contains_icon_when_present() {
        let transport = Arc::new(MockTransport {
            status: 200,
            payload: Mutex::new(None),
        });

        let bark = BarkNotification::with_transport("device-key", "", transport.clone());

        assert!(bark.post_msg(&notify(),).unwrap());

        let payload = transport.payload.lock().unwrap().clone().unwrap();

        assert_eq!(
            payload,
            json!({
                "title": "测试动画",
                "body":
                    "番剧名称：测试动画\n季度： 第2季\n更新集数： 第3集",
                "device_key":
                    "device-key",
                "icon":
                    "https://example.com/poster.jpg"
            })
        );
    }

    #[test]
    fn non_200_returns_false() {
        let bark = BarkNotification::with_transport(
            "token",
            "",
            Arc::new(MockTransport {
                status: 500,
                payload: Mutex::new(None),
            }),
        );

        assert!(!bark.post_msg(&notify(),).unwrap());
    }
}
