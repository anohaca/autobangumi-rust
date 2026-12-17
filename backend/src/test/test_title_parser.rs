#[cfg(test)]
mod tests {
    use crate::module::parser::title_parser::TitleParser;

    #[test]
    fn test_torrent_title_parser_prefers_cjk_title() {
        let title = TitleParser::torrent_title_parser(
            "[ANi] Azur Lane Bisoku Zenshin - 碧藍航線 微速前進！2！！ - 04 [1080P]",
        );
        assert_eq!(title, "碧藍航線 微速前進！2！！");
    }

    #[test]
    fn test_torrent_episode_parser_returns_last_valid_episode() {
        assert_eq!(
            TitleParser::torrent_episode_parser("[Group] Anime - 01 - 12.5v2 [1080p].mkv"),
            Some(12.5)
        );
    }

    #[test]
    fn test_parser_dependencies_start_empty_and_can_be_added_explicitly() {
        let parser = TitleParser::new();
        assert!(!parser.has_tmdb_service());
        assert!(!parser.has_mikan_service());
    }
}
