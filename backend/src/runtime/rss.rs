use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use log::{info, warn};

use crate::module::database::bangumi::{BangumiMatchIndex, SqliteBangumiRepository};
use crate::module::database::downloaded_episode::{
    DownloadedEpisodeDatabase, SqliteDownloadedEpisodeRepository,
};
use crate::module::database::rss::SqliteRSSRepository;
use crate::module::database::torrent::{SqliteTorrentRepository, TorrentDatabase};
use crate::module::models::bangumi::Bangumi;
use crate::module::models::rss::RSSItem;
use crate::module::models::torrent::{DownloadedEpisode, Torrent};
use crate::module::parser::title_parser::TitleParser;
use crate::module::rss::analyser::{RSSAnalyser, RssAnalyserError};
use crate::module::rss::engine::{ConfiguredRssSource, RSSEngine, RssRepository};

use super::error::RuntimeResultExt;
use super::workers::StopSignal;
use super::{AppRuntime, RuntimeError, RuntimeMessage, RuntimeResult};

const TMDB_METADATA_FAILURE_COOLDOWN: Duration = Duration::from_secs(10 * 60);

#[derive(Clone)]
pub struct RuntimeRssRepository {
    pub bangumi: Arc<SqliteBangumiRepository>,
    pub rss: Arc<SqliteRSSRepository>,
    pub torrent: Arc<SqliteTorrentRepository>,
    pub downloaded_episode: Arc<SqliteDownloadedEpisodeRepository>,
    bangumi_match_index: Option<BangumiMatchIndex>,
}

impl RuntimeRssRepository {
    pub fn new(runtime: &AppRuntime) -> Self {
        Self {
            bangumi: Arc::clone(&runtime.bangumi),
            rss: Arc::clone(&runtime.rss),
            torrent: Arc::clone(&runtime.torrent),
            downloaded_episode: Arc::clone(&runtime.downloaded_episode),
            bangumi_match_index: None,
        }
    }
}

impl RssRepository for RuntimeRssRepository {
    fn rss_search_id(
        &mut self,
        rss_id: i64,
    ) -> Result<Option<RSSItem>, crate::module::rss::engine::BoxError> {
        self.rss.by_id(rss_id).map_err(rss_storage_error)
    }

    fn rss_search_active(&mut self) -> Result<Vec<RSSItem>, crate::module::rss::engine::BoxError> {
        self.rss.active().map_err(rss_storage_error)
    }

    fn torrent_check_new(
        &mut self,
        torrents: Vec<Torrent>,
    ) -> Result<Vec<Torrent>, crate::module::rss::engine::BoxError> {
        let urls = torrents
            .iter()
            .map(|torrent| torrent.url.clone())
            .collect::<Vec<_>>();
        let known = self
            .torrent
            .find_by_urls(&urls)
            .map_err(rss_storage_error)?
            .into_iter()
            .map(|torrent| (torrent.url.clone(), torrent))
            .collect::<HashMap<_, _>>();

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
            .unwrap_or(0);

        Ok(TorrentDatabase::check_new_against(&known, torrents, now))
    }

