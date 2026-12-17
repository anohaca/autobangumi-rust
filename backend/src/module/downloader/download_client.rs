use std::error::Error;
use std::fmt;

use log::{debug, info, warn};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;

use crate::module::models::bangumi::Bangumi;
use crate::module::models::config::Downloader;
use crate::module::models::torrent::Torrent;
use crate::module::network::request_url::RequestUrl;

use super::client::qb_downloader::{QbApi, QbClientError, QbDownloader, ReqwestQbApi};
use super::path::{DownloaderConfig, TorrentPath};

pub const DEFAULT_CATEGORY: &str = "Bangumi";

pub const COLLECTION_CATEGORY: &str = "BangumiCollection";

#[cfg(test)]
pub const DEFAULT_RSS_ITEM_PATH: &str = "Mikan_RSS";

pub use crate::module::utils::BoxError;

type TorrentUrls = Option<Vec<String>>;
type TorrentFiles = Option<Vec<Vec<u8>>>;
type PreparedTorrent = (TorrentUrls, TorrentFiles);

/// Explicit Rust replacement for the qBittorrent methods used by
/// DownloadClient.
///
/// This removes the Python dynamic client dependency and makes unit tests
/// independent of a running downloader.
pub trait DownloaderBackend {
    fn auth(&self) -> Result<bool, BoxError>;

    fn logout(&self) -> Result<(), BoxError>;

    fn check_host(&self) -> Result<bool, BoxError>;

    #[cfg(test)]
    fn prefs_init(&self, prefs: &Value) -> Result<(), BoxError>;

    #[cfg(test)]
    fn get_app_prefs(&self) -> Result<Value, BoxError>;

    #[cfg(test)]
    fn add_category(&self, category: &str) -> Result<(), BoxError>;

    fn torrents_info(
        &self,
        status_filter: &str,
        category: &str,
        tag: Option<&str>,
    ) -> Result<Vec<Value>, BoxError>;

    fn torrents_files(&self, torrent_hash: &str) -> Result<Vec<Value>, BoxError>;

    fn torrents_rename_file(
        &self,
        torrent_hash: &str,
        old_path: &str,
        new_path: &str,
    ) -> Result<bool, BoxError>;

    fn torrents_delete(&self, hashes: &str) -> Result<(), BoxError>;

    fn add_torrents(
        &self,
        torrent_urls: Option<&[String]>,
        torrent_files: Option<&[Vec<u8>]>,
        save_path: &str,
        category: &str,
    ) -> Result<bool, BoxError>;

    fn move_torrent(&self, hashes: &str, new_location: &str) -> Result<(), BoxError>;

    #[cfg(test)]
    fn rss_add_feed(&self, url: &str, item_path: &str) -> Result<(), BoxError>;

    #[cfg(test)]
    fn rss_remove_item(&self, item_path: &str) -> Result<(), BoxError>;

    #[cfg(test)]
    fn rss_get_feeds(&self) -> Result<Value, BoxError>;

    #[cfg(test)]
    fn rss_set_rule(&self, rule_name: &str, rule_def: &Value) -> Result<(), BoxError>;

    #[cfg(test)]
    fn get_download_rule(&self) -> Result<Value, BoxError>;

    #[cfg(test)]
    fn get_torrent_path(&self, hashes: &str) -> Result<String, BoxError>;

    fn set_category(&self, hashes: &str, category: &str) -> Result<(), BoxError>;

    #[cfg(test)]
    fn remove_rule(&self, rule_name: &str) -> Result<(), BoxError>;
}

