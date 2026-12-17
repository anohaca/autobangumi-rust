use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::module::database::downloaded_episode::DownloadedEpisodeDatabase;
use crate::module::downloader::download_client::TorrentPathPolicy;
use crate::module::models::torrent::DownloadedEpisode;
use crate::module::parser::analyser::torrent_parser::ParsedTorrentFile;
use crate::module::parser::title_parser::TitleParser;

use super::error::RuntimeResultExt;
use super::{episode_number_as_f64, AppRuntime, RuntimeError, RuntimeResult};

impl AppRuntime {
    pub fn episodes_by_bangumi(&self, bangumi_id: i64) -> RuntimeResult<Vec<DownloadedEpisode>> {
        DownloadedEpisodeDatabase::new(Arc::clone(&self.downloaded_episode))
            .search_bangumi(bangumi_id)
            .runtime_error()
    }

    pub fn refresh_local_episodes(&self, bangumi_id: i64) -> RuntimeResult<()> {
        let bangumi = self
            .bangumi
            .by_id(bangumi_id)
            .ok_or_else(|| "bangumi not found".to_owned())?;
        let known_seed_titles = self
            .episodes_by_bangumi(bangumi_id)?
            .into_iter()
            .filter(|episode| !episode.name.is_empty())
            .map(|episode| TitleParser::torrent_title_parser(&episode.name))
            .collect::<Vec<_>>();
        self.with_download_client(|client| {
            let generated_path = self
                .path_policy()
                .gen_save_path(&bangumi, client.download_path())
                .trim_end_matches(['/', '\\'])
                .to_owned();
            let candidate_paths = [bangumi.save_path.clone(), Some(generated_path)]
                .into_iter()
                .flatten()
                .filter(|path| !path.is_empty())
                .map(|path| path.trim_end_matches(['/', '\\']).to_owned())
                .collect::<Vec<_>>();
            let torrents = client.get_torrent_info(None, None, None).runtime_error()?;
            let database = DownloadedEpisodeDatabase::new(Arc::clone(&self.downloaded_episode));
            let path_seed_titles = torrents
                .iter()
                .filter(|torrent| {
                    let save_path = torrent
                        .get("save_path")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim_end_matches(['/', '\\']);
                    candidate_paths.iter().any(|path| path == save_path)
                })
                .filter_map(|torrent| torrent.get("name").and_then(Value::as_str))
                .map(TitleParser::torrent_title_parser)
                .collect::<Vec<_>>();
            let aliases = [bangumi.official_title.as_str(), bangumi.title_raw.as_str()]
                .into_iter()
                .chain(known_seed_titles.iter().map(String::as_str))
                .chain(path_seed_titles.iter().map(String::as_str))
                .map(normalized_match_text)
                .filter(|alias| alias.chars().count() >= 3)
                .collect::<Vec<_>>();
            let mut seen_hashes = std::collections::HashSet::new();
            let mut episodes = HashMap::<(i64, u64), DownloadedEpisode>::new();

            for torrent in torrents {
                let name = torrent
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let save_path = torrent
                    .get("save_path")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim_end_matches(['/', '\\']);
                let path_match = candidate_paths.iter().any(|path| path == save_path);
                let normalized_name = normalized_match_text(&name);
                let title_match = aliases.iter().any(|alias| normalized_name.contains(alias));
                if !path_match && !title_match {
                    continue;
                }

                if let Some(hash) = torrent.get("hash").and_then(Value::as_str) {
                    if !hash.is_empty() && !seen_hashes.insert(hash.to_owned()) {
                        continue;
                    }
                }

                let progress = torrent
                    .get("progress")
                    .and_then(Value::as_f64)
                    .unwrap_or_default();
                if progress < 1.0 {
                    continue;
                }
                let completed_at = torrent
                    .get("completion_on")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                let torrent_hash = torrent
                    .get("hash")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let torrent_size = torrent
                    .get("total_size")
                    .and_then(Value::as_i64)
                    .filter(|size| *size > 0)
                    .or_else(|| torrent.get("size").and_then(Value::as_i64))
                    .unwrap_or_default();

                if let Some(episode) = TitleParser::torrent_episode_parser(&name) {
                    insert_largest_local_episode(
                        &mut episodes,
                        DownloadedEpisode {
                            id: None,
                            bangumi_id,
                            season: bangumi.season,
                            episode,
                            name: name.clone(),
                            torrent_hash: torrent_hash.clone(),
                            size: torrent_size,
                            completed_at,
                        },
                    );
                    continue;
                }

                let Some(hash) = torrent_hash.as_deref() else {
                    continue;
                };
                let files = client.get_torrent_files(hash).runtime_error()?;
                for file in files {
                    let file_progress = file
                        .get("progress")
                        .and_then(Value::as_f64)
                        .unwrap_or_default();
                    let file_name = file.get("name").and_then(Value::as_str).unwrap_or_default();
                    let lower_file_name = file_name.to_ascii_lowercase();
                    if file_progress < 1.0
                        || !(lower_file_name.ends_with(".mkv") || lower_file_name.ends_with(".mp4"))
                    {
                        continue;
                    }
                    let Some(ParsedTorrentFile::Media(parsed)) =
                        TitleParser::torrent_parser(file_name, None, Some(bangumi.season), "media")
                    else {
                        continue;
                    };
                    let Some(episode) = parsed.episode.map(episode_number_as_f64) else {
                        continue;
                    };
                    insert_largest_local_episode(
                        &mut episodes,
                        DownloadedEpisode {
                            id: None,
                            bangumi_id,
                            season: parsed.season,
                            episode,
                            name: file_name.to_owned(),
                            torrent_hash: Some(hash.to_owned()),
                            size: file.get("size").and_then(Value::as_i64).unwrap_or_default(),
                            completed_at,
                        },
                    );
                }
            }
            database
                .upsert_all(episodes.into_values().collect())
                .runtime_error()?;
            Ok::<(), RuntimeError>(())
        })
    }
}

pub(super) fn normalized_match_text(value: &str) -> String {
    value
        .nfkc()
        .flat_map(char::to_lowercase)
        .filter(|character| {
            character.is_ascii_digit()
                || character.is_ascii_lowercase()
                || ('\u{4e00}'..='\u{9fff}').contains(character)
                || ('\u{3040}'..='\u{30ff}').contains(character)
        })
        .collect()
}

pub(super) fn insert_largest_local_episode(
    episodes: &mut HashMap<(i64, u64), DownloadedEpisode>,
    item: DownloadedEpisode,
) {
    let key = (item.season, item.episode.to_bits());
    let should_replace = episodes
        .get(&key)
        .map(|current| item.size > current.size)
        .unwrap_or(true);
    if should_replace {
        episodes.insert(key, item);
    }
}
