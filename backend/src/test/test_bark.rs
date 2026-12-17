#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};

    use crate::module::models::bangumi::Notification;
    use crate::module::notification::notification::send_test_notification_with_notifier;
    use crate::module::notification::plugin::{
        BarkNotification, BoxError, NotificationClient, NotificationFile, NotificationHttpResponse,
        NotificationPluginError, NotificationTransport,
    };

    #[derive(Clone, Default)]
    struct FakeTransport {
        sent: Arc<Mutex<Option<Value>>>,
    }

    impl NotificationTransport for FakeTransport {
        fn post_json(
            &self,
            _url: &str,
            data: &Value,
        ) -> Result<NotificationHttpResponse, BoxError> {
            *self
                .sent
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(data.clone());
            Ok(NotificationHttpResponse { status_code: 200 })
        }

        fn post_multipart(
            &self,
            _url: &str,
            _data: &Value,
            _files: &[NotificationFile],
        ) -> Result<NotificationHttpResponse, BoxError> {
            panic!("Bark must not use multipart")
        }
    }

    fn notification(poster: Option<&str>) -> Notification {
        serde_json::from_value(json!({
            "official_title": "测试番剧",
            "season": 1,
            "episode": 2,
            "poster_path": poster
        }))
        .expect("notification model should deserialize")
    }

    #[test]
    fn test_bark_sends_source_poster_as_icon() {
        let transport = FakeTransport::default();
        let sent = Arc::clone(&transport.sent);
        let notifier = BarkNotification::with_transport("test-device-key", "", Arc::new(transport));
        let poster = "https://image.tmdb.org/t/p/w780/poster.jpg";

        assert!(notifier
            .post_msg(&notification(Some(poster)))
            .expect("bark request should succeed"));

        let sent = sent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .expect("payload should be captured");
        assert_eq!(sent.get("icon").and_then(Value::as_str), Some(poster));
        assert_eq!(
            sent.get("device_key").and_then(Value::as_str),
            Some("test-device-key")
        );
        assert!(!sent
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains(poster));
    }

    #[test]
    fn test_bark_omits_empty_poster() {
        let transport = FakeTransport::default();
        let sent = Arc::clone(&transport.sent);
        let notifier = BarkNotification::with_transport("test-device-key", "", Arc::new(transport));

        assert!(notifier
            .post_msg(&notification(None))
            .expect("bark request should succeed"));

        let sent = sent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .expect("payload should be captured");
        assert!(sent.get("icon").is_none());
    }

    #[derive(Clone, Default)]
    struct Received(Arc<Mutex<Option<Notification>>>);

    struct FakeNotifier {
        received: Received,
    }

    impl NotificationClient for FakeNotifier {
        fn post_msg(&self, notify: &Notification) -> Result<bool, NotificationPluginError> {
            *self
                .received
                .0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(notify.clone());
            Ok(true)
        }
    }

    #[test]
    fn test_notification_uses_source_poster() {
        let received = Received::default();
        let notifier = FakeNotifier {
            received: received.clone(),
        };
        let poster = "https://image.tmdb.org/t/p/w780/original.jpg";

        assert!(
            send_test_notification_with_notifier(&notifier, Some(poster))
                .expect("test notification should succeed")
        );

        let notify = received
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .expect("notification should be captured");
        assert_eq!(notify.poster_path, None);
        assert_eq!(notify.poster_source_url.as_deref(), Some(poster));
    }
}
