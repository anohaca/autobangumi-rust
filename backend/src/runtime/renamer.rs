use std::collections::HashMap;
use std::sync::Arc;

use log::{info, warn};
use serde_json::Value;

use crate::module::models::bangumi::Notification;
use crate::module::network::request_url::proxy_config_from_settings;
use crate::module::notification::PostNotification;
use crate::module::parser::analyser::torrent_parser::ParsedTorrentFile;
use crate::module::parser::title_parser::TitleParser;
use crate::module::utils::path::{file_depth, path_to_bangumi};

use super::error::RuntimeResultExt;
use super::workers::StopSignal;
use super::{episode_number_as_f64, AppRuntime, RuntimeError, RuntimeResult};

impl AppRuntime {
    pub(super) fn clear_renamed_torrents(&self) -> RuntimeResult<()> {
        self.renamed_torrents
            .lock()
            .map_err(|_| RuntimeError::Lock("renamed torrent cache"))?
            .clear();
        Ok(())
    }

    pub(super) fn rename_cycle_with_stop(&self, stop: &StopSignal) -> RuntimeResult<()> {
        let settings = self
            .settings
            .read()
            .map_err(|_| RuntimeError::Lock("settings"))?;
        let rename_method = settings.bangumi_manage.rename_method.clone();
        let remove_bad_torrent = settings.bangumi_manage.remove_bad_torrent;
        let notification_enabled = settings.notification.enable;
        let notification_config = settings.notification.clone();
        let proxy_config = settings.proxy.clone();
        drop(settings);
        let mut notifications = Vec::new();
        let bangumi_by_save_path = self
            .bangumi
            .all()
            .into_iter()
            .filter_map(|item| {
                item.save_path
                    .filter(|path| !path.is_empty())
                    .map(|path| (path, item.official_title))
            })
            .collect::<HashMap<_, _>>();
        let already_renamed = self
            .renamed_torrents
            .lock()
            .map_err(|_| RuntimeError::Lock("renamed torrent cache"))?
            .clone();
        let mut newly_renamed = Vec::new();

        self.with_download_client(|client| {
            let torrents = client
                // Match Python `Renamer.get_torrent_info()` defaults:
                // only completed torrents in the Bangumi category.
                .get_torrent_info(Some("Bangumi"), Some("completed"), None)
                .runtime_error()?;
            for torrent in torrents {
                if stop.is_set() {
                    break;
                }
                let name = torrent
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let hash = torrent
                    .get("hash")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !hash.is_empty() && already_renamed.contains(hash) {
                    continue;
                }
                let mut processed = true;
                let save_path = torrent
                    .get("save_path")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let (derived_name, derived_season) =
                    path_to_bangumi(save_path, client.download_path());
                let bangumi_name = if derived_name.is_empty() {
                    bangumi_by_save_path
                        .get(save_path)
                        .cloned()
                        .unwrap_or_else(|| TitleParser::torrent_title_parser(name))
                } else {
                    derived_name
                };

                let files = client.get_torrent_files(hash).runtime_error()?;
                let (media_paths, subtitle_paths) = files
                    .iter()
                    .filter_map(|file| file.get("name").and_then(Value::as_str))
                    .fold(
                        (Vec::new(), Vec::new()),
                        |(mut media, mut subtitles), path| {
                            let lower = path.to_ascii_lowercase();
                            if lower.ends_with(".mkv") || lower.ends_with(".mp4") {
                                media.push(path.to_owned());
                            } else if lower.ends_with(".ass") || lower.ends_with(".srt") {
                                subtitles.push(path.to_owned());
                            }
                            (media, subtitles)
                        },
                    );
                let is_collection = media_paths.len() > 1;

                if media_paths.is_empty() {
                    warn!("[Renamer] {} has no media file", name);
                } else if media_paths.len() == 1 {
                    let path = &media_paths[0];
                    let parsed = TitleParser::torrent_parser(
                        path,
                        Some(name),
                        Some(derived_season),
                        "media",
                    );
                    if let Some(ParsedTorrentFile::Media(file)) = parsed {
                        if let Some(episode) = file.episode.map(episode_number_as_f64) {
                            let new_path = target_rename_path(
                                &rename_method,
                                path,
                                &file.title,
                                &bangumi_name,
                                file.season,
                                episode,
                                &file.suffix,
                                None,
                                false,
                            );
                            if new_path != *path {
                                let renamed = client
                                    .rename_torrent_file(hash, path, &new_path)
                                    .runtime_error()?;
                                if !renamed {
                                    processed = false;
                                }
                                if renamed && notification_enabled {
                                    notifications.push(Notification::new(
                                        bangumi_name.clone(),
                                        file.season,
                                        episode as i64,
                                        None,
                                    ));
                                }
                            }
                        }
                    } else {
                        warn!("[Renamer] {} parse failed", path);
                        if remove_bad_torrent {
                            client.delete_torrent(hash).runtime_error()?;
                        }
                    }
                } else {
                    info!("[Renamer] Start rename collection");
                    for path in &media_paths {
                        if stop.is_set() {
                            processed = false;
                            break;
                        }
                        if file_depth(path) > 2 {
                            continue;
                        }
                        let Some(ParsedTorrentFile::Media(file)) =
                            TitleParser::torrent_parser(path, None, Some(derived_season), "media")
                        else {
                            continue;
                        };
                        let Some(episode) = file.episode.map(episode_number_as_f64) else {
                            continue;
                        };
                        let new_path = target_rename_path(
                            &rename_method,
                            path,
                            &file.title,
                            &bangumi_name,
                            file.season,
                            episode,
                            &file.suffix,
                            None,
                            false,
                        );
                        if new_path == *path {
                            continue;
                        }
                        if !client
                            .rename_torrent_file(hash, path, &new_path)
                            .runtime_error()?
                        {
                            processed = false;
                            warn!("[Renamer] {} rename failed", path);
                            if remove_bad_torrent {
                                client.delete_torrent(hash).runtime_error()?;
                                break;
                            }
                        }
                    }
                }

                // Subtitle files are handled for both single files and
                // collections, independently of media-file parse failures.
                for path in subtitle_paths {
                    if stop.is_set() {
                        processed = false;
                        break;
                    }
                    let Some(ParsedTorrentFile::Subtitle(file)) = TitleParser::torrent_parser(
                        &path,
                        Some(name),
                        Some(derived_season),
                        "subtitle",
                    ) else {
                        continue;
                    };
                    let Some(episode) = file.episode.map(episode_number_as_f64) else {
                        continue;
                    };
                    let new_path = target_rename_path(
                        &rename_method,
                        &path,
                        &file.title,
                        &bangumi_name,
                        file.season,
                        episode,
                        &file.suffix,
                        Some(&file.language),
                        true,
                    );
                    if new_path != path
                        && !client
                            .rename_torrent_file(hash, &path, &new_path)
                            .runtime_error()?
                    {
                        processed = false;
                        warn!("[Renamer] {} rename failed", path);
                    }
                }

                if collection_ready_for_finalize(is_collection, processed) {
                    client
                        .set_category(
                            hash,
                            crate::module::downloader::download_client::COLLECTION_CATEGORY,
                        )
                        .runtime_error()?;
                }

                if processed && !hash.is_empty() {
                    newly_renamed.push(hash.to_owned());
                }
            }
            Ok(())
        })?;

        if !newly_renamed.is_empty() {
            self.renamed_torrents
                .lock()
                .map_err(|_| RuntimeError::Lock("renamed torrent cache"))?
                .extend(newly_renamed);
        }

        if notification_enabled && !notifications.is_empty() {
            let proxy = proxy_config_from_settings(&proxy_config).map_err(RuntimeError::network)?;
            let mut notifier =
                PostNotification::new(&notification_config, proxy, Arc::new(self.clone()))
                    .runtime_error()?;
            notifier.enter().runtime_error()?;
            for notification in &mut notifications {
                if stop.is_set() {
                    break;
                }
                notifier.send_msg(notification).runtime_error()?;
                // Match the Python rename worker: notification providers receive
                // at most one message every two seconds.
                if stop.wait(2) {
                    break;
                }
            }
            notifier.exit().runtime_error()?;
        }

        Ok(())
    }
}

