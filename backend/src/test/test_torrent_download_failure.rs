#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io;

    use serde_json::{json, Value};

    use crate::module::downloader::download_client::{
        BoxError, DownloadClient, DownloaderBackend, TorrentContentFetcher, TorrentPathPolicy,
    };
    use crate::module::models::bangumi::Bangumi;
    use crate::module::models::torrent::Torrent;

    #[derive(Default)]
    struct FakeBackend {
        add_calls: RefCell<usize>,
    }

    impl DownloaderBackend for FakeBackend {
        fn auth(&self) -> Result<bool, BoxError> {
            Ok(true)
        }
        fn logout(&self) -> Result<(), BoxError> {
            Ok(())
        }
        fn check_host(&self) -> Result<bool, BoxError> {
            Ok(true)
        }
        fn prefs_init(&self, _prefs: &Value) -> Result<(), BoxError> {
            Ok(())
        }
        fn get_app_prefs(&self) -> Result<Value, BoxError> {
            Ok(json!({}))
        }
        fn add_category(&self, _category: &str) -> Result<(), BoxError> {
            Ok(())
        }
        fn torrents_info(
            &self,
            _status: &str,
            _category: &str,
            _tag: Option<&str>,
        ) -> Result<Vec<Value>, BoxError> {
            Ok(Vec::new())
        }
        fn torrents_files(&self, _hash: &str) -> Result<Vec<Value>, BoxError> {
            Ok(Vec::new())
        }
        fn torrents_rename_file(
            &self,
            _hash: &str,
            _old: &str,
            _new: &str,
        ) -> Result<bool, BoxError> {
            Ok(true)
        }
        fn torrents_delete(&self, _hashes: &str) -> Result<(), BoxError> {
            Ok(())
        }
        fn add_torrents(
            &self,
            _urls: Option<&[String]>,
            _files: Option<&[Vec<u8>]>,
            _save_path: &str,
            _category: &str,
        ) -> Result<bool, BoxError> {
            *self.add_calls.borrow_mut() += 1;
            Ok(true)
        }
        fn move_torrent(&self, _hashes: &str, _location: &str) -> Result<(), BoxError> {
            Ok(())
        }
        fn rss_add_feed(&self, _url: &str, _item_path: &str) -> Result<(), BoxError> {
            Ok(())
        }
        fn rss_remove_item(&self, _item_path: &str) -> Result<(), BoxError> {
            Ok(())
        }
        fn rss_get_feeds(&self) -> Result<Value, BoxError> {
            Ok(json!({}))
        }
        fn rss_set_rule(&self, _name: &str, _rule: &Value) -> Result<(), BoxError> {
            Ok(())
        }
        fn get_download_rule(&self) -> Result<Value, BoxError> {
            Ok(json!({}))
        }
        fn get_torrent_path(&self, _hashes: &str) -> Result<String, BoxError> {
            Ok(String::new())
        }
        fn set_category(&self, _hashes: &str, _category: &str) -> Result<(), BoxError> {
            Ok(())
        }
        fn remove_rule(&self, _name: &str) -> Result<(), BoxError> {
            Ok(())
        }
    }

    struct MissingContent;

    impl TorrentContentFetcher for MissingContent {
        fn get_content(&self, _url: &str) -> Result<Vec<u8>, BoxError> {
            Err(Box::new(io::Error::other("torrent content unavailable")))
        }
    }

    #[derive(Clone, Copy)]
    struct TestPath;

    impl TorrentPathPolicy for TestPath {
        fn join_path(&self, base: &str, child: &str) -> String {
            format!("{base}/{child}")
        }
        fn rule_name(&self, data: &Bangumi) -> String {
            data.official_title.clone()
        }
        fn gen_save_path(&self, data: &Bangumi, root: &str) -> String {
            format!("{root}/{}", data.official_title)
        }
    }

    #[test]
    fn test_missing_torrent_content_is_not_submitted_to_qbittorrent() {
        let backend = FakeBackend::default();
        let client = DownloadClient::new(backend, MissingContent, TestPath, "/downloads");
        let mut bangumi = Bangumi {
            official_title: "Test Bangumi".to_owned(),
            ..Bangumi::default()
        };
        let torrent = Torrent {
            url: "https://example.test/01.torrent".to_owned(),
            ..Torrent::default()
        };

        assert!(!client
            .add_torrent(&torrent, &mut bangumi)
            .expect("missing content should be handled normally"));
        assert_eq!(*client.client.add_calls.borrow(), 0);
    }
}
