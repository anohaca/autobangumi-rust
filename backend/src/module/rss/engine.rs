use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;

use log::{debug, warn};
use regex::RegexBuilder;

use crate::module::downloader::download_client::{DownloadClient, TorrentSelection};
use crate::module::models::bangumi::Bangumi;
use crate::module::models::response::ResponseModel;
use crate::module::models::rss::RSSItem;
use crate::module::models::torrent::{DownloadedEpisode, Torrent};
use crate::module::network::request_url::RequestUrl;
use crate::module::parser::analyser::raw_parser;

pub const DEFAULT_RETRY: usize = 3;

pub use crate::module::utils::BoxError;

/// Network source used by RSSEngine.
pub trait RssEngineSource: Send + Sync {
    fn get_torrents(&self, url: &str, filter: Option<&str>) -> Result<Vec<Torrent>, BoxError>;
}

#[derive(Clone)]
pub struct ConfiguredRssSource {
    client: RequestUrl,
    default_filter: String,
}

impl ConfiguredRssSource {
    pub fn new(client: RequestUrl, default_filter: impl Into<String>) -> Self {
        Self {
            client,
            default_filter: default_filter.into(),
        }
    }
}

impl RssEngineSource for ConfiguredRssSource {
    fn get_torrents(&self, url: &str, filter: Option<&str>) -> Result<Vec<Torrent>, BoxError> {
        let filter = filter.unwrap_or(&self.default_filter);
        self.client
            .get_torrents(url, Some(filter), None, DEFAULT_RETRY)
            .map_err(|error_value| Box::new(error_value) as BoxError)
    }
}

impl RssEngineSource for RequestUrl {
    fn get_torrents(&self, url: &str, filter: Option<&str>) -> Result<Vec<Torrent>, BoxError> {
        RequestUrl::get_torrents(self, url, filter, None, DEFAULT_RETRY)
            .map_err(|error_value| Box::new(error_value) as BoxError)
    }
}

/// Explicit replacement for the SQLModel/Database inheritance used by the
/// Python RSSEngine.
///
/// Methods correspond directly to the database namespaces used by engine.py:
///
/// - rss.*
/// - torrent.*
/// - bangumi.*
/// - downloaded_episode.*
pub trait RssRepository {
    fn rss_search_id(&mut self, rss_id: i64) -> Result<Option<RSSItem>, BoxError>;

    fn rss_search_active(&mut self) -> Result<Vec<RSSItem>, BoxError>;

    fn torrent_check_new(&mut self, torrents: Vec<Torrent>) -> Result<Vec<Torrent>, BoxError>;

    /// Filters identities already present in another aggregate RSS source.
    /// The default keeps injected repositories backwards-compatible and is a
    /// no-op for repositories that do not model aggregate RSS rows.
    fn torrent_filter_other_aggregate_duplicates(
        &mut self,
        torrents: Vec<Torrent>,
        _rss_id: i64,
    ) -> Result<Vec<Torrent>, BoxError> {
        Ok(torrents)
    }

    fn torrent_mark_downloaded(&mut self, torrent: &mut Torrent) -> Result<(), BoxError>;

    fn torrent_schedule_retry(&mut self, torrent: &mut Torrent) -> Result<(), BoxError>;

    fn torrent_add_all(&mut self, torrents: &[Torrent]) -> Result<(), BoxError>;

    fn bangumi_match_torrent(&mut self, torrent_name: &str) -> Result<Option<Bangumi>, BoxError>;

    fn bangumi_match_list(
        &mut self,
        torrents: &[Torrent],
        rss_url: &str,
    ) -> Result<Vec<Torrent>, BoxError>;

    fn bangumi_add_all(&mut self, bangumi: &[Bangumi]) -> Result<(), BoxError>;

    fn downloaded_episode_upsert(&mut self, episode: DownloadedEpisode) -> Result<(), BoxError>;
}