fn collection_ready_for_finalize(is_collection: bool, processed: bool) -> bool {
    is_collection && processed
}

#[allow(clippy::too_many_arguments)]
fn target_rename_path(
    rename_method: &str,
    original_path: &str,
    title: &str,
    bangumi_title: &str,
    season: i64,
    episode: f64,
    suffix: &str,
    language: Option<&str>,
    subtitle: bool,
) -> String {
    let method = if subtitle {
        format!("subtitle_{rename_method}")
    } else {
        rename_method.to_owned()
    };

    if matches!(rename_method, "pn" | "advance") {
        renamed_path(
            &method,
            title,
            bangumi_title,
            season,
            episode,
            suffix,
            language,
            subtitle,
        )
    } else {
        unchanged_rename_path(&method, original_path)
    }
}

fn unchanged_rename_path(method: &str, path: &str) -> String {
    match method {
        "none" | "subtitle_none" => {}
        "normal" | "subtitle_normal" => {
            log::warn!("[Renamer] Normal rename method is deprecated.");
        }
        _ => {
            log::error!("[Renamer] Unknown rename method: {method}");
        }
    }
    path.to_owned()
}

#[allow(clippy::too_many_arguments)]
fn renamed_path(
    method: &str,
    title: &str,
    bangumi_title: &str,
    season: i64,
    episode: f64,
    suffix: &str,
    language: Option<&str>,
    subtitle: bool,
) -> String {
    if method == "none" || (subtitle && method == "subtitle_none") {
        return title.to_owned();
    }

    if method == "normal" || (subtitle && method == "subtitle_normal") {
        log::warn!("[Renamer] Normal rename method is deprecated.");
        return title.to_owned();
    }

    let prefix = if subtitle {
        method.strip_prefix("subtitle_").unwrap_or(method)
    } else {
        method
    };
    let name = match prefix {
        "pn" => title,
        "advance" => bangumi_title,
        _ => {
            log::error!("[Renamer] Unknown rename method: {method}");
            return title.to_owned();
        }
    };
    let episode = format_episode_number(episode);
    if subtitle {
        format!(
            "{name} S{season:02}E{episode}.{}{}",
            language.unwrap_or_default(),
            suffix
        )
    } else {
        format!("{name} S{season:02}E{episode}{suffix}")
    }
}