    fn torrent_filter_other_aggregate_duplicates(
        &mut self,
        torrents: Vec<Torrent>,
        rss_id: i64,
    ) -> Result<Vec<Torrent>, crate::module::utils::BoxError> {
        let known = self
            .torrent
            .find_from_other_aggregate_rss(rss_id)
            .map_err(rss_storage_error)?
            .into_iter()
            .filter_map(|torrent| torrent.stable_identity())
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

    fn torrent_mark_downloaded(
        &mut self,
        torrent: &mut Torrent,
    ) -> Result<(), crate::module::rss::engine::BoxError> {
        TorrentDatabase::new(Arc::clone(&self.torrent)).mark_downloaded(torrent);
        Ok(())
    }

    fn torrent_schedule_retry(
        &mut self,
        torrent: &mut Torrent,
    ) -> Result<(), crate::module::rss::engine::BoxError> {
        TorrentDatabase::new(Arc::clone(&self.torrent))
            .schedule_retry(torrent, None)
            .map_err(rss_storage_error)?;
        Ok(())
    }

    fn torrent_add_all(
        &mut self,
        torrents: &[Torrent],
    ) -> Result<(), crate::module::rss::engine::BoxError> {
        let mut values = torrents.to_vec();
        TorrentDatabase::new(Arc::clone(&self.torrent))
            .add_all(&mut values)
            .map_err(rss_storage_error)?;
        Ok(())
    }

    fn bangumi_match_torrent(
        &mut self,
        torrent_name: &str,
    ) -> Result<Option<Bangumi>, crate::module::rss::engine::BoxError> {
        if self.bangumi_match_index.is_none() {
            self.bangumi_match_index = Some(BangumiMatchIndex::new(self.bangumi.all()));
        }
        Ok(self
            .bangumi_match_index
            .as_ref()
            .and_then(|index| index.match_torrent(torrent_name)))
    }

    fn bangumi_match_list(
        &mut self,
        torrents: &[Torrent],
        rss_url: &str,
    ) -> Result<Vec<Torrent>, crate::module::rss::engine::BoxError> {
        if self.bangumi_match_index.is_none() {
            self.bangumi_match_index = Some(BangumiMatchIndex::new(self.bangumi.all()));
        }
        let match_index = self
            .bangumi_match_index
            .as_ref()
            .expect("initialized above");
        Ok(self
            .bangumi
            .match_list_with_index(match_index, torrents.to_vec(), rss_url))
    }

    fn bangumi_add_all(
        &mut self,
        bangumi: &[Bangumi],
    ) -> Result<(), crate::module::rss::engine::BoxError> {
        self.bangumi
            .insert_all(bangumi.to_vec())
            .map_err(rss_storage_error)?;
        self.bangumi_match_index = None;
        Ok(())
    }

    fn downloaded_episode_upsert(
        &mut self,
        episode: DownloadedEpisode,
    ) -> Result<(), crate::module::rss::engine::BoxError> {
        DownloadedEpisodeDatabase::new(Arc::clone(&self.downloaded_episode))
            .upsert(episode)
            .map(|_| ())
            .map_err(|error| rss_storage_error(error))
    }
}

fn rss_storage_error(error: impl std::fmt::Display) -> crate::module::rss::engine::BoxError {
    Box::new(std::io::Error::other(error.to_string()))
}

impl crate::module::integration::ani_rss::AniRssRepository for AppRuntime {
    fn search_all(&self) -> Result<Vec<Bangumi>, crate::module::integration::ani_rss::BoxError> {
        Ok(self.all_bangumi())
    }

    fn latest_downloaded_episodes(
        &self,
    ) -> Result<HashMap<i64, f64>, crate::module::integration::ani_rss::BoxError> {
        self.downloaded_episode
            .latest_downloaded_episodes()
            .map_err(|error| {
                Box::new(std::io::Error::other(error.to_string()))
                    as crate::module::integration::ani_rss::BoxError
            })
    }
}

impl AppRuntime {
    pub fn refresh_rss(&self, rss_id: Option<i64>) -> RuntimeResult<()> {
        let Ok(_guard) = self.rss_refresh.try_lock() else {
            info!("[RSS] Refresh already running; skip overlapping scheduler cycle.");
            return Ok(());
        };
        self.refresh_rss_with_aggregate(rss_id, true, None)
    }

    pub(super) fn refresh_rss_with_stop(
        &self,
        rss_id: Option<i64>,
        stop: &StopSignal,
    ) -> RuntimeResult<()> {
        let Ok(_guard) = self.rss_refresh.try_lock() else {
            info!("[RSS] Refresh already running; skip overlapping scheduler cycle.");
            return Ok(());
        };
        self.refresh_rss_with_aggregate(rss_id, true, Some(stop))
    }