/// Explicit replacement for the DownloadClient calls required by RSSEngine.
pub trait RssDownloadClient {
    fn add_torrent(
        &self,
        torrent: TorrentSelection<'_>,
        bangumi: &mut Bangumi,
    ) -> Result<bool, BoxError>;
}

impl RssDownloadClient for DownloadClient {
    fn add_torrent(
        &self,
        torrent: TorrentSelection<'_>,
        bangumi: &mut Bangumi,
    ) -> Result<bool, BoxError> {
        DownloadClient::add_torrent(self, torrent, bangumi)
            .map_err(|error_value| Box::new(error_value) as BoxError)
    }
}

/// Explicit replacement for the raw title episode parser used when caching
/// DownloadedEpisode records.
pub trait EpisodeParser: Send + Sync {
    fn parse_episode(&self, torrent_name: &str) -> Result<Option<f64>, BoxError>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RawEpisodeParser;

impl EpisodeParser for RawEpisodeParser {
    fn parse_episode(&self, torrent_name: &str) -> Result<Option<f64>, BoxError> {
        let episode = raw_parser::raw_parser(torrent_name)
            .map_err(|error_value| Box::new(error_value) as BoxError)?;

        Ok(Some(episode.episode as f64))
    }
}

/// Rust replacement for:
///
/// `class RSSEngine(Database)`
///
/// Database and network dependencies are composition fields rather than
/// dynamic inheritance. Production uses the shared raw parser by default;
/// tests can inject a parser without adding another production type.
pub struct RSSEngine<R, S, E = RawEpisodeParser>
where
    R: RssRepository,
    S: RssEngineSource,
    E: EpisodeParser,
{
    repository: R,
    source: S,
    episode_parser: E,
    aggregate_cycle_identities: HashMap<String, HashSet<i64>>,
}

impl<R, S> RSSEngine<R, S, RawEpisodeParser>
where
    R: RssRepository,
    S: RssEngineSource,
{
    pub fn new(repository: R, source: S) -> Self {
        Self {
            repository,
            source,
            episode_parser: RawEpisodeParser,
            aggregate_cycle_identities: HashMap::new(),
        }
    }
}

impl<R, S, E> RSSEngine<R, S, E>
where
    R: RssRepository,
    S: RssEngineSource,
    E: EpisodeParser,
{
    #[cfg(test)]
    pub fn with_episode_parser(repository: R, source: S, episode_parser: E) -> Self {
        Self {
            repository,
            source,
            episode_parser,
            aggregate_cycle_identities: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub fn repository(&self) -> &R {
        &self.repository
    }

    #[cfg(test)]
    pub fn source(&self) -> &S {
        &self.source
    }

    /// Equivalent to Python `_get_torrents`.
    pub fn get_torrents_for_rss(&self, rss: &RSSItem) -> Result<Vec<Torrent>, RssEngineError> {
        let mut torrents = self
            .source
            .get_torrents(&rss.url, None)
            .map_err(RssEngineError::source)?;

        for torrent in &mut torrents {
            torrent.rss_id = rss.id;
        }

        Ok(torrents)
    }

    pub fn pull_rss(&mut self, rss_item: &RSSItem) -> Result<Vec<Torrent>, RssEngineError> {
        let torrents = self.get_torrents_for_rss(rss_item)?;

        self.filter_new_torrents(torrents)
    }

    /// Filters out torrents that have already been seen by the repository.
    ///
    /// RSS analysis runs before the regular refresh and must use the same
    /// repository-level de-duplication as the downloader path. Otherwise the
    /// matcher scans every item in every RSS feed on each refresh interval.
    pub fn filter_new_torrents(
        &mut self,
        torrents: Vec<Torrent>,
    ) -> Result<Vec<Torrent>, RssEngineError> {
        self.repository
            .torrent_check_new(torrents)
            .map_err(RssEngineError::repository)
    }

    pub fn filter_other_aggregate_duplicates(
        &mut self,
        torrents: Vec<Torrent>,
        rss_id: i64,
    ) -> Result<Vec<Torrent>, RssEngineError> {
        let cycle_identities = self
            .aggregate_cycle_identities
            .iter()
            .filter(|(_, source_ids)| source_ids.iter().any(|source_id| *source_id != rss_id))
            .map(|(identity, _)| identity.clone())
            .collect::<HashSet<_>>();
        self.repository
            .torrent_filter_other_aggregate_duplicates(torrents, rss_id)
            .map(|torrents| {
                torrents
                    .into_iter()
                    .filter(|torrent| {
                        torrent
                            .stable_identity()
                            .is_none_or(|identity| !cycle_identities.contains(&identity))
                    })
                    .collect()
            })
            .map_err(RssEngineError::repository)
    }

    /// Records successfully fetched aggregate identities for the current
    /// refresh cycle. This covers the analyzer phase, where torrent rows are
    /// intentionally persisted later by the regular refresh path.
    pub fn remember_aggregate_identities(&mut self, rss_id: Option<i64>, torrents: &[Torrent]) {
        let Some(rss_id) = rss_id else {
            return;
        };

        for torrent in torrents {
            if let Some(identity) = torrent.stable_identity() {
                self.aggregate_cycle_identities
                    .entry(identity)
                    .or_default()
                    .insert(rss_id);
            }
        }
    }

    pub fn match_torrent(
        &mut self,
        torrent: &mut Torrent,
    ) -> Result<Option<Bangumi>, RssEngineError> {
        let Some(matched) = self
            .repository
            .bangumi_match_torrent(&torrent.name)
            .map_err(RssEngineError::repository)?
        else {
            return Ok(None);
        };

        torrent.bangumi_id = matched.id;

        if matched.filter.is_empty() {
            return Ok(Some(matched));
        }

        let filter = matched.filter.replace(',', "|");

        let matcher = RegexBuilder::new(&filter)
            .case_insensitive(true)
            .build()
            .map_err(RssEngineError::Regex)?;

        if !matcher.is_match(&torrent.name) {
            Ok(Some(matched))
        } else {
            Ok(None)
        }
    }

    pub fn record_downloaded_torrent(
        &mut self,
        torrent: &Torrent,
        bangumi: &Bangumi,
    ) -> Result<(), RssEngineError> {
        let Some(episode) = self
            .episode_parser
            .parse_episode(&torrent.name)
            .map_err(RssEngineError::parser)?
        else {
            warn!("[Engine] Cannot cache episode: {}", torrent.name);

            return Ok(());
        };

        let bangumi_id = bangumi.id.ok_or(RssEngineError::MissingBangumiId)?;

        let downloaded = DownloadedEpisode {
            id: None,

            bangumi_id,

            season: bangumi.season,

            episode,

            name: torrent.name.clone(),

            torrent_hash: None,

            size: 0,

            completed_at: 0,
        };

        self.repository
            .downloaded_episode_upsert(downloaded)
            .map_err(RssEngineError::repository)?;

        debug!(
            "[Engine] Cached {} S{:02}E{}",
            bangumi.official_title, bangumi.season, episode,
        );

        Ok(())
    }

    /// Equivalent to Python `refresh_rss`.
    ///
    /// Python treats rss_id=0 as falsy and therefore refreshes all active RSS
    /// items. Rust preserves that detail.
    pub fn refresh_rss<D>(&mut self, client: &D, rss_id: Option<i64>) -> Result<(), RssEngineError>
    where
        D: RssDownloadClient,
    {
        self.refresh_rss_with_cancel(client, rss_id, || false)
    }

    pub fn refresh_rss_with_cancel<D, C>(
        &mut self,
        client: &D,
        rss_id: Option<i64>,
        mut cancelled: C,
    ) -> Result<(), RssEngineError>
    where
        D: RssDownloadClient,
        C: FnMut() -> bool,
    {
        let rss_items = match rss_id {
            None | Some(0) => self
                .repository
                .rss_search_active()
                .map_err(RssEngineError::repository)?,
            Some(rss_id) => self
                .repository
                .rss_search_id(rss_id)
                .map_err(RssEngineError::repository)?
                .into_iter()
                .collect(),
        };

        debug!("[Engine] Get {} RSS items", rss_items.len());
        let mut first_error = None;

        for rss_item in rss_items {
            if cancelled() {
                break;
            }
            if let Err(error) = self.refresh_one_rss(client, &rss_item, &mut cancelled) {
                warn!("[Engine] RSS {} failed: {error}", rss_item.url);
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }

        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn refresh_one_rss<D, C>(
        &mut self,
        client: &D,
        rss_item: &RSSItem,
        cancelled: &mut C,
    ) -> Result<(), RssEngineError>
    where
        D: RssDownloadClient,
        C: FnMut() -> bool,
    {
        let mut new_torrents = self.pull_rss(rss_item)?;
        if rss_item.aggregate && rss_item.aggregate_deduplicate {
            if let Some(rss_id) = rss_item.id {
                new_torrents = self.filter_other_aggregate_duplicates(new_torrents, rss_id)?;
            }
        }
        let mut downloaded: Vec<(Torrent, Bangumi)> = Vec::new();
        let mut processed_len = 0;

        for torrent in &mut new_torrents {
            if cancelled() {
                break;
            }
            // Only this processed prefix may be persisted if cancellation is
            // requested mid-feed. Persisting the untouched tail would make
            // those URLs look "already seen" on the next cycle.
            processed_len += 1;
            let Some(mut matched_data) = self.match_torrent(torrent)? else {
                continue;
            };

            let added = client
                .add_torrent(TorrentSelection::One(torrent), &mut matched_data)
                .map_err(RssEngineError::client)?;

            if added {
                debug!("[Engine] Add torrent {} to client", torrent.name);
                self.repository
                    .torrent_mark_downloaded(torrent)
                    .map_err(RssEngineError::repository)?;
                downloaded.push((torrent.clone(), matched_data));
            } else {
                self.repository
                    .torrent_schedule_retry(torrent)
                    .map_err(RssEngineError::repository)?;
            }
        }

        new_torrents.truncate(processed_len);

        self.repository
            .torrent_add_all(&new_torrents)
            .map_err(RssEngineError::repository)?;

        if rss_item.aggregate {
            self.remember_aggregate_identities(rss_item.id, &new_torrents);
        }

        for (torrent, bangumi) in downloaded {
            // Once the downloader accepted a torrent, finish local
            // reconciliation even if stop was requested in the meantime.
            self.record_downloaded_torrent(&torrent, &bangumi)?;
        }
        Ok(())
    }

    /// Explicit-client replacement for Python `download_bangumi`, which
    /// constructed DownloadClient implicitly through a context manager.
    pub fn download_bangumi<D>(
        &mut self,
        client: &D,
        bangumi: &mut Bangumi,
    ) -> Result<ResponseModel, RssEngineError>
    where
        D: RssDownloadClient,
    {
        let filter = bangumi.filter.replace(',', "|");

        let mut torrents = self
            .source
            .get_torrents(&bangumi.rss_link, Some(&filter))
            .map_err(RssEngineError::source)?;

        if torrents.is_empty() {
            return Ok(ResponseModel::new(
                false,
                406,
                format!("[Engine] Download {} failed.", bangumi.official_title,),
                format!("[Engine] 下载 {} 失败。", bangumi.official_title,),
            ));
        }

        let added = client
            .add_torrent(TorrentSelection::Many(&torrents), bangumi)
            .map_err(RssEngineError::client)?;

        if added {
            for torrent in &mut torrents {
                torrent.bangumi_id = bangumi.id;

                torrent.downloaded = true;
            }
        }

        self.repository
            .torrent_add_all(&torrents)
            .map_err(RssEngineError::repository)?;

        if added {
            for torrent in &torrents {
                self.record_downloaded_torrent(torrent, bangumi)?;
            }
        }

        // Python returns success whenever torrents were found, even when the
        // downloader reports `added == False`. Preserve that behavior.
        Ok(ResponseModel::new(
            true,
            200,
            format!("[Engine] Download {} successfully.", bangumi.official_title,),
            format!("下载 {} 成功。", bangumi.official_title,),
        ))
    }

    /// Used by RSSAnalyser::rss_to_data in place of dynamic
    /// `engine.bangumi.match_list`.
    pub fn match_bangumi_list(
        &mut self,
        torrents: &[Torrent],
        rss_url: &str,
    ) -> Result<Vec<Torrent>, RssEngineError> {
        self.repository
            .bangumi_match_list(torrents, rss_url)
            .map_err(RssEngineError::repository)
    }

    /// Used by RSSAnalyser::rss_to_data in place of dynamic
    /// `engine.bangumi.add_all`.
    pub fn add_bangumi_all(&mut self, bangumi: &[Bangumi]) -> Result<(), RssEngineError> {
        self.repository
            .bangumi_add_all(bangumi)
            .map_err(RssEngineError::repository)
    }
}

#[derive(Debug)]
pub enum RssEngineError {
    Source(String),
    Repository(String),
    Client(String),
    Parser(String),
    Regex(regex::Error),
    MissingBangumiId,
}

impl RssEngineError {
    fn source(error_value: BoxError) -> Self {
        Self::Source(error_value.to_string())
    }

    fn repository(error_value: BoxError) -> Self {
        Self::Repository(error_value.to_string())
    }

    fn client(error_value: BoxError) -> Self {
        Self::Client(error_value.to_string())
    }

    fn parser(error_value: BoxError) -> Self {
        Self::Parser(error_value.to_string())
    }
}

impl fmt::Display for RssEngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Source(error_value) => {
                write!(f, "RSS source error: {error_value}")
            }

            Self::Repository(error_value) => {
                write!(f, "RSS repository error: {error_value}")
            }

            Self::Client(error_value) => {
                write!(f, "RSS downloader error: {error_value}")
            }

            Self::Parser(error_value) => {
                write!(f, "RSS episode parser error: {error_value}")
            }

            Self::Regex(error_value) => {
                write!(f, "invalid bangumi filter regex: {error_value}")
            }

            Self::MissingBangumiId => {
                f.write_str("cannot record downloaded episode for Bangumi without id")
            }
        }
    }
}

impl Error for RssEngineError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Regex(error_value) => Some(error_value),

            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;

    #[derive(Default)]
    struct MockRepository {
        rss: HashMap<i64, RSSItem>,

        active: Vec<RSSItem>,

        match_result: Option<Bangumi>,

        stored_torrents: Vec<Torrent>,

        new_torrents: Option<Vec<Torrent>>,

        other_aggregate_torrents: Vec<Torrent>,

        aggregate_filter_calls: usize,

        downloaded: Vec<DownloadedEpisode>,

        retry_count: usize,
    }

    impl RssRepository for MockRepository {
        fn rss_search_id(&mut self, rss_id: i64) -> Result<Option<RSSItem>, BoxError> {
            Ok(self.rss.get(&rss_id).cloned())
        }

        fn rss_search_active(&mut self) -> Result<Vec<RSSItem>, BoxError> {
            Ok(self.active.clone())
        }

        fn torrent_check_new(&mut self, torrents: Vec<Torrent>) -> Result<Vec<Torrent>, BoxError> {
            Ok(self.new_torrents.clone().unwrap_or(torrents))
        }

        fn torrent_filter_other_aggregate_duplicates(
            &mut self,
            torrents: Vec<Torrent>,
            _rss_id: i64,
        ) -> Result<Vec<Torrent>, BoxError> {
            self.aggregate_filter_calls += 1;
            let known = self
                .other_aggregate_torrents
                .iter()
                .filter_map(Torrent::stable_identity)
                .collect::<HashSet<_>>();
            Ok(torrents
                .into_iter()
                .filter(|torrent| {
                    torrent
                        .stable_identity()
                        .is_none_or(|identity| !known.contains(&identity))
                })
                .collect())
        }

        fn torrent_mark_downloaded(&mut self, torrent: &mut Torrent) -> Result<(), BoxError> {
            torrent.downloaded = true;

            Ok(())
        }

        fn torrent_schedule_retry(&mut self, _torrent: &mut Torrent) -> Result<(), BoxError> {
            self.retry_count += 1;

            Ok(())
        }

        fn torrent_add_all(&mut self, torrents: &[Torrent]) -> Result<(), BoxError> {
            self.stored_torrents.extend_from_slice(torrents);

            Ok(())
        }

        fn bangumi_match_torrent(
            &mut self,
            _torrent_name: &str,
        ) -> Result<Option<Bangumi>, BoxError> {
            Ok(self.match_result.clone())
        }

        fn bangumi_match_list(
            &mut self,
            torrents: &[Torrent],
            _rss_url: &str,
        ) -> Result<Vec<Torrent>, BoxError> {
            Ok(torrents.to_vec())
        }

        fn bangumi_add_all(&mut self, _bangumi: &[Bangumi]) -> Result<(), BoxError> {
            Ok(())
        }

        fn downloaded_episode_upsert(
            &mut self,
            episode: DownloadedEpisode,
        ) -> Result<(), BoxError> {
            self.downloaded.push(episode);

            Ok(())
        }
    }

    struct MockSource {
        torrents: Vec<Torrent>,

        last_filter: Mutex<Option<Option<String>>>,

        fail_url: Option<String>,
    }

    impl RssEngineSource for MockSource {
        fn get_torrents(&self, url: &str, filter: Option<&str>) -> Result<Vec<Torrent>, BoxError> {
            *self.last_filter.lock().unwrap() = Some(filter.map(str::to_owned));

            if self.fail_url.as_deref() == Some(url) {
                return Err(Box::new(std::io::Error::other("feed failed")));
            }

            Ok(self.torrents.clone())
        }
    }

    struct MockEpisodeParser;

    impl EpisodeParser for MockEpisodeParser {
        fn parse_episode(&self, _torrent_name: &str) -> Result<Option<f64>, BoxError> {
            Ok(Some(3.0))
        }
    }

    struct MockClient {
        added: bool,
    }

    impl RssDownloadClient for MockClient {
        fn add_torrent(
            &self,
            _torrent: TorrentSelection<'_>,
            _bangumi: &mut Bangumi,
        ) -> Result<bool, BoxError> {
            Ok(self.added)
        }
    }

    fn torrent(name: &str) -> Torrent {
        Torrent {
            name: name.to_owned(),

            url: format!("https://example.com/{name}.torrent"),

            ..Torrent::default()
        }
    }

    fn rss() -> RSSItem {
        RSSItem {
            id: Some(5),

            name: Some("Feed".to_owned()),

            url: "https://example.com/rss".to_owned(),

            aggregate: true,

            aggregate_deduplicate: false,

            parser: "mikan".to_owned(),

            enabled: true,
        }
    }

    fn bangumi() -> Bangumi {
        Bangumi {
            id: Some(10),

            official_title: "Anime".to_owned(),

            title_raw: "Anime".to_owned(),

            filter: "720,\\d+-\\d+".to_owned(),

            rss_link: "https://example.com/rss".to_owned(),

            ..Bangumi::default()
        }
    }

    fn engine(
        repository: MockRepository,
        torrents: Vec<Torrent>,
    ) -> RSSEngine<MockRepository, MockSource, MockEpisodeParser> {
        RSSEngine::with_episode_parser(
            repository,
            MockSource {
                torrents,
                last_filter: Mutex::new(None),
                fail_url: None,
            },
            MockEpisodeParser,
        )
    }

    #[test]
    fn get_torrents_assigns_rss_id() {
        let engine = engine(MockRepository::default(), vec![torrent("Anime 01")]);

        let torrents = engine.get_torrents_for_rss(&rss()).unwrap();

        assert_eq!(torrents[0].rss_id, Some(5));
    }

    #[test]
    fn filter_new_torrents_returns_only_repository_candidates() {
        let repository = MockRepository {
            new_torrents: Some(vec![torrent("Anime 02")]),
            ..MockRepository::default()
        };
        let mut engine = engine(repository, Vec::new());

        let torrents = engine
            .filter_new_torrents(vec![torrent("Anime 01"), torrent("Anime 02")])
            .unwrap();

        assert_eq!(torrents.len(), 1);
        assert_eq!(torrents[0].name, "Anime 02");
    }

    #[test]
    fn filter_other_aggregate_duplicates_keeps_only_new_identities() {
        let existing = torrent("existing");
        let mut duplicate = torrent("different-title");
        duplicate.url = existing.url.clone();
        let fresh = torrent("fresh");
        let repository = MockRepository {
            other_aggregate_torrents: vec![existing],
            ..MockRepository::default()
        };
        let mut engine = engine(repository, Vec::new());

        let filtered = engine
            .filter_other_aggregate_duplicates(vec![duplicate, fresh], 2)
            .unwrap();

        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "fresh");
    }

