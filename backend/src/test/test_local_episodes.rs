#[cfg(test)]
mod tests {
    use serde_json::json;
    use std::collections::HashSet;

    use crate::module::models::bangumi::Bangumi;
    use crate::module::models::torrent::EpisodeNumber;
    use crate::module::parser::analyser::torrent_parser::ParsedTorrentFile;
    use crate::module::parser::title_parser::TitleParser;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct TestTorrent {
        hash: String,
        name: String,
        save_path: Option<String>,
    }

    fn normalize_match_text(value: &str) -> String {
        value
            .to_lowercase()
            .chars()
            .filter(|character| {
                character.is_ascii_alphanumeric()
                    || ('\u{4e00}'..='\u{9fff}').contains(character)
                    || ('\u{3040}'..='\u{30ff}').contains(character)
            })
            .collect()
    }

    fn match_rule_torrents(
        bangumi: &Bangumi,
        torrents: &[TestTorrent],
        generated_path: &str,
        seed_titles: &[String],
    ) -> Vec<TestTorrent> {
        let mut candidate_paths = HashSet::new();

        if let Some(path) = bangumi.save_path.as_deref() {
            if !path.is_empty() {
                candidate_paths.insert(path.trim_end_matches('/').to_owned());
            }
        }

        if !generated_path.is_empty() {
            candidate_paths.insert(generated_path.trim_end_matches('/').to_owned());
        }

        let mut aliases = HashSet::new();

        for value in std::iter::once(bangumi.official_title.as_str())
            .chain(std::iter::once(bangumi.title_raw.as_str()))
            .chain(seed_titles.iter().map(String::as_str))
        {
            let alias = normalize_match_text(value);

            if alias.chars().count() >= 3 {
                aliases.insert(alias);
            }
        }

        let mut result = Vec::new();
        let mut matched_hashes = HashSet::new();

        for torrent in torrents {
            let path_matches = torrent
                .save_path
                .as_deref()
                .map(|path| candidate_paths.contains(path.trim_end_matches('/')))
                .unwrap_or(false);

            if path_matches && matched_hashes.insert(torrent.hash.clone()) {
                result.push(torrent.clone());
            }
        }

        for torrent in torrents {
            let normalized = normalize_match_text(&torrent.name);

            let title_matches = aliases.iter().any(|alias| normalized.contains(alias));

            if title_matches && matched_hashes.insert(torrent.hash.clone()) {
                result.push(torrent.clone());
            }
        }

        result
    }

    fn parse_local_episode(name: &str, default_season: i64) -> Option<(i64, f64)> {
        let bytes = name.as_bytes();

        for index in 0..bytes.len() {
            if !matches!(bytes[index], b'S' | b's') {
                continue;
            }

            if index > 0 && bytes[index - 1].is_ascii_alphanumeric() {
                continue;
            }

            let season_start = index + 1;
            let mut season_end = season_start;

            while season_end < bytes.len()
                && bytes[season_end].is_ascii_digit()
                && season_end - season_start < 2
            {
                season_end += 1;
            }

            if season_end == season_start
                || season_end >= bytes.len()
                || !matches!(bytes[season_end], b'E' | b'e')
            {
                continue;
            }

            let episode_start = season_end + 1;
            let mut episode_end = episode_start;
            let mut has_dot = false;

            while episode_end < bytes.len() {
                let byte = bytes[episode_end];

                if byte.is_ascii_digit() {
                    episode_end += 1;
                } else if byte == b'.' && !has_dot {
                    has_dot = true;
                    episode_end += 1;
                } else {
                    break;
                }
            }

            if episode_end == episode_start {
                continue;
            }

            let season = name[season_start..season_end].parse::<i64>().ok()?;

            let episode = name[episode_start..episode_end].parse::<f64>().ok()?;

            return Some((season, episode));
        }

        TitleParser::torrent_parser(name, None, Some(default_season), "media").and_then(|parsed| {
            match parsed {
                ParsedTorrentFile::Media(file) => file.episode.map(|episode| {
                    let episode = match episode {
                        EpisodeNumber::Integer(value) => value as f64,
                        EpisodeNumber::Float(value) => value,
                    };
                    (file.season, episode)
                }),
                ParsedTorrentFile::Subtitle(_) => None,
            }
        })
    }

    fn make_bangumi(
        official_title: &str,
        title_raw: &str,
        season: i64,
        save_path: Option<&str>,
    ) -> Bangumi {
        serde_json::from_value(json!({
            "official_title": official_title,
            "title_raw": title_raw,
            "season": season,
            "save_path": save_path
        }))
        .expect("test Bangumi should deserialize")
    }