    fn enrich_missing_bangumi_metadata(
        &self,
        analyser: &RSSAnalyser<TitleParser, ConfiguredRssSource>,
    ) {
        let mut rows = self.bangumi.missing_metadata();
        let mut repaired = Vec::new();
        let now = Instant::now();
        let Ok(mut failures) = self.tmdb_metadata_failures.lock() else {
            warn!("[Parser] Cannot access TMDB metadata retry state.");
            return;
        };

        failures
            .retain(|_, failed_at| now.duration_since(*failed_at) < TMDB_METADATA_FAILURE_COOLDOWN);

        for bangumi in &mut rows {
            let key = metadata_retry_key(bangumi);
            if !metadata_retry_allowed(failures.get(&key).copied(), now) {
                continue;
            }

            let before = bangumi.clone();
            if let Err(error) = analyser.enrich_tmdb_metadata(bangumi, None) {
                failures.insert(key, now);
                warn!(
                    "[Parser] Cannot repair metadata for {} with TMDB: {error}",
                    bangumi.title_raw
                );
                continue;
            }

            if bangumi.official_title != before.official_title
                || bangumi.season != before.season
                || bangumi.year != before.year
                || bangumi.poster_link != before.poster_link
                || bangumi.poster_source_link != before.poster_source_link
            {
                failures.remove(&key);
                info!("[Parser] Repaired metadata for {}.", bangumi.title_raw);
                repaired.push(bangumi.clone());
            } else if bangumi.year.is_none()
                || bangumi.poster_link.as_deref().is_none_or(str::is_empty)
            {
                // A successful HTTP request can still produce no usable TMDB
                // candidate. Treat that as a temporary failure as well; the
                // parser already emitted the detailed "Cannot match" log.
                failures.insert(key, now);
            }
        }

        // Persist each repaired row directly. The RSS worker may already be
        // inside other repository transactions; using the repository's
        // single-row update avoids silently losing all repairs when a bulk
        // transaction cannot be opened.
        for bangumi in repaired {
            if !self.bangumi.replace(bangumi.clone()) {
                warn!(
                    "[Parser] Could not persist repaired metadata for {}.",
                    bangumi.title_raw
                );
            }
        }
    }

    /// API refreshes mirror Python `RSSEngine.refresh_rss` and do not run the
    /// scheduler-only aggregate analyser first.
    pub fn refresh_rss_api(&self, rss_id: Option<i64>) -> RuntimeResult<()> {
        let _guard = self
            .rss_refresh
            .lock()
            .map_err(|_| RuntimeError::Lock("rss refresh"))?;
        self.refresh_rss_with_aggregate(rss_id, false, None)
    }

    fn refresh_rss_with_aggregate(
        &self,
        rss_id: Option<i64>,
        analyse_aggregate: bool,
        stop: Option<&StopSignal>,
    ) -> RuntimeResult<()> {
        let source = self.rss_source()?;
        self.with_download_client(|client| {
            let repository = RuntimeRssRepository::new(self);
            let mut engine = RSSEngine::new(repository, source);
            let language = self
                .settings
                .read()
                .map_err(|_| RuntimeError::Lock("settings"))?
                .rss_parser
                .language
                .clone();
            let analyser = RSSAnalyser::new(self.title_parser()?, self.rss_source()?, language);

            // The Python scheduler first analyses aggregate RSS feeds to
            // discover new bangumi rules, then runs the downloader engine.
            // Omitting this phase makes adding an RSS appear to do nothing:
            // the engine has no matching bangumi yet and silently skips it.
            if analyse_aggregate {
                for rss in self.rss.aggregate().map_err(RuntimeError::storage)? {
                    if stop.is_some_and(StopSignal::is_set) {
                        return Ok(());
                    }
                    if let Err(error) = analyser.rss_to_data(&rss, &mut engine, true) {
                        warn!("[RSS] Aggregate {} failed: {error}", rss.url);
                    }
                }
            }
            // Unknown RSS providers (for example Nyaa) can create a valid
            // rule without poster/year metadata. Repair those existing rows
            // before matching the feed so the calendar cache also receives a
            // canonical TMDB season instead of a parser-provided alias.
            self.enrich_missing_bangumi_metadata(&analyser);
            engine
                .refresh_rss_with_cancel(client, rss_id, || stop.is_some_and(StopSignal::is_set))
                .runtime_error()
        })
    }

    #[cfg(test)]
    pub(super) fn eps_complete_cycle(&self) -> RuntimeResult<()> {
        self.eps_complete_cycle_inner(None)
    }