    #[test]
    fn match_torrent_returns_match_when_filter_does_not_match() {
        let repository = MockRepository {
            match_result: Some(bangumi()),
            ..MockRepository::default()
        };

        let mut engine = engine(repository, Vec::new());

        let mut candidate = torrent("Anime 1080p 01");

        let matched = engine.match_torrent(&mut candidate).unwrap();

        assert!(matched.is_some());

        assert_eq!(candidate.bangumi_id, Some(10));
    }

    #[test]
    fn match_torrent_rejects_filter_match_case_insensitively() {
        let mut repository = MockRepository::default();

        let mut matched = bangumi();

        matched.filter = "720P".to_owned();

        repository.match_result = Some(matched);

        let mut engine = engine(repository, Vec::new());

        let mut candidate = torrent("Anime 720p 01");

        assert!(engine.match_torrent(&mut candidate,).unwrap().is_none());
    }

    #[test]
    fn downloaded_episode_is_recorded() {
        let mut engine = engine(MockRepository::default(), Vec::new());

        engine
            .record_downloaded_torrent(&torrent("Anime - 03"), &bangumi())
            .unwrap();

        let records = &engine.repository().downloaded;

        assert_eq!(records.len(), 1);

        assert_eq!(records[0].bangumi_id, 10);

        assert_eq!(records[0].episode, 3.0);
    }

