use serde_json::json;

use crate::module::models::bangumi::Notification;

use super::{
    post_json_notification, poster_reference, python_optional_string, NotificationPluginError,
    NotificationProvider, NotificationSpec, NotificationTransport,
};

pub type ServerChanNotification = NotificationProvider<ServerChanSpec>;

pub struct ServerChanSpec {
    notification_url: String,
}

impl NotificationSpec for ServerChanSpec {
    fn new(token: String, _chat_id: String) -> Self {
        Self {
            notification_url: format!("https://sctapi.ftqq.com/{token}.send"),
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
        let text = Self::gen_message(notify);

        let data = json!({
            "title":
                notify.official_title,
            "desp":
                text,
        });

        post_json_notification(transport, &self.notification_url, &data, "ServerChan")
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
            assert_eq!(url, "https://sctapi.ftqq.com/key.send");

            *self.payload.lock().unwrap() = Some(data.clone());

            Ok(NotificationHttpResponse { status_code: 200 })
        }

        fn post_multipart(
            &self,
            _url: &str,
            _data: &Value,
            _files: &[NotificationFile],
        ) -> Result<NotificationHttpResponse, BoxError> {
            panic!("ServerChan must not use multipart");
        }
    }

    #[test]
    fn message_includes_python_none_when_no_poster() {
        let notify = Notification {
            official_title: "Anime".to_owned(),
            season: 1,
            episode: 2,
            poster_path: None,
            poster_source_url: None,
        };

        assert_eq!(
            ServerChanNotification::gen_message(&notify,),
            "番剧名称：Anime\n季度： 第1季\n更新集数： 第2集\nNone"
        );
    }

    #[test]
    fn post_payload_uses_title_and_desp() {
        let transport = Arc::new(MockTransport {
            payload: Mutex::new(None),
        });

        let notifier = ServerChanNotification::with_transport("key", "", transport.clone());

        let notify = Notification {
            official_title: "Anime".to_owned(),
            season: 1,
            episode: 2,
            poster_path: Some("poster".to_owned()),
            poster_source_url: None,
        };

        assert!(notifier.post_msg(&notify,).unwrap());

        let payload = transport.payload.lock().unwrap().clone().unwrap();

        assert_eq!(payload["title"], "Anime");

        assert_eq!(
            payload["desp"],
            "番剧名称：Anime\n季度： 第1季\n更新集数： 第2集\nposter"
        );
    }
}