impl<C> DownloaderBackend for QbDownloader<C>
where
    C: QbApi,
{
    fn auth(&self) -> Result<bool, BoxError> {
        Ok(QbDownloader::auth(self))
    }

    fn logout(&self) -> Result<(), BoxError> {
        QbDownloader::logout(self)?;
        Ok(())
    }

    fn check_host(&self) -> Result<bool, BoxError> {
        Ok(QbDownloader::check_host(self)?)
    }

    #[cfg(test)]
    fn prefs_init(&self, prefs: &Value) -> Result<(), BoxError> {
        QbDownloader::prefs_init(self, prefs).ok_or(QbClientError::RetryExhausted)?;
        Ok(())
    }

    #[cfg(test)]
    fn get_app_prefs(&self) -> Result<Value, BoxError> {
        Ok(QbDownloader::get_app_prefs(self).ok_or(QbClientError::RetryExhausted)?)
    }

    #[cfg(test)]
    fn add_category(&self, category: &str) -> Result<(), BoxError> {
        QbDownloader::add_category(self, category)?;
        Ok(())
    }

    fn torrents_info(
        &self,
        status_filter: &str,
        category: &str,
        tag: Option<&str>,
    ) -> Result<Vec<Value>, BoxError> {
        Ok(QbDownloader::torrents_info(
            self,
            status_filter,
            category,
            tag,
        )?)
    }

    fn torrents_files(&self, torrent_hash: &str) -> Result<Vec<Value>, BoxError> {
        Ok(QbDownloader::torrents_files(self, torrent_hash)?)
    }

    fn torrents_rename_file(
        &self,
        torrent_hash: &str,
        old_path: &str,
        new_path: &str,
    ) -> Result<bool, BoxError> {
        Ok(QbDownloader::torrents_rename_file(
            self,
            torrent_hash,
            old_path,
            new_path,
        )?)
    }

    fn torrents_delete(&self, hashes: &str) -> Result<(), BoxError> {
        QbDownloader::torrents_delete(self, hashes)?;
        Ok(())
    }

    fn add_torrents(
        &self,
        torrent_urls: Option<&[String]>,
        torrent_files: Option<&[Vec<u8>]>,
        save_path: &str,
        category: &str,
    ) -> Result<bool, BoxError> {
        Ok(QbDownloader::add_torrents(
            self,
            torrent_urls,
            torrent_files,
            save_path,
            category,
        )?)
    }

    fn move_torrent(&self, hashes: &str, new_location: &str) -> Result<(), BoxError> {
        QbDownloader::move_torrent(self, hashes, new_location)?;
        Ok(())
    }

    #[cfg(test)]
    fn rss_add_feed(&self, url: &str, item_path: &str) -> Result<(), BoxError> {
        QbDownloader::rss_add_feed(self, url, item_path)?;
        Ok(())
    }

    #[cfg(test)]
    fn rss_remove_item(&self, item_path: &str) -> Result<(), BoxError> {
        QbDownloader::rss_remove_item(self, item_path)?;
        Ok(())
    }

    #[cfg(test)]
    fn rss_get_feeds(&self) -> Result<Value, BoxError> {
        Ok(QbDownloader::rss_get_feeds(self)?)
    }

    #[cfg(test)]
    fn rss_set_rule(&self, rule_name: &str, rule_def: &Value) -> Result<(), BoxError> {
        QbDownloader::rss_set_rule(self, rule_name, rule_def)?;
        Ok(())
    }

    #[cfg(test)]
    fn get_download_rule(&self) -> Result<Value, BoxError> {
        Ok(QbDownloader::get_download_rule(self)?)
    }

    #[cfg(test)]
    fn get_torrent_path(&self, hashes: &str) -> Result<String, BoxError> {
        Ok(QbDownloader::get_torrent_path(self, hashes)?)
    }

    fn set_category(&self, hashes: &str, category: &str) -> Result<(), BoxError> {
        QbDownloader::set_category(self, hashes, category)?;
        Ok(())
    }

    #[cfg(test)]
    fn remove_rule(&self, rule_name: &str) -> Result<(), BoxError> {
        QbDownloader::remove_rule(self, rule_name)?;
        Ok(())
    }
}

/// HTTP content fetcher used for torrent files.
pub trait TorrentContentFetcher {
    fn get_content(&self, url: &str) -> Result<Vec<u8>, BoxError>;
}

impl TorrentContentFetcher for RequestUrl {
    fn get_content(&self, url: &str) -> Result<Vec<u8>, BoxError> {
        RequestUrl::get_content(self, url).map_err(|error| Box::new(error) as BoxError)
    }
}

/// Explicit replacement for the still-unmigrated Python `TorrentPath` base
/// class.
///
/// The path/rule-name policy cannot be inferred safely from this batch's
/// source, so it is injected rather than fabricated.
pub trait TorrentPathPolicy {
    #[cfg(test)]
    fn join_path(&self, base: &str, child: &str) -> String;

    #[cfg(test)]
    fn rule_name(&self, data: &Bangumi) -> String;

    fn gen_save_path(&self, data: &Bangumi, download_root: &str) -> String;
}

