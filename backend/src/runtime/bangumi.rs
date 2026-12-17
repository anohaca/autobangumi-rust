use std::collections::HashSet;
use std::sync::Arc;

use log::{info, warn};
use serde_json::Value;

use crate::module::database::downloaded_episode::DownloadedEpisodeDatabase;
use crate::module::database::torrent::TorrentDatabase;
use crate::module::downloader::download_client::TorrentPathPolicy;
use crate::module::models::bangumi::{Bangumi, BangumiUpdate};
use crate::module::models::rss::RSSItem;
use crate::module::models::torrent::DownloadedEpisode;
use crate::module::notification::{NotificationPoster, PosterRepository};
use crate::module::rss::engine::RSSEngine;

use super::error::RuntimeResultExt;
use super::rss::RuntimeRssRepository;
use super::{AppRuntime, RuntimeError, RuntimeMessage, RuntimeResult};

impl PosterRepository for AppRuntime {
    fn match_posters(
        &self,
        official_title: &str,
    ) -> Result<NotificationPoster, crate::module::notification::plugin::BoxError> {
        let (local_path, source_url) = self.bangumi.match_posters(official_title);
        Ok(NotificationPoster {
            local_path: nonempty(local_path),
            source_url: nonempty(source_url),
        })
    }
}

fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

impl AppRuntime {
    pub fn all_bangumi(&self) -> Vec<Bangumi> {
        // The Python `search_all()` endpoint includes disabled rules so the
        // UI can display and re-enable them. Filtering them here made a
        // disabled bangumi disappear permanently from the management screen.
        self.bangumi.all()
    }

    pub fn bangumi_by_id(&self, id: i64) -> Option<Bangumi> {
        self.bangumi.by_id(id)
    }