fn format_episode_number(value: f64) -> String {
    let raw = if value.fract() == 0.0 {
        (value as i64).to_string()
    } else {
        value.to_string()
    };
    if value < 10.0 {
        format!("0{raw}")
    } else {
        raw
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_is_finalized_only_after_all_rename_operations_succeed() {
        assert!(!collection_ready_for_finalize(true, false));
        assert!(!collection_ready_for_finalize(false, true));
        assert!(collection_ready_for_finalize(true, true));
    }

    #[test]
    fn rename_path_helpers_match_existing_semantics() {
        assert_eq!(unchanged_rename_path("none", "old.mkv"), "old.mkv");
        assert_eq!(unchanged_rename_path("normal", "old.mkv"), "old.mkv");
        assert_eq!(unchanged_rename_path("unknown", "old.mkv"), "old.mkv");
        assert_eq!(format_episode_number(1.0), "01");
        assert_eq!(format_episode_number(12.0), "12");
        assert_eq!(format_episode_number(1.5), "01.5");

        assert_eq!(
            renamed_path("none", "old.mkv", "Bangumi", 1, 2.0, ".mkv", None, false),
            "old.mkv"
        );
        assert_eq!(
            renamed_path("normal", "old.mkv", "Bangumi", 1, 2.0, ".mkv", None, false),
            "old.mkv"
        );
        assert_eq!(
            renamed_path("pn", "Anime", "Bangumi", 1, 2.0, ".mkv", None, false),
            "Anime S01E02.mkv"
        );
        assert_eq!(
            renamed_path("advance", "Anime", "Bangumi", 1, 2.5, ".mkv", None, false),
            "Bangumi S01E02.5.mkv"
        );
        assert_eq!(
            renamed_path(
                "subtitle_pn",
                "Anime",
                "Bangumi",
                1,
                2.0,
                ".ass",
                Some("zh"),
                true,
            ),
            "Anime S01E02.zh.ass"
        );
        assert_eq!(
            renamed_path(
                "subtitle_advance",
                "Anime",
                "Bangumi",
                1,
                2.0,
                ".ass",
                None,
                true,
            ),
            "Bangumi S01E02..ass"
        );
        assert_eq!(
            renamed_path("unknown", "old.mkv", "Bangumi", 1, 2.0, ".mkv", None, false),
            "old.mkv"
        );
    }
}