    #[test]
    fn refresh_marks_and_records_successful_download() {
        let repository = MockRepository {
            active: vec![rss()],
            match_result: Some(bangumi()),
            ..MockRepository::default()
        };

        let mut engine = engine(repository, vec![torrent("Anime 1080p 03")]);

        engine
            .refresh_rss(&MockClient { added: true }, None)
            .unwrap();

        assert_eq!(engine.repository().stored_torrents.len(), 1);

        assert!(engine.repository().stored_torrents[0].downloaded);

        assert_eq!(engine.repository().downloaded.len(), 1);
    }

    #[test]
    fn refresh_deduplicates_aggregate_feed_before_downloading() {
        let mut aggregate = rss();
        aggregate.aggregate_deduplicate = true;
        let repository = MockRepository {
            active: vec![aggregate],
            match_result: Some(bangumi()),
            other_aggregate_torrents: vec![torrent("Anime 1080p 03")],
            ..MockRepository::default()
        };
        let mut engine = engine(
            repository,
            vec![torrent("Anime 1080p 03"), torrent("Anime 1080p 04")],
        );

        engine
            .refresh_rss(&MockClient { added: true }, None)
            .unwrap();

        assert_eq!(engine.repository().aggregate_filter_calls, 1);
        assert_eq!(engine.repository().stored_torrents.len(), 1);
        assert_eq!(
            engine.repository().stored_torrents[0].name,
            "Anime 1080p 04"
        );
    }

