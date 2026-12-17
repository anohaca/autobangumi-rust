#[cfg(test)]
mod tests {
    use crate::module::models::torrent::EpisodeNumber;
    use crate::module::parser::analyser::torrent_parser::{
        get_path_basename, torrent_parser, ParsedTorrentFile,
    };

    fn episode_number(value: Option<EpisodeNumber>) -> f64 {
        match value.expect("episode should be present") {
            EpisodeNumber::Integer(value) => value as f64,
            EpisodeNumber::Float(value) => value,
        }
    }

    #[test]
    fn test_media_parser_extracts_group_title_season_and_episode() {
        let parsed = torrent_parser("[ANi] 海盗战记 S02E01.mp4", None, None, "media")
            .expect("parser should succeed")
            .expect("media should parse");

        let ParsedTorrentFile::Media(file) = parsed else {
            panic!("media input should produce EpisodeFile");
        };
        assert_eq!(file.title, "海盗战记");
        assert_eq!(file.group.as_deref(), Some("ANi"));
        assert_eq!(file.season, 2);
        assert_eq!(episode_number(file.episode), 1.0);
    }

    #[test]
    fn test_subtitle_parser_extracts_language() {
        let parsed = torrent_parser("海盗战记 S01E01.zh-tw.ass", None, None, "subtitle")
            .expect("parser should succeed")
            .expect("subtitle should parse");

        let ParsedTorrentFile::Subtitle(file) = parsed else {
            panic!("subtitle input should produce SubtitleFile");
        };
        assert_eq!(file.title, "海盗战记");
        assert_eq!(file.season, 1);
        assert_eq!(episode_number(file.episode), 1.0);
        assert_eq!(file.language, "zh-tw");
    }

    #[test]
    fn test_path_basename_supports_nested_paths() {
        assert_eq!(get_path_basename("/path/to/file.txt"), "file.txt");
        assert_eq!(
            get_path_basename("海盗战记/海盗战记 S01E01.mp4"),
            "海盗战记 S01E01.mp4"
        );
    }
}