    pub(super) fn eps_complete_cycle_with_stop(&self, stop: &StopSignal) -> RuntimeResult<()> {
        self.eps_complete_cycle_inner(Some(stop))
    }

    fn eps_complete_cycle_inner(&self, stop: Option<&StopSignal>) -> RuntimeResult<()> {
        for mut bangumi in self.bangumi.not_complete() {
            if stop.is_some_and(StopSignal::is_set) {
                break;
            }
            // Full-season completion now uses the rule's existing RSS link;
            // the standalone provider-search feature is intentionally removed.
            match self.collect_bangumi(bangumi.clone()) {
                Ok(_) => {
                    bangumi.eps_collect = true;
                    if let Some(id) = bangumi.id {
                        let _ = self.bangumi.replace(Bangumi {
                            id: Some(id),
                            ..bangumi
                        });
                    }
                }
                Err(error) => {
                    warn!(
                        "[Collector] Full-season collection failed for {}: {}",
                        bangumi.official_title, error
                    );
                }
            }
        }

        Ok(())
    }

    pub fn analyse_rss(&self, rss: RSSItem) -> RuntimeResult<Bangumi> {
        let language = self
            .settings
            .read()
            .map_err(|_| RuntimeError::Lock("settings"))?
            .rss_parser
            .language
            .clone();
        let analyser = RSSAnalyser::new(self.title_parser()?, self.rss_source()?, language);

        analyser.link_to_data(&rss).map_err(|error| match error {
            RssAnalyserError::NotAcceptable { msg_en, msg_zh } => {
                RuntimeError::not_acceptable(msg_en, msg_zh)
            }
            error => RuntimeError::Message(error.to_string()),
        })
    }

    pub fn all_rss(&self) -> RuntimeResult<Vec<RSSItem>> {
        self.rss.all().map_err(RuntimeError::storage)
    }

    pub fn torrents_by_rss(&self, rss_id: i64) -> RuntimeResult<Vec<Torrent>> {
        self.torrent.find_by_rss_id(rss_id).runtime_error()
    }

    pub fn add_rss(&self, data: RSSItem) -> RuntimeResult<RuntimeMessage> {
        let name = match data.name.as_deref().filter(|value| !value.is_empty()) {
            Some(name) => Some(name.to_owned()),
            None => match self
                .request_url()
                .and_then(|content| content.get_rss_title(&data.url).runtime_error())
            {
                Ok(name) if !name.is_empty() => Some(name),
                _ => {
                    return Err(RuntimeError::not_acceptable(
                        "Failed to get RSS title.",
                        "无法获取 RSS 标题。",
                    ))
                }
            },
        };

        // The Python endpoint creates a fresh RSSItem and never trusts the
        // client-provided id or enabled value. This also prevents the legacy
        // web UI template (id=0, enabled=false) from creating an unusable RSS
        // row that the refresh worker will ignore.
        let data = RSSItem {
            id: None,
            name,
            enabled: true,
            aggregate_deduplicate: data.aggregate && data.aggregate_deduplicate,
            ..data
        };

        let _guard = self
            .rss_refresh
            .lock()
            .map_err(|_| RuntimeError::Lock("rss refresh"))?;
        if self
            .rss
            .insert_unique(data)
            .map_err(RuntimeError::storage)?
        {
            Ok(RuntimeMessage::new(
                "RSS added successfully.",
                "RSS 添加成功。",
            ))
        } else {
            Err(RuntimeError::not_acceptable(
                "RSS added failed.",
                "RSS 添加失败。",
            ))
        }
    }

    pub fn set_rss_enabled(&self, ids: &[i64], enabled: bool) -> RuntimeResult<RuntimeMessage> {
        let _guard = self
            .rss_refresh
            .lock()
            .map_err(|_| RuntimeError::Lock("rss refresh"))?;
        let ids = self.validate_rss_ids(ids)?;
        for id in ids {
            if !self
                .rss
                .set_enabled(id, enabled)
                .map_err(RuntimeError::storage)?
            {
                return Err(RuntimeError::not_acceptable(
                    format!("Can't find RSS with id {id}"),
                    format!("无法找到 id {id} 的 RSS"),
                ));
            }
        }

        if enabled {
            Ok(RuntimeMessage::new(
                "Enable RSS successfully.",
                "启用 RSS 成功。",
            ))
        } else {
            Ok(RuntimeMessage::new(
                "Disable RSS successfully.",
                "禁用 RSS 成功。",
            ))
        }
    }