    #[test]
    fn refresh_honors_cancellation_before_processing_feed() {
        let repository = MockRepository {
            active: vec![rss()],
            match_result: Some(bangumi()),
            ..MockRepository::default()
        };
        let mut engine = engine(repository, vec![torrent("Anime 1080p 03")]);

        engine
            .refresh_rss_with_cancel(&MockClient { added: true }, None, || true)
            .unwrap();
        assert!(engine.repository().stored_torrents.is_empty());
    }

    #[test]
    fn cancellation_does_not_persist_unprocessed_feed_tail() {
        let repository = MockRepository {
            active: vec![rss()],
            ..MockRepository::default()
        };
        let mut engine = engine(repository, vec![torrent("Anime 01"), torrent("Anime 02")]);
        let calls = Cell::new(0_usize);

        engine
            .refresh_rss_with_cancel(&MockClient { added: true }, None, || {
                let next = calls.get() + 1;
                calls.set(next);
                next >= 3
            })
            .unwrap();

        assert_eq!(engine.repository().stored_torrents.len(), 1);
        assert!(engine.repository().stored_torrents[0].name.contains("01"));
    }

    #[test]
    fn refresh_continues_after_one_feed_fails() {
        let mut failed = rss();
        failed.id = Some(1);
        failed.url = "https://example.com/bad".to_owned();
        let mut healthy = rss();
        healthy.id = Some(2);
        healthy.url = "https://example.com/good".to_owned();
        let repository = MockRepository {
            active: vec![failed.clone(), healthy],
            match_result: Some(bangumi()),
            ..MockRepository::default()
        };
        let source = MockSource {
            torrents: vec![torrent("Anime 1080p 03")],
            last_filter: Mutex::new(None),
            fail_url: Some(failed.url),
        };
        let mut engine = RSSEngine::with_episode_parser(repository, source, MockEpisodeParser);

        assert!(engine
            .refresh_rss(&MockClient { added: true }, None)
            .is_err());
        assert_eq!(engine.repository().stored_torrents.len(), 1);
        assert_eq!(engine.repository().stored_torrents[0].rss_id, Some(2));
    }