/// Runtime policy used by the application. It preserves the original
/// year-aware save path and optional group-tag rule name while keeping the
/// downloader abstraction independent from the full `TorrentPath` model.
///
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultTorrentPathPolicy {
    #[cfg(test)]
    group_tag: bool,
}

impl DefaultTorrentPathPolicy {
    pub const fn new(_group_tag: bool) -> Self {
        Self {
            #[cfg(test)]
            group_tag: _group_tag,
        }
    }

    fn path_helper(&self) -> TorrentPath {
        TorrentPath::new(DownloaderConfig::new(""), Default::default())
    }
}

impl TorrentPathPolicy for DefaultTorrentPathPolicy {
    #[cfg(test)]
    fn join_path(&self, base: &str, child: &str) -> String {
        self.path_helper().join_paths([base, child])
    }

    #[cfg(test)]
    fn rule_name(&self, data: &Bangumi) -> String {
        if self.group_tag {
            format!(
                "[{}] {} S{}",
                data.group_name.as_deref().unwrap_or("None"),
                data.official_title,
                data.season
            )
        } else {
            format!("{} S{}", data.official_title, data.season)
        }
    }

    fn gen_save_path(&self, data: &Bangumi, download_root: &str) -> String {
        let title = data
            .year
            .as_deref()
            .filter(|year| !year.is_empty())
            .map(|year| format!("{} ({year})", data.official_title))
            .unwrap_or_else(|| data.official_title.clone());

        let season = format!("Season {}", data.season);
        self.path_helper()
            .join_paths([download_root, &title, &season])
    }
}

pub enum TorrentSelection<'a> {
    One(&'a Torrent),
    Many(&'a [Torrent]),
}

impl<'a> From<&'a Torrent> for TorrentSelection<'a> {
    fn from(torrent: &'a Torrent) -> Self {
        Self::One(torrent)
    }
}

impl<'a> From<&'a [Torrent]> for TorrentSelection<'a> {
    fn from(torrents: &'a [Torrent]) -> Self {
        Self::Many(torrents)
    }
}

#[derive(Clone)]
pub struct DownloadClient<
    C = QbDownloader<ReqwestQbApi>,
    F = RequestUrl,
    P = DefaultTorrentPathPolicy,
> where
    C: DownloaderBackend,
    F: TorrentContentFetcher,
    P: TorrentPathPolicy,
{
    pub client: C,

    fetcher: F,
    path_policy: P,

    authed: bool,

    /// Python mutated global settings.downloader.path when empty. The resolved
    /// path is stored on DownloadClient explicitly instead.
    download_path: String,
}

impl<F, P> DownloadClient<QbDownloader<ReqwestQbApi>, F, P>
where
    F: TorrentContentFetcher,
    P: TorrentPathPolicy,
{
    pub fn from_downloader(
        downloader: &Downloader,
        fetcher: F,
        path_policy: P,
    ) -> Result<Self, DownloadClientError> {
        if downloader.r#type != "qbittorrent" {
            return Err(DownloadClientError::UnsupportedDownloaderType(
                downloader.r#type.clone(),
            ));
        }

        let host = downloader.host();

        let username = downloader.username();

        let password = downloader.password();

        let api_key = downloader.api_key();

        let client = QbDownloader::new_with_proxy(
            host,
            username,
            password,
            downloader.ssl,
            api_key,
            Some(downloader.api_key_enable),
            // The Python DownloadClient creates QbDownloader without the
            // application's RSS/web proxy. Keep qBittorrent on its direct
            // LAN connection; the proxy belongs to the RSS HTTP client and the
            // notification transport only.
            None,
        )
        .map_err(DownloadClientError::Qb)?;

        Ok(Self::new(
            client,
            fetcher,
            path_policy,
            downloader.path.clone(),
        ))
    }
}