    #[test]
    fn test_local_episode_parser_handles_renamed_file() {
        let parsed = TitleParser::torrent_parser("测试番剧 S01E03.mkv", None, Some(1), "media")
            .expect("renamed file should parse");
        let ParsedTorrentFile::Media(parsed) = parsed else {
            panic!("media path should produce an EpisodeFile");
        };
        assert_eq!(parsed.season, 1);
        assert_eq!(parsed.episode, Some(EpisodeNumber::Integer(3)));
    }

    #[test]
    fn test_local_episode_parser_prefers_explicit_season_episode_marker() {
        assert_eq!(
            parse_local_episode("GRAND BLUE 碧藍之海 3 S03E04.mp4", 3,),
            Some((3, 4.0))
        );
    }

    #[test]
    fn test_torrent_name_parsers_keep_chinese_title_and_episode() {
        let name = concat!(
            "[ANi] Azur Lane Bisoku Zenshin - ",
            "碧藍航線 微速前進！2！！ - 04 ",
            "[1080P][Baha][WEB-DL][AAC AVC][CHT].torrent"
        );

        assert_eq!(
            TitleParser::torrent_title_parser(name,),
            "碧藍航線 微速前進！2！！"
        );

        assert_eq!(TitleParser::torrent_episode_parser(name,), Some(4.0));
    }

    #[test]
    fn test_torrent_name_parser_leaves_collection_for_file_fallback() {
        let name = "[ANi] 測試番劇 - 01-12 [1080P].torrent";

        assert_eq!(TitleParser::torrent_episode_parser(name,), None);
    }

    #[test]
    fn test_local_episode_match_uses_generated_path_when_database_path_is_empty() {
        let bangumi = make_bangumi("测试番剧", "Test Anime", 1, None);

        let torrent = TestTorrent {
            hash: "episode-1".to_owned(),
            name: "[ANi] Test Anime - 01.mp4".to_owned(),
            save_path: Some("/downloads/测试番剧/Season 1".to_owned()),
        };

        assert_eq!(
            match_rule_torrents(
                &bangumi,
                std::slice::from_ref(&torrent,),
                "/downloads/测试番剧/Season 1",
                &[],
            ),
            vec![torrent]
        );
    }

    #[test]
    fn test_local_episode_match_falls_back_to_original_torrent_title() {
        let bangumi = make_bangumi(
            "我家的弟弟们真是让您费心了",
            "我家的弟弟們真是讓您費心了",
            1,
            None,
        );

        let torrent = TestTorrent {
            hash: "episode-1".to_owned(),
            name: "[ANi] 我家的弟弟們真是讓您費心了 - 01.mp4".to_owned(),
            save_path: Some("/downloads/うちの弟どもがすみません/Season 1".to_owned()),
        };

        assert_eq!(
            match_rule_torrents(
                &bangumi,
                std::slice::from_ref(&torrent,),
                "/downloads/我家的弟弟们真是让您费心了/Season 1",
                &[],
            ),
            vec![torrent]
        );
    }

    #[test]
    fn test_local_episode_match_combines_path_and_original_title_results() {
        let bangumi = make_bangumi(
            "虽然我是不完美恶女～雏宫蝶鼠替换传～",
            "我是不才惡女",
            1,
            Some("/downloads/虽然我是不完美恶女/Season 1"),
        );

        let current = TestTorrent {
            hash: "episode-3".to_owned(),
            name: "[ANi] 我是不才惡女 - 03.mp4".to_owned(),
            save_path: Some("/downloads/虽然我是不完美恶女/Season 1".to_owned()),
        };

        let older = TestTorrent {
            hash: "episode-1".to_owned(),
            name: "[ANi] 我是不才惡女 - 01.mp4".to_owned(),
            save_path: Some("/downloads/旧目录/Season 1".to_owned()),
        };

        assert_eq!(
            match_rule_torrents(
                &bangumi,
                &[current.clone(), older.clone(),],
                "/downloads/虽然我是不完美恶女/Season 1",
                &[],
            ),
            vec![current, older]
        );
    }

    #[test]
    fn test_local_episode_match_uses_title_from_recorded_seed_name() {
        let bangumi = make_bangumi(
            "碧蓝航线：微速前行！",
            "Azur Lane Bisoku Zenshin",
            2,
            Some("/downloads/碧蓝航线/Season 2"),
        );

        let older = TestTorrent {
            hash: "episode-1".to_owned(),
            name: "[ANi] 碧藍航線 微速前進！2 - 01 [1080P].mp4".to_owned(),
            save_path: Some("/downloads/旧目录/Season 2".to_owned()),
        };

        assert_eq!(
            match_rule_torrents(
                &bangumi,
                std::slice::from_ref(&older,),
                "/downloads/碧蓝航线/Season 2",
                &["碧藍航線 微速前進！2！！".to_owned(),],
            ),
            vec![older]
        );
    }
}