    pub fn update_bangumi(
        &self,
        id: i64,
        mut data: BangumiUpdate,
    ) -> RuntimeResult<RuntimeMessage> {
        let Some(old_data) = self.bangumi.by_id(id) else {
            return Err(RuntimeError::not_acceptable(
                format!("Can't find data with {id}"),
                format!("无法找到 id {id} 的数据"),
            ));
        };

        // The Python manager moves torrents from the old rule directory before
        // persisting the new generated path. Do the same through qBittorrent;
        // merely patching the database leaves existing downloads in the old
        // directory and breaks later local scanning/renaming.
        self.with_download_client(|client| {
            let hashes = client
                // Python `__match_torrents_list` keeps the downloader's
                // default category (`Bangumi`) but disables the status filter.
                .get_torrent_info(Some("Bangumi"), None, None)
                .runtime_error()?
                .into_iter()
                .filter(|torrent| {
                    old_data.save_path.as_deref().is_some_and(|save_path| {
                        torrent
                            .get("save_path")
                            .and_then(Value::as_str)
                            .is_some_and(|path| path == save_path)
                    })
                })
                .filter_map(|torrent| {
                    torrent
                        .get("hash")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .collect::<Vec<_>>();

            let mut path_data = old_data.clone();
            path_data.official_title = data.official_title.clone();
            path_data.year = data.year.clone();
            path_data.season = data.season;
            let path = self
                .path_policy()
                .gen_save_path(&path_data, client.download_path());
            if !hashes.is_empty() {
                client
                    .move_torrent(&hashes.join("|"), &path)
                    .runtime_error()?;
            }
            data.save_path = Some(path);
            Ok::<(), RuntimeError>(())
        })?;

        if self.bangumi.patch(id, data.clone()) {
            self.clear_renamed_torrents()?;
            Ok(RuntimeMessage::new(
                format!("Update rule for {}", data.official_title),
                format!("更新 {} 规则", data.official_title),
            ))
        } else {
            Err(RuntimeError::not_acceptable(
                format!("Can't find data with {id}"),
                format!("无法找到 id {id} 的数据"),
            ))
        }
    }

    pub fn delete_bangumi_with_file(
        &self,
        id: i64,
        delete_files: bool,
    ) -> RuntimeResult<RuntimeMessage> {
        let _guard = self
            .bangumi_mutation
            .lock()
            .map_err(|_| RuntimeError::Lock("bangumi mutation"))?;
        self.delete_bangumi_with_file_inner(id, delete_files)
    }

    fn delete_bangumi_with_file_inner(
        &self,
        id: i64,
        delete_files: bool,
    ) -> RuntimeResult<RuntimeMessage> {
        let Some(data) = self.bangumi.by_id(id) else {
            return Err(RuntimeError::not_acceptable(
                format!("Can't find id {id}"),
                format!("无法找到 id {id}"),
            ));
        };

        // Remove downloader-side files first. If the downloader is
        // unavailable, keep the local rule and its history intact so the
        // caller can retry instead of losing the database record.
        let torrent_message = if delete_files {
            Some(self.remove_bangumi_torrents(&data)?)
        } else {
            None
        };
        let deleted = if let Some(database) = self.database.as_ref() {
            database
                .delete_bangumi_and_episodes(id)
                .map_err(RuntimeError::storage)?
        } else {
            self.torrent.detach_bangumi(id).runtime_error()?;
            self.downloaded_episode
                .downloaded_episode_delete_bangumi(id)
                .runtime_error()?;
            self.bangumi.delete(id)
        };

        if deleted {
            let torrent_suffix_en = torrent_message
                .map(|deleted| {
                    if deleted {
                        format!("Delete rule and torrents for {}", data.official_title)
                    } else {
                        format!("Can't find torrents for {}", data.official_title)
                    }
                })
                .unwrap_or_default();
            let torrent_suffix_zh = torrent_message
                .map(|deleted| {
                    if deleted {
                        format!("删除 {} 规则和种子", data.official_title)
                    } else {
                        format!("无法找到 {} 的种子", data.official_title)
                    }
                })
                .unwrap_or_default();
            Ok(RuntimeMessage::new(
                format!(
                    "Delete rule for {}. {}",
                    data.official_title, torrent_suffix_en
                ),
                format!("删除 {} 规则。{}", data.official_title, torrent_suffix_zh),
            ))
        } else {
            Err(RuntimeError::not_acceptable(
                format!("Can't find id {id}"),
                format!("无法找到 id {id}"),
            ))
        }
    }

    pub fn delete_bangumi_list_with_file(
        &self,
        ids: &[i64],
        delete_files: bool,
    ) -> RuntimeResult<RuntimeMessage> {
        let _guard = self
            .bangumi_mutation
            .lock()
            .map_err(|_| RuntimeError::Lock("bangumi mutation"))?;
        let ids = self.validate_bangumi_ids(ids)?;
        let mut response = None;
        for id in ids {
            response = Some(self.delete_bangumi_with_file_inner(id, delete_files)?);
        }
        response.ok_or_else(|| {
            RuntimeError::not_acceptable("No bangumi id provided", "没有提供番剧 id")
        })
    }

    pub fn set_bangumi_deleted(&self, id: i64, deleted: bool) -> RuntimeResult<RuntimeMessage> {
        self.set_bangumi_deleted_with_file(id, deleted, false)
    }

    pub fn set_bangumi_deleted_with_file(
        &self,
        id: i64,
        deleted: bool,
        delete_files: bool,
    ) -> RuntimeResult<RuntimeMessage> {
        let _guard = self
            .bangumi_mutation
            .lock()
            .map_err(|_| RuntimeError::Lock("bangumi mutation"))?;
        self.set_bangumi_deleted_with_file_inner(id, deleted, delete_files)
    }

    fn set_bangumi_deleted_with_file_inner(
        &self,
        id: i64,
        deleted: bool,
        delete_files: bool,
    ) -> RuntimeResult<RuntimeMessage> {
        let Some(mut data) = self.bangumi.by_id(id) else {
            return Err(RuntimeError::not_acceptable(
                format!("Can't find id {id}"),
                format!("无法找到 id {id} 的数据"),
            ));
        };

        data.deleted = deleted;
        if !self.bangumi.replace(data.clone()) {
            return Err(RuntimeError::not_acceptable(
                "Update rule failed.",
                "更新规则失败。",
            ));
        }

        if delete_files {
            return match self.remove_bangumi_torrents(&data) {
                Ok(true) => Ok(RuntimeMessage::new(
                    format!("Delete rule and torrents for {}", data.official_title),
                    format!("删除 {} 规则和种子", data.official_title),
                )),
                Ok(false) => Err(RuntimeError::not_acceptable(
                    format!("Can't find torrents for {}", data.official_title),
                    format!("无法找到 {} 的种子", data.official_title),
                )),
                Err(error) => Err(error),
            };
        }

        if deleted {
            Ok(RuntimeMessage::new(
                format!("Disable rule for {}", data.official_title),
                format!("禁用 {} 规则", data.official_title),
            ))
        } else {
            Ok(RuntimeMessage::new(
                format!("Enable rule for {}", data.official_title),
                format!("启用 {} 规则", data.official_title),
            ))
        }
    }

    pub fn set_bangumi_deleted_list_with_file(
        &self,
        ids: &[i64],
        deleted: bool,
        delete_files: bool,
    ) -> RuntimeResult<RuntimeMessage> {
        let _guard = self
            .bangumi_mutation
            .lock()
            .map_err(|_| RuntimeError::Lock("bangumi mutation"))?;
        let ids = self.validate_bangumi_ids(ids)?;
        let mut response = None;
        for id in ids {
            response = Some(self.set_bangumi_deleted_with_file_inner(id, deleted, delete_files)?);
        }
        response.ok_or_else(|| {
            RuntimeError::not_acceptable("No bangumi id provided", "没有提供番剧 id")
        })
    }

    fn validate_bangumi_ids(&self, ids: &[i64]) -> RuntimeResult<Vec<i64>> {
        if ids.is_empty() {
            return Err(RuntimeError::not_acceptable(
                "No bangumi id provided",
                "没有提供番剧 id",
            ));
        }

        let mut seen = HashSet::new();
        let ids = ids
            .iter()
            .copied()
            .filter(|id| seen.insert(*id))
            .collect::<Vec<_>>();
        for id in &ids {
            if self.bangumi.by_id(*id).is_none() {
                return Err(RuntimeError::not_acceptable(
                    format!("Can't find id {id}"),
                    format!("无法找到 id {id} 的数据"),
                ));
            }
        }
        Ok(ids)
    }

    pub fn reset_bangumi(&self) -> RuntimeResult<()> {
        if let Some(database) = self.database.as_ref() {
            database
                .reset_bangumi_and_episodes()
                .map_err(RuntimeError::storage)?;
        } else {
            self.torrent.detach_all_bangumi().runtime_error()?;
            self.downloaded_episode
                .downloaded_episode_delete_all()
                .runtime_error()?;
            self.bangumi.delete_all();
        }
        Ok(())
    }

    fn remove_bangumi_torrents(&self, bangumi: &Bangumi) -> RuntimeResult<bool> {
        self.with_download_client(|client| {
            let Some(save_path) = bangumi.save_path.as_deref() else {
                return Ok(false);
            };
            let torrents = client
                // Python `__match_torrents_list` keeps the downloader's
                // default category (`Bangumi`) but disables the status filter.
                .get_torrent_info(Some("Bangumi"), None, None)
                .runtime_error()?;
            let hashes = torrents
                .into_iter()
                .filter(|torrent| {
                    torrent
                        .get("save_path")
                        .and_then(Value::as_str)
                        .is_some_and(|path| path == save_path)
                })
                .filter_map(|torrent| {
                    torrent
                        .get("hash")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .collect::<Vec<_>>();
            if hashes.is_empty() {
                return Ok(false);
            }
            client.delete_torrent(&hashes.join("|")).runtime_error()?;
            Ok(true)
        })
    }

    pub fn collect_bangumi(&self, bangumi: Bangumi) -> RuntimeResult<RuntimeMessage> {
        let link = bangumi.rss_link.clone();
        self.collect_bangumi_with_link(bangumi, &link)
    }

    fn collect_bangumi_with_link(
        &self,
        mut bangumi: Bangumi,
        link: &str,
    ) -> RuntimeResult<RuntimeMessage> {
        let title = bangumi.official_title.clone();
        let season = bangumi.season;
        self.with_download_client(|client| {
            let source = self.request_url()?;
            let filter = bangumi.filter.replace(',', "|");
            let mut torrents = source
                .get_torrents(link, Some(&filter), None, 3)
                .runtime_error()?;
            if torrents.is_empty() {
                return Err(RuntimeError::not_acceptable(
                    format!("Collection of {title} Season {season} failed."),
                    format!("收集 {title} 第 {season} 季失败, 种子已经添加。"),
                ));
            }

            let added = client
                .add_torrent(torrents.as_slice(), &mut bangumi)
                .runtime_error()?;
            if !added {
                let existing_in_downloader = bangumi.save_path.as_deref().is_some_and(|save_path| {
                    client
                        .get_torrent_info(Some("Bangumi"), None, None)
                        .ok()
                        .is_some_and(|items| downloader_has_save_path(&items, save_path))
                });
                if !existing_in_downloader {
                    return Err(RuntimeError::not_acceptable(
                        format!("Collection of {title} Season {season} failed."),
                        format!("收集 {title} 第 {season} 季失败。"),
                    ));
                }
                // qB already having the collection is a reconciliation case:
                // ensure the local rows are complete even if a previous run
                // failed after the downloader side effect succeeded.
                warn!(
                    "Collection already exists in downloader; reconciling local state for {} Season {}.",
                    title, season
                );
            }

            let bangumi_id = match bangumi.id {
                Some(id) => id,
                None => {
                    bangumi.eps_collect = true;
                    // A previous partial collection may already have inserted
                    // the rule before later persistence failed. Treat that as
                    // a reconciliation case rather than a fatal duplicate.
                    let _ = self.bangumi.insert_unique(bangumi.clone());
                    bangumi = self
                        .bangumi
                        .all()
                        .into_iter()
                        .find(|item| {
                            item.official_title == bangumi.official_title
                                && item.rss_link == bangumi.rss_link
                        })
                        .ok_or_else(|| RuntimeError::storage("failed to persist bangumi collection"))?;
                    bangumi
                        .id
                        .ok_or_else(|| RuntimeError::storage("failed to persist bangumi id"))?
                }
            };

            for torrent in &mut torrents {
                torrent.bangumi_id = Some(bangumi_id);
                torrent.downloaded = true;
            }
            bangumi.eps_collect = true;
            if bangumi.id.is_some() && !self.bangumi.replace(bangumi.clone()) {
                return Err(RuntimeError::storage(
                    "failed to persist bangumi collection",
                ));
            }
            TorrentDatabase::new(Arc::clone(&self.torrent))
                .add_all(&mut torrents)
                .runtime_error()?;

            let episodes = DownloadedEpisodeDatabase::new(Arc::clone(&self.downloaded_episode));
            for torrent in &torrents {
                if let Ok(parsed) =
                    crate::module::parser::analyser::raw_parser::raw_parser(&torrent.name)
                {
                    episodes
                        .upsert(DownloadedEpisode {
                            id: None,
                            bangumi_id,
                            season: bangumi.season,
                            episode: parsed.episode as f64,
                            name: torrent.name.clone(),
                            torrent_hash: None,
                            size: 0,
                            completed_at: 0,
                        })
                        .runtime_error()?;
                }
            }

            info!("Collections of {} Season {} completed.", title, season);
            Ok(RuntimeMessage::new(
                format!("Collections of {title} Season {season} completed."),
                format!("收集 {title} 第 {season} 季完成。"),
            ))
        })
    }

    pub fn subscribe_bangumi(
        &self,
        mut bangumi: Bangumi,
        parser: Option<&str>,
    ) -> RuntimeResult<RuntimeMessage> {
        bangumi.added = true;
        bangumi.eps_collect = true;

        let rss_result = self.add_rss(RSSItem {
            id: None,
            name: Some(bangumi.official_title.clone()),
            url: bangumi.rss_link.clone(),
            aggregate: false,
            aggregate_deduplicate: false,
            parser: parser.unwrap_or("mikan").to_owned(),
            enabled: true,
        });
        if let Err(error) = rss_result {
            if !matches!(
                error,
                RuntimeError::Business {
                    status_code: 406,
                    ..
                }
            ) {
                return Err(error);
            }
        }

        if let Some(id) = bangumi.id {
            if let Some(existing) = self.bangumi.by_id(id) {
                bangumi.id = Some(id);
                bangumi.save_path = existing.save_path;
                if !self.bangumi.replace(bangumi.clone()) {
                    return Err(RuntimeError::storage(
                        "failed to persist bangumi subscription",
                    ));
                }
            } else {
                if !self.bangumi.insert_unique(bangumi.clone()) {
                    return Err(RuntimeError::storage(
                        "failed to persist bangumi subscription",
                    ));
                }
            }
        } else {
            if !self.bangumi.insert_unique(bangumi.clone()) {
                return Err(RuntimeError::storage(
                    "failed to persist bangumi subscription",
                ));
            }
        }

        let stored = self
            .bangumi
            .all()
            .into_iter()
            .find(|item| {
                item.official_title == bangumi.official_title && item.rss_link == bangumi.rss_link
            })
            .ok_or_else(|| "failed to persist bangumi subscription".to_owned())?;

        self.download_bangumi_for_subscription(stored)
    }

    fn download_bangumi_for_subscription(
        &self,
        mut bangumi: Bangumi,
    ) -> RuntimeResult<RuntimeMessage> {
        let source = self.request_url()?;
        self.with_download_client(|client| {
            let repository = RuntimeRssRepository::new(self);
            let mut engine = RSSEngine::new(repository, source);
            let response = engine
                .download_bangumi(client, &mut bangumi)
                .runtime_error()?;
            if response.status {
                Ok(RuntimeMessage::new(response.msg_en, response.msg_zh))
            } else {
                Err(RuntimeError::business(
                    u16::try_from(response.status_code).unwrap_or(500),
                    response.msg_en,
                    response.msg_zh,
                ))
            }
        })
    }

    pub fn refresh_posters(&self, bangumi_id: Option<i64>) -> RuntimeResult<RuntimeMessage> {
        let parser = self.title_parser()?;

        if let Some(id) = bangumi_id {
            let Some(mut bangumi) = self.bangumi.by_id(id) else {
                return Err(RuntimeError::not_acceptable(
                    "Cannot find bangumi.",
                    "无法找到番剧。",
                ));
            };
            parser.tmdb_poster_parser(&mut bangumi).runtime_error()?;
            if !self.bangumi.replace(bangumi) {
                return Err(RuntimeError::storage("failed to persist refreshed poster"));
            }
        } else {
            let mut rows = self.bangumi.all();
            for bangumi in &mut rows {
                if bangumi
                    .poster_link
                    .as_deref()
                    .unwrap_or_default()
                    .is_empty()
                {
                    parser.tmdb_poster_parser(bangumi).runtime_error()?;
                }
            }
            self.bangumi.replace_all(rows).runtime_error()?;
        }

        Ok(RuntimeMessage::new(
            "Refresh poster link successfully.",
            "刷新海报链接成功。",
        ))
    }
}

fn downloader_has_save_path(items: &[Value], save_path: &str) -> bool {
    items
        .iter()
        .any(|item| item.get("save_path").and_then(Value::as_str) == Some(save_path))
}

#[cfg(test)]
mod tests {
    use super::downloader_has_save_path;
    use serde_json::json;

    #[test]
    fn collection_reconciliation_requires_matching_downloader_path() {
        let items = vec![
            json!({"save_path": "/downloads/Other"}),
            json!({"save_path": "/downloads/Anime"}),
        ];
        assert!(downloader_has_save_path(&items, "/downloads/Anime"));
        assert!(!downloader_has_save_path(&items, "/downloads/Missing"));
    }
}