    #[test]
    fn refresh_schedules_retry_when_downloader_returns_false() {
        let repository = MockRepository {
            active: vec![rss()],
            match_result: Some(bangumi()),
            ..MockRepository::default()
        };

        let mut engine = engine(repository, vec![torrent("Anime 1080p 03")]);

        engine
            .refresh_rss(&MockClient { added: false }, None)
            .unwrap();

        assert_eq!(engine.repository().retry_count, 1);

        assert!(engine.repository().downloaded.is_empty());
    }

    #[test]
    fn download_bangumi_uses_explicit_filter_and_marks_torrents() {
        let mut engine = engine(MockRepository::default(), vec![torrent("Anime 03")]);

        let mut bangumi = bangumi();

        let response = engine
            .download_bangumi(&MockClient { added: true }, &mut bangumi)
            .unwrap();

        assert!(response.status);

        assert_eq!(
            engine
                .source()
                .last_filter
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .as_deref(),
            Some(r"720|\d+-\d+")
        );

        assert!(engine.repository().stored_torrents[0].downloaded);
    }

    #[test]
    fn download_bangumi_without_torrents_returns_406() {
        let mut engine = engine(MockRepository::default(), Vec::new());

        let response = engine
            .download_bangumi(&MockClient { added: true }, &mut bangumi())
            .unwrap();

        assert!(!response.status);

        assert_eq!(response.status_code, 406);
    }
}