impl<C, F, P> DownloadClient<C, F, P>
where
    C: DownloaderBackend,
    F: TorrentContentFetcher,
    P: TorrentPathPolicy,
{
    pub fn new(client: C, fetcher: F, path_policy: P, download_path: impl Into<String>) -> Self {
        Self {
            client,
            fetcher,
            path_policy,
            authed: false,
            download_path: download_path.into(),
        }
    }

    #[cfg(test)]
    pub fn authed(&self) -> bool {
        self.authed
    }

    pub fn download_path(&self) -> &str {
        &self.download_path
    }

    /// Equivalent to Python context-manager `__enter__`.
    pub fn enter(&mut self) -> Result<&mut Self, DownloadClientError> {
        if !self.authed {
            self.auth()?;
        } else {
            log::error!("[Downloader] Already authed.");
        }

        Ok(self)
    }

    /// Equivalent to Python context-manager `__exit__`.
    pub fn exit(&mut self) -> Result<(), DownloadClientError> {
        if self.authed {
            self.client.logout().map_err(DownloadClientError::backend)?;

            self.authed = false;
        }

        Ok(())
    }

    pub fn auth(&mut self) -> Result<(), DownloadClientError> {
        self.authed = self.client.auth().map_err(DownloadClientError::backend)?;

        if self.authed {
            debug!("[Downloader] Authed.");
        } else {
            log::error!("[Downloader] Auth failed.");
            return Err(DownloadClientError::AuthenticationFailed);
        }

        Ok(())
    }

    pub fn check_host(&self) -> Result<bool, DownloadClientError> {
        self.client
            .check_host()
            .map_err(DownloadClientError::backend)
    }

    pub fn get_torrent_info(
        &self,
        category: Option<&str>,
        status_filter: Option<&str>,
        tag: Option<&str>,
    ) -> Result<Vec<Value>, DownloadClientError> {
        self.client
            .torrents_info(
                status_filter.unwrap_or_default(),
                category.unwrap_or_default(),
                tag,
            )
            .map_err(DownloadClientError::backend)
    }

    pub fn get_torrent_files(&self, torrent_hash: &str) -> Result<Vec<Value>, DownloadClientError> {
        self.client
            .torrents_files(torrent_hash)
            .map_err(DownloadClientError::backend)
    }

    pub fn rename_torrent_file(
        &self,
        hash: &str,
        old_path: &str,
        new_path: &str,
    ) -> Result<bool, DownloadClientError> {
        info!("{} >> {}", old_path, new_path);

        self.client
            .torrents_rename_file(hash, old_path, new_path)
            .map_err(DownloadClientError::backend)
    }

    pub fn delete_torrent(&self, hashes: &str) -> Result<(), DownloadClientError> {
        self.client
            .torrents_delete(hashes)
            .map_err(DownloadClientError::backend)?;

        info!("[Downloader] Remove torrents.");

        Ok(())
    }

    pub fn add_torrent<'a>(
        &self,
        torrent: impl Into<TorrentSelection<'a>>,
        bangumi: &mut Bangumi,
    ) -> Result<bool, DownloadClientError> {
        if bangumi.save_path.as_deref().is_none_or(str::is_empty) {
            bangumi.save_path = Some(self.path_policy.gen_save_path(bangumi, &self.download_path));
        }

        let save_path = bangumi
            .save_path
            .as_deref()
            .ok_or(DownloadClientError::MissingSavePath)?;

        let (torrent_urls, torrent_files) = match torrent.into() {
            TorrentSelection::One(torrent) => {
                prepare_one_torrent(&self.fetcher, torrent, &bangumi.official_title)?
            }

            TorrentSelection::Many(torrents) => {
                if torrents.is_empty() {
                    debug!("[Downloader] No torrent found: {}", bangumi.official_title);

                    return Ok(false);
                }

                prepare_many_torrents(&self.fetcher, torrents, &bangumi.official_title)?
            }
        };

        if torrent_urls.is_none() && torrent_files.is_none() {
            return Ok(false);
        }

        let added = self
            .client
            .add_torrents(
                torrent_urls.as_deref(),
                torrent_files.as_deref(),
                save_path,
                DEFAULT_CATEGORY,
            )
            .map_err(DownloadClientError::backend)?;

        if added {
            debug!("[Downloader] Add torrent: {}", bangumi.official_title);
        } else {
            debug!(
                "[Downloader] Torrent added before: {}",
                bangumi.official_title
            );
        }

        Ok(added)
    }

    pub fn move_torrent(&self, hashes: &str, location: &str) -> Result<(), DownloadClientError> {
        self.client
            .move_torrent(hashes, location)
            .map_err(DownloadClientError::backend)
    }

    pub fn set_category(&self, hashes: &str, category: &str) -> Result<(), DownloadClientError> {
        self.client
            .set_category(hashes, category)
            .map_err(DownloadClientError::backend)
    }
}