    pub fn set_rss_enabled_one(&self, id: i64, enabled: bool) -> RuntimeResult<bool> {
        let _guard = self
            .rss_refresh
            .lock()
            .map_err(|_| RuntimeError::Lock("rss refresh"))?;
        self.rss
            .set_enabled(id, enabled)
            .map_err(RuntimeError::storage)
    }

    pub fn delete_rss(&self, id: i64) -> RuntimeResult<bool> {
        let _guard = self
            .rss_refresh
            .lock()
            .map_err(|_| RuntimeError::Lock("rss refresh"))?;
        self.delete_rss_inner(id)
    }

    pub fn delete_rss_list(&self, ids: &[i64]) -> RuntimeResult<RuntimeMessage> {
        let _guard = self
            .rss_refresh
            .lock()
            .map_err(|_| RuntimeError::Lock("rss refresh"))?;
        let ids = self.validate_rss_ids(ids)?;
        for id in ids {
            let deleted = self.delete_rss_inner(id)?;
            if !deleted {
                return Err(RuntimeError::not_acceptable(
                    format!("Can't find RSS with id {id}"),
                    format!("无法找到 id {id} 的 RSS"),
                ));
            }
        }

        Ok(RuntimeMessage::new(
            "Delete RSS successfully.",
            "删除 RSS 成功。",
        ))
    }

    fn delete_rss_inner(&self, id: i64) -> RuntimeResult<bool> {
        if let Some(database) = self.database.as_ref() {
            return database
                .delete_rss_and_detach_torrents(id)
                .map_err(RuntimeError::storage);
        }

        self.torrent.detach_rss(id).map_err(RuntimeError::storage)?;
        self.rss.delete(id).map_err(RuntimeError::storage)
    }

    pub fn update_rss(
        &self,
        id: i64,
        data: crate::module::models::rss::RSSUpdate,
    ) -> RuntimeResult<bool> {
        let _guard = self
            .rss_refresh
            .lock()
            .map_err(|_| RuntimeError::Lock("rss refresh"))?;
        self.rss.update(id, data).map_err(RuntimeError::storage)
    }

    fn validate_rss_ids(&self, ids: &[i64]) -> RuntimeResult<Vec<i64>> {
        if ids.is_empty() {
            return Err(RuntimeError::not_acceptable(
                "No RSS id provided",
                "没有提供 RSS id",
            ));
        }

        let ids = unique_ids(ids);
        for id in &ids {
            if self
                .rss
                .by_id(*id)
                .map_err(RuntimeError::storage)?
                .is_none()
            {
                return Err(RuntimeError::not_acceptable(
                    format!("Can't find RSS with id {id}"),
                    format!("无法找到 id {id} 的 RSS"),
                ));
            }
        }

        Ok(ids)
    }
}

fn unique_ids(ids: &[i64]) -> Vec<i64> {
    let mut seen = HashSet::new();
    ids.iter().copied().filter(|id| seen.insert(*id)).collect()
}

fn metadata_retry_allowed(failed_at: Option<Instant>, now: Instant) -> bool {
    failed_at
        .is_none_or(|failed_at| now.duration_since(failed_at) >= TMDB_METADATA_FAILURE_COOLDOWN)
}

fn metadata_retry_key(bangumi: &Bangumi) -> String {
    bangumi
        .id
        .map(|id| format!("id:{id}"))
        .unwrap_or_else(|| format!("title:{}", bangumi.title_raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_retry_cooldown_blocks_recent_failures() {
        let now = Instant::now();

        assert!(!metadata_retry_allowed(Some(now), now));
        assert!(metadata_retry_allowed(
            Some(now - TMDB_METADATA_FAILURE_COOLDOWN),
            now
        ));
        assert!(metadata_retry_allowed(None, now));
    }
}
