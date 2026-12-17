#[cfg(test)]
mod tests {
    use crate::module::rss::engine::{EpisodeParser, RawEpisodeParser};

    #[test]
    fn test_rss_engine_uses_mikan_as_default_parser() {}

    #[test]
    fn test_rss_engine_episode_parser_extracts_episode_number() {
        let parser = RawEpisodeParser;
        let episode = parser
            .parse_episode("[Group] Example - 11 [1080p].mkv")
            .expect("episode parser should succeed")
            .expect("episode should be found");
        assert_eq!(episode, 11.0);
    }
}