/// Current Rust `Bangumi.filter` is a String, while the historical Python
/// DownloadClient still calls `"|".join(data.filter)` as if it were a list.
///
/// To remain compatible with the migrated model, comma-separated filter text
/// is treated as the historical list form. Already-regex-style strings without
/// commas are preserved as-is.
#[cfg(test)]
pub fn bangumi_filter_to_rule(filter: &str) -> String {
    if filter.contains(',') {
        filter
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("|")
    } else {
        filter.to_owned()
    }
}

fn prepare_one_torrent<F>(
    fetcher: &F,
    torrent: &Torrent,
    official_title: &str,
) -> Result<PreparedTorrent, DownloadClientError>
where
    F: TorrentContentFetcher,
{
    if torrent.url.contains("magnet") {
        return Ok((Some(vec![torrent.url.clone()]), None));
    }

    match fetcher.get_content(&torrent.url) {
        Ok(content) => Ok((None, Some(vec![content]))),

        Err(error) => {
            warn!(
                "[Downloader] Skip adding {}: torrent content download failed: {}",
                official_title, error
            );

            Ok((None, None))
        }
    }
}

fn prepare_many_torrents<F>(
    fetcher: &F,
    torrents: &[Torrent],
    official_title: &str,
) -> Result<PreparedTorrent, DownloadClientError>
where
    F: TorrentContentFetcher,
{
    if torrents[0].url.contains("magnet") {
        return Ok((
            Some(torrents.iter().map(|torrent| torrent.url.clone()).collect()),
            None,
        ));
    }

    let mut files = Vec::with_capacity(torrents.len());

    for torrent in torrents {
        match fetcher.get_content(&torrent.url) {
            Ok(content) => {
                files.push(content);
            }

            Err(error) => {
                warn!(
                    "[Downloader] Skip adding {}: torrent content download failed: {}",
                    official_title, error
                );

                return Ok((None, None));
            }
        }
    }

    Ok((None, Some(files)))
}

#[derive(Debug)]
pub enum DownloadClientError {
    UnsupportedDownloaderType(String),
    AuthenticationFailed,
    Qb(QbClientError),
    Backend(String),
    #[cfg(test)]
    MissingSavePathPreference,
    #[cfg(test)]
    MissingRuleName,
    MissingSavePath,
}

impl DownloadClientError {
    fn backend(error: BoxError) -> Self {
        Self::Backend(error.to_string())
    }
}

impl fmt::Display for DownloadClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedDownloaderType(downloader_type) => {
                write!(f, "Unsupported downloader type: {downloader_type}")
            }

            Self::AuthenticationFailed => f.write_str("downloader authentication failed"),

            Self::Qb(error) => {
                write!(f, "qBittorrent client error: {error}")
            }

            Self::Backend(error) => {
                write!(f, "downloader backend error: {error}")
            }

            #[cfg(test)]
            Self::MissingSavePathPreference => {
                f.write_str("downloader preferences contain no save_path")
            }

            #[cfg(test)]
            Self::MissingRuleName => f.write_str("Bangumi rule_name was not generated"),

            Self::MissingSavePath => f.write_str("Bangumi save_path was not generated"),
        }
    }
}

impl Error for DownloadClientError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Qb(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io;

    impl<C, F, P> DownloadClient<C, F, P>
    where
        C: DownloaderBackend,
        F: TorrentContentFetcher,
        P: TorrentPathPolicy,
    {
        fn init_downloader(&mut self) -> Result<(), DownloadClientError> {
            let prefs = json!({
                "rss_auto_downloading_enabled": true,
                "rss_max_articles_per_feed": 500,
                "rss_processing_enabled": true,
                "rss_refresh_interval": 30,
            });

            self.client
                .prefs_init(&prefs)
                .map_err(DownloadClientError::backend)?;

            if let Err(error) = self.client.add_category(COLLECTION_CATEGORY) {
                debug!(
                    "[Downloader] Cannot add new category, maybe already exists: {}",
                    error
                );
            }

            if self.download_path.is_empty() {
                let prefs = self
                    .client
                    .get_app_prefs()
                    .map_err(DownloadClientError::backend)?;

                let save_path = prefs
                    .get("save_path")
                    .and_then(Value::as_str)
                    .ok_or(DownloadClientError::MissingSavePathPreference)?;

                self.download_path = self.path_policy.join_path(save_path, "Bangumi");
            }

            Ok(())
        }

        fn set_rule(&self, data: &mut Bangumi) -> Result<(), DownloadClientError> {
            data.rule_name = Some(self.path_policy.rule_name(data));
            data.save_path = Some(self.path_policy.gen_save_path(data, &self.download_path));

            let rule_name = data
                .rule_name
                .as_deref()
                .ok_or(DownloadClientError::MissingRuleName)?;
            let save_path = data
                .save_path
                .as_deref()
                .ok_or(DownloadClientError::MissingSavePath)?;
            let rule = json!({
                "enable": true,
                "mustContain": data.title_raw,
                "mustNotContain": bangumi_filter_to_rule(&data.filter),
                "useRegex": true,
                "episodeFilter": "",
                "smartFilter": false,
                "previouslyMatchedEpisodes": [],
                "affectedFeeds": data.rss_link,
                "ignoreDays": 0,
                "lastMatch": "",
                "addPaused": false,
                "assignedCategory": DEFAULT_CATEGORY,
                "savePath": save_path,
            });

            self.client
                .rss_set_rule(rule_name, &rule)
                .map_err(DownloadClientError::backend)?;
            data.added = true;
            info!(
                "[Downloader] Add {} Season {} to auto download rules.",
                data.official_title, data.season
            );
            Ok(())
        }

        fn set_rules(&self, bangumi_info: &mut [Bangumi]) -> Result<(), DownloadClientError> {
            debug!("[Downloader] Start adding rules.");
            for info in bangumi_info {
                self.set_rule(info)?;
            }
            debug!("[Downloader] Finished.");
            Ok(())
        }

        fn add_rss_feed(
            &self,
            rss_link: &str,
            item_path: Option<&str>,
        ) -> Result<(), DownloadClientError> {
            self.client
                .rss_add_feed(rss_link, item_path.unwrap_or(DEFAULT_RSS_ITEM_PATH))
                .map_err(DownloadClientError::backend)
        }

        fn remove_rss_feed(&self, item_path: &str) -> Result<(), DownloadClientError> {
            self.client
                .rss_remove_item(item_path)
                .map_err(DownloadClientError::backend)
        }

        fn get_rss_feed(&self) -> Result<Value, DownloadClientError> {
            self.client
                .rss_get_feeds()
                .map_err(DownloadClientError::backend)
        }

        fn get_download_rules(&self) -> Result<Value, DownloadClientError> {
            self.client
                .get_download_rule()
                .map_err(DownloadClientError::backend)
        }

        fn get_torrent_path(&self, hashes: &str) -> Result<String, DownloadClientError> {
            self.client
                .get_torrent_path(hashes)
                .map_err(DownloadClientError::backend)
        }

        fn remove_rule(&self, rule_name: &str) -> Result<(), DownloadClientError> {
            self.client
                .remove_rule(rule_name)
                .map_err(DownloadClientError::backend)?;
            info!("[Downloader] Delete rule: {}", rule_name);
            Ok(())
        }
    }

    #[derive(Default)]
    struct MockBackend {
        auth_success: Option<bool>,

        rules: RefCell<Vec<Value>>,

        add_calls: RefCell<Vec<(TorrentUrls, TorrentFiles, String)>>,

        prefs: RefCell<Value>,
    }

    impl DownloaderBackend for MockBackend {
        fn auth(&self) -> Result<bool, BoxError> {
            Ok(self.auth_success.unwrap_or(true))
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
            Ok(self.prefs.borrow().clone())
        }

        fn add_category(&self, _category: &str) -> Result<(), BoxError> {
            Ok(())
        }

        fn torrents_info(
            &self,
            _status_filter: &str,
            _category: &str,
            _tag: Option<&str>,
        ) -> Result<Vec<Value>, BoxError> {
            Ok(Vec::new())
        }

        fn torrents_files(&self, _torrent_hash: &str) -> Result<Vec<Value>, BoxError> {
            Ok(Vec::new())
        }

        fn torrents_rename_file(
            &self,
            _torrent_hash: &str,
            _old_path: &str,
            _new_path: &str,
        ) -> Result<bool, BoxError> {
            Ok(true)
        }

        fn torrents_delete(&self, _hashes: &str) -> Result<(), BoxError> {
            Ok(())
        }

        fn add_torrents(
            &self,
            torrent_urls: Option<&[String]>,
            torrent_files: Option<&[Vec<u8>]>,
            save_path: &str,
            _category: &str,
        ) -> Result<bool, BoxError> {
            self.add_calls.borrow_mut().push((
                torrent_urls.map(<[String]>::to_vec),
                torrent_files.map(<[Vec<u8>]>::to_vec),
                save_path.to_owned(),
            ));

            Ok(true)
        }

        fn move_torrent(&self, _hashes: &str, _new_location: &str) -> Result<(), BoxError> {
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

        fn rss_set_rule(&self, _rule_name: &str, rule_def: &Value) -> Result<(), BoxError> {
            self.rules.borrow_mut().push(rule_def.clone());

            Ok(())
        }

        fn get_download_rule(&self) -> Result<Value, BoxError> {
            Ok(json!({}))
        }

        fn get_torrent_path(&self, _hashes: &str) -> Result<String, BoxError> {
            Ok("/downloads/Bangumi".to_owned())
        }

        fn set_category(&self, _hashes: &str, _category: &str) -> Result<(), BoxError> {
            Ok(())
        }

        fn remove_rule(&self, _rule_name: &str) -> Result<(), BoxError> {
            Ok(())
        }
    }

    struct MockFetcher {
        fail: bool,
    }

    impl TorrentContentFetcher for MockFetcher {
        fn get_content(&self, url: &str) -> Result<Vec<u8>, BoxError> {
            if self.fail {
                return Err(Box::new(io::Error::other("download failed")));
            }

            Ok(url.as_bytes().to_vec())
        }
    }

    #[derive(Clone, Copy)]
    struct MockPath;

    impl TorrentPathPolicy for MockPath {
        fn join_path(&self, base: &str, child: &str) -> String {
            format!("{}/{}", base.trim_end_matches('/'), child)
        }

        fn rule_name(&self, data: &Bangumi) -> String {
            format!("{}-S{}", data.title_raw, data.season)
        }

        fn gen_save_path(&self, data: &Bangumi, download_root: &str) -> String {
            format!("{}/{}", download_root, data.title_raw)
        }
    }

    fn client(
        backend: MockBackend,
        fail_fetch: bool,
        download_path: &str,
    ) -> DownloadClient<MockBackend, MockFetcher, MockPath> {
        DownloadClient::new(
            backend,
            MockFetcher { fail: fail_fetch },
            MockPath,
            download_path,
        )
    }

    #[test]
    fn comma_filter_is_converted_to_regex_alternation() {
        assert_eq!(bangumi_filter_to_rule(r"720,\d+-\d+"), r"720|\d+-\d+");

        assert_eq!(bangumi_filter_to_rule(r"720|\d+-\d+"), r"720|\d+-\d+");
    }

    #[test]
    fn set_rule_updates_bangumi_and_backend() {
        let backend = MockBackend::default();

        let client = client(backend, false, "/downloads/Bangumi");

        let mut bangumi = Bangumi {
            official_title: "Example".to_owned(),
            title_raw: "Example Raw".to_owned(),
            filter: r"720,\d+-\d+".to_owned(),
            rss_link: "https://example.com/rss".to_owned(),
            ..Bangumi::default()
        };

        client.set_rule(&mut bangumi).unwrap();

        assert!(bangumi.added);

        assert_eq!(bangumi.rule_name.as_deref(), Some("Example Raw-S1"));

        let rules = client.client.rules.borrow();

        assert_eq!(rules[0]["mustNotContain"], r"720|\d+-\d+");

        assert_eq!(rules[0]["assignedCategory"], DEFAULT_CATEGORY);
    }

    #[test]
    fn magnet_torrent_does_not_download_content() {
        let backend = MockBackend::default();

        let client = client(backend, true, "/downloads/Bangumi");

        let torrent = Torrent {
            url: "magnet:?xt=urn:btih:test".to_owned(),
            ..Torrent::default()
        };

        let mut bangumi = Bangumi::default();

        assert!(client.add_torrent(&torrent, &mut bangumi,).unwrap());

        let calls = client.client.add_calls.borrow();

        assert_eq!(
            calls[0].0.as_ref().unwrap(),
            &vec!["magnet:?xt=urn:btih:test".to_owned()]
        );

        assert!(calls[0].1.is_none());
    }

    #[test]
    fn torrent_file_content_is_downloaded_before_add() {
        let backend = MockBackend::default();

        let client = client(backend, false, "/downloads/Bangumi");

        let torrent = Torrent {
            url: "https://example.com/test.torrent".to_owned(),
            ..Torrent::default()
        };

        let mut bangumi = Bangumi::default();

        assert!(client.add_torrent(&torrent, &mut bangumi,).unwrap());

        let calls = client.client.add_calls.borrow();

        assert!(calls[0].0.is_none());

        assert_eq!(
            calls[0].1.as_ref().unwrap()[0],
            b"https://example.com/test.torrent"
        );
    }

    #[test]
    fn empty_torrent_list_returns_false() {
        let backend = MockBackend::default();

        let client = client(backend, false, "/downloads/Bangumi");

        let torrents: Vec<Torrent> = Vec::new();

        let mut bangumi = Bangumi::default();

        assert!(!client
            .add_torrent(torrents.as_slice(), &mut bangumi,)
            .unwrap());
    }

    #[test]
    fn failed_content_download_skips_add() {
        let backend = MockBackend::default();

        let client = client(backend, true, "/downloads/Bangumi");

        let torrent = Torrent {
            url: "https://example.com/test.torrent".to_owned(),
            ..Torrent::default()
        };

        let mut bangumi = Bangumi::default();

        let result = client.add_torrent(&torrent, &mut bangumi).unwrap();

        // No URLs and no files are submitted by the preparation stage when
        // downloading fails. Preserve Python's intended "skip adding" result.
        assert!(!result);

        let calls = client.client.add_calls.borrow();

        assert!(calls.is_empty());
    }

    #[test]
    fn init_downloader_resolves_empty_download_path() {
        let backend = MockBackend {
            prefs: RefCell::new(json!({
                "save_path":
                    "/downloads"
            })),
            ..MockBackend::default()
        };

        let mut client = client(backend, false, "");

        client.init_downloader().unwrap();

        assert_eq!(client.download_path(), "/downloads/Bangumi");
    }

    #[test]
    fn enter_rejects_unsuccessful_authentication() {
        let backend = MockBackend {
            auth_success: Some(false),
            ..MockBackend::default()
        };
        let mut client = client(backend, false, "/downloads/Bangumi");

        assert!(matches!(
            client.enter(),
            Err(DownloadClientError::AuthenticationFailed)
        ));
        assert!(!client.authed());
    }

    #[test]
    fn downloader_facade_covers_lifecycle_and_backend_operations() {
        let backend = MockBackend::default();
        let mut client = client(backend, false, "/downloads/Bangumi");
        assert!(!client.authed());
        assert!(client.check_host().unwrap());
        client.enter().unwrap();
        assert!(client.authed());
        client.enter().unwrap();
        client.init_downloader().unwrap();

        let mut rules = [
            Bangumi {
                official_title: "One".to_owned(),
                title_raw: "One Raw".to_owned(),
                ..Bangumi::default()
            },
            Bangumi {
                official_title: "Two".to_owned(),
                title_raw: "Two Raw".to_owned(),
                ..Bangumi::default()
            },
        ];
        client.set_rules(&mut rules).unwrap();
        assert!(rules.iter().all(|rule| rule.added));
        assert!(client
            .get_torrent_info(None, None, None)
            .unwrap()
            .is_empty());
        assert!(client.get_torrent_files("hash").unwrap().is_empty());
        assert!(client.rename_torrent_file("hash", "old", "new").unwrap());
        client.delete_torrent("hash").unwrap();
        client.move_torrent("hash", "/new").unwrap();
        client
            .add_rss_feed("https://example.com/rss", None)
            .unwrap();
        client.remove_rss_feed(DEFAULT_RSS_ITEM_PATH).unwrap();
        assert_eq!(client.get_rss_feed().unwrap(), json!({}));
        assert_eq!(client.get_download_rules().unwrap(), json!({}));
        assert_eq!(
            client.get_torrent_path("hash").unwrap(),
            "/downloads/Bangumi"
        );
        client.set_category("hash", DEFAULT_CATEGORY).unwrap();
        client.remove_rule("rule").unwrap();

        let torrents = [
            Torrent {
                url: "magnet:?xt=urn:btih:one".to_owned(),
                ..Torrent::default()
            },
            Torrent {
                url: "magnet:?xt=urn:btih:two".to_owned(),
                ..Torrent::default()
            },
        ];
        let mut bangumi = Bangumi::default();
        assert!(client.add_torrent(&torrents[..], &mut bangumi).unwrap());
        client.exit().unwrap();
        assert!(!client.authed());
        client.exit().unwrap();
    }
}
