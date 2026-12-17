use std::error::Error;
use std::fmt;
use std::sync::Arc;

use fancy_regex::Regex;
use log::{debug, warn};

use crate::module::models::bangumi::Bangumi;
use crate::module::parser::analyser::mikan_parser::{MikanParserError, MikanParserService};
use crate::module::parser::analyser::raw_parser;
use crate::module::parser::analyser::tmdb_parser::{TmdbParserError, TmdbParserService};
use crate::module::parser::analyser::torrent_parser::{self, ParsedTorrentFile};

pub type TmdbTitleResult = (String, i64, Option<String>, Option<String>, Option<String>);

/// Rust replacement for the Python static utility class.
///
/// Pure parsing methods remain associated functions. Network-backed parsers
/// are stored explicitly because Rust cannot safely recreate Python's
/// implicit global network dependency construction.
pub struct TitleParser {
    tmdb: Option<Arc<dyn TmdbParserService>>,
    mikan: Option<Arc<dyn MikanParserService>>,
    language: String,
    default_filter: String,
}

impl Default for TitleParser {
    fn default() -> Self {
        Self {
            tmdb: None,
            mikan: None,
            language: "zh".to_owned(),
            default_filter: "720,\\d+-\\d".to_owned(),
        }
    }
}

impl TitleParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_tmdb_service(mut self, service: Arc<dyn TmdbParserService>) -> Self {
        self.tmdb = Some(service);

        self
    }

    pub fn with_mikan_service(mut self, service: Arc<dyn MikanParserService>) -> Self {
        self.mikan = Some(service);

        self
    }

    pub fn with_language(mut self, language: impl Into<String>) -> Self {
        self.language = language.into();
        self
    }

    pub fn with_default_filter(mut self, filter: impl Into<String>) -> Self {
        self.default_filter = filter.into();
        self
    }

    #[cfg(test)]
    pub fn has_tmdb_service(&self) -> bool {
        self.tmdb.is_some()
    }

    #[cfg(test)]
    pub fn has_mikan_service(&self) -> bool {
        self.mikan.is_some()
    }

    /// Latest user-modified Python implementation.
    pub fn torrent_title_parser(raw: &str) -> String {
        let leading_group =
            Regex::new(r"^\s*\[[^\]]+\]\s*").expect("constant title regex is valid");

        let mut text = leading_group.replace(raw, "").trim().to_owned();

        let episode_re = torrent_episode_regex();

        let mut last_start = None;

        for capture in episode_re.captures_iter(&text).flatten() {
            if let Some(matched) = capture.get(0) {
                last_start = Some(matched.start());
            }
        }

        if let Some(start) = last_start {
            text = text[..start].trim().to_owned();
        }

        let candidates = Regex::new(r"\s+-\s+")
            .unwrap()
            .split(&text)
            .filter_map(|value| value.ok())
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();

        let cjk = regex::Regex::new(r"[\u{3400}-\u{9fff}\u{3040}-\u{30ff}]").unwrap();

        let cjk_candidates = candidates
            .iter()
            .filter(|candidate| cjk.is_match(candidate))
            .collect::<Vec<_>>();

        cjk_candidates
            .last()
            .map(|value| value.trim().to_owned())
            .unwrap_or_else(|| text.trim().to_owned())
    }

    /// Latest user-modified Python implementation.
    pub fn torrent_episode_parser(raw: &str) -> Option<f64> {
        let mut result = None;

        for capture in torrent_episode_regex().captures_iter(raw) {
            let Ok(capture) = capture else {
                continue;
            };

            let Some(value) = capture.get(1) else {
                continue;
            };

            result = value.as_str().parse::<f64>().ok();
        }

        result
    }

    /// Python catches all exceptions from the analyser torrent_parser and
    /// returns None.
    pub fn torrent_parser(
        torrent_path: &str,
        torrent_name: Option<&str>,
        season: Option<i64>,
        file_type: &str,
    ) -> Option<ParsedTorrentFile> {
        match torrent_parser::torrent_parser(torrent_path, torrent_name, season, file_type) {
            Ok(value) => value,

            Err(error) => {
                warn!("Cannot parse {} with error {}", torrent_path, error,);

                None
            }
        }
    }

    pub fn tmdb_parser(
        &self,
        title: &str,
        season: i64,
        language: &str,
        episode_number: Option<i64>,
    ) -> Result<TmdbTitleResult, TitleParserError> {
        let service = self
            .tmdb
            .as_deref()
            .ok_or(TitleParserError::MissingTmdbService)?;

        let tmdb_info = service
            .parse(title, language, false, Some(season), episode_number, None)
            .map_err(TitleParserError::Tmdb)?;

        if let Some(tmdb_info) = tmdb_info {
            debug!("TMDB Matched, official title is {}", tmdb_info.title);

            let tmdb_season = if tmdb_info.last_season != 0 {
                tmdb_info.last_season
            } else {
                season
            };

            Ok((
                tmdb_info.title,
                tmdb_season,
                Some(tmdb_info.year),
                tmdb_info.poster_link,
                tmdb_info.poster_source_link,
            ))
        } else {
            warn!("Cannot match {} in TMDB. Use raw title instead.", title);

            warn!("Please change bangumi info manually.");

            Ok((title.to_owned(), season, None, None, None))
        }
    }

    pub fn tmdb_poster_parser(&self, bangumi: &mut Bangumi) -> Result<(), TitleParserError> {
        let service = self
            .tmdb
            .as_deref()
            .ok_or(TitleParserError::MissingTmdbService)?;

        let tmdb_info = service
            .parse(
                &bangumi.official_title,
                &self.language,
                false,
                None,
                None,
                None,
            )
            .map_err(TitleParserError::Tmdb)?;

        if let Some(tmdb_info) = tmdb_info {
            debug!("TMDB Matched, official title is {}", tmdb_info.title);

            bangumi.poster_link = tmdb_info.poster_link;

            bangumi.poster_source_link = tmdb_info.poster_source_link;
        } else {
            warn!(
                "Cannot match {} in TMDB. Use raw title instead.",
                bangumi.official_title
            );

            warn!("Please change bangumi info manually.");
        }

        Ok(())
    }

    /// Equivalent to Python TitleParser.raw_parser.
    ///
    /// All exceptions are caught and converted to None, including missing
    /// explicit Settings dependencies.
    pub fn raw_parser(&self, raw: &str) -> Option<Bangumi> {
        match self.raw_parser_inner(raw) {
            Ok(value) => Some(value),

            Err(error) => {
                debug!("{}", error);

                warn!("Cannot parse {}.", raw);

                None
            }
        }
    }

    fn raw_parser_inner(&self, raw: &str) -> Result<Bangumi, TitleParserError> {
        let episode = raw_parser::raw_parser(raw)
            .map_err(|error| TitleParserError::Raw(error.to_string()))?;

        let title_raw = episode
            .title_en
            .clone()
            .filter(|value| !value.is_empty())
            .or_else(|| episode.title_zh.clone().filter(|value| !value.is_empty()))
            .ok_or_else(|| {
                TitleParserError::Raw(
                    "parsed title has no English or Chinese title, matching Python model validation"
                        .to_owned(),
                )
            })?;

        let language_title = match self.language.as_str() {
            "zh" => episode.title_zh.as_deref(),
            "en" => episode.title_en.as_deref(),
            "jp" => episode.title_jp.as_deref(),
            _ => None,
        }
        .filter(|value| !value.is_empty());

        let official_title = language_title
            .or_else(|| {
                episode
                    .title_zh
                    .as_deref()
                    .filter(|value| !value.is_empty())
            })
            .or_else(|| {
                episode
                    .title_en
                    .as_deref()
                    .filter(|value| !value.is_empty())
            })
            .or_else(|| {
                episode
                    .title_jp
                    .as_deref()
                    .filter(|value| !value.is_empty())
            })
            .unwrap_or(&title_raw)
            .to_owned();

        debug!("RAW:{} >> {}", raw, title_raw);

        Ok(Bangumi {
            official_title,

            title_raw,

            title_zh: nonempty_option(episode.title_zh),

            title_en: nonempty_option(episode.title_en),

            title_jp: nonempty_option(episode.title_jp),

            season: episode.season,

            season_raw: Some(episode.season_raw),

            group_name: nonempty_string_option(episode.group),

            dpi: nonempty_string_option(episode.resolution),

            source: nonempty_string_option(episode.source),

            subtitle: nonempty_string_option(episode.sub),

            eps_collect: episode.episode <= 1,

            offset: 0,

            filter: self.default_filter.clone(),

            ..Bangumi::default()
        })
    }

    pub fn mikan_parser(
        &self,
        homepage: &str,
    ) -> Result<(String, String, Option<String>), TitleParserError> {
        let service = self
            .mikan
            .as_deref()
            .ok_or(TitleParserError::MissingMikanService)?;

        service.parse(homepage).map_err(TitleParserError::Mikan)
    }
}

fn torrent_episode_regex() -> Regex {
    Regex::new(r"\s+-\s+(\d+(?:\.\d+)?)(?:v\d+)?(?=\s*(?:\[|\.(?:torrent|mkv|mp4)|$))")
        .expect("constant torrent title regex is valid")
}

fn nonempty_option(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

fn nonempty_string_option(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

#[derive(Debug)]
pub enum TitleParserError {
    SettingsNotInitialized,
    MissingTmdbService,
    MissingMikanService,
    Tmdb(TmdbParserError),
    Mikan(MikanParserError),
    Raw(String),
}

impl fmt::Display for TitleParserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SettingsNotInitialized => f.write_str("global settings are not initialized"),
            Self::MissingTmdbService => f.write_str("TMDB parser service is not configured"),
            Self::MissingMikanService => f.write_str("Mikan parser service is not configured"),
            Self::Tmdb(error) => {
                write!(f, "TMDB parser error: {error}")
            }
            Self::Mikan(error) => {
                write!(f, "Mikan parser error: {error}")
            }
            Self::Raw(error) => {
                write!(f, "raw parser error: {error}")
            }
        }
    }
}

impl Error for TitleParserError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Tmdb(error) => Some(error),
            Self::Mikan(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn torrent_title_parser_uses_latest_custom_logic() {
        assert_eq!(
            TitleParser::torrent_title_parser(
                "[ANi] English Name - 中文标题 - 48.5 [1080P][Baha].torrent"
            ),
            "中文标题"
        );
    }

    #[test]
    fn torrent_title_parser_removes_episode_suffix() {
        assert_eq!(
            TitleParser::torrent_title_parser("[Group] 关于我转生变成史莱姆这档事 - 48.5 [1080P]"),
            "关于我转生变成史莱姆这档事"
        );
    }

    #[test]
    fn torrent_episode_parser_returns_last_valid_episode() {
        assert_eq!(
            TitleParser::torrent_episode_parser("[Group] Anime - 01 [x] - 12.5v2 [1080p].mkv"),
            Some(12.5)
        );
    }

    #[test]
    fn torrent_episode_parser_returns_none_without_expected_separator() {
        assert_eq!(
            TitleParser::torrent_episode_parser("Anime S01E02.mkv"),
            None
        );
    }

    #[test]
    fn wrapped_torrent_parser_swallows_parser_error() {
        assert_eq!(
            TitleParser::torrent_parser("file.ass", None, None, "subtitle",),
            None
        );
    }

    #[test]
    fn injected_parser_services_cover_wrapper_paths() {
        struct TmdbService(Option<crate::module::parser::analyser::tmdb_parser::TMDBInfo>);
        impl TmdbParserService for TmdbService {
            fn parse(
                &self,
                _: &str,
                _: &str,
                _: bool,
                _: Option<i64>,
                _: Option<i64>,
                _: Option<chrono::NaiveDate>,
            ) -> Result<
                Option<crate::module::parser::analyser::tmdb_parser::TMDBInfo>,
                TmdbParserError,
            > {
                Ok(self.0.clone())
            }

            fn season_parser(&self, _: i64, _: i64, _: &str) -> Result<Value, TmdbParserError> {
                Ok(serde_json::json!({"episodes": []}))
            }
        }

        struct MikanService;
        impl MikanParserService for MikanService {
            fn parse(&self, _: &str) -> Result<(String, String, Option<String>), MikanParserError> {
                Ok((
                    "poster.jpg".to_owned(),
                    "Anime".to_owned(),
                    Some("https://example.com/poster.jpg".to_owned()),
                ))
            }
        }

        let missing = TitleParser::new();
        assert!(!missing.has_tmdb_service());
        assert!(!missing.has_mikan_service());
        assert!(matches!(
            missing.tmdb_parser("Anime", 1, "zh", None),
            Err(TitleParserError::MissingTmdbService)
        ));
        assert!(matches!(
            missing.mikan_parser("https://example.com"),
            Err(TitleParserError::MissingMikanService)
        ));

        let found = crate::module::parser::analyser::tmdb_parser::TMDBInfo {
            id: 1,
            title: "官方标题".to_owned(),
            original_title: "Original".to_owned(),
            season: Vec::new(),
            last_season: 0,
            year: "2024".to_owned(),
            poster_link: Some("poster".to_owned()),
            poster_source_link: Some("source".to_owned()),
            score: 8.0,
        };
        let parser = TitleParser::new()
            .with_tmdb_service(Arc::new(TmdbService(Some(found))))
            .with_mikan_service(Arc::new(MikanService));
        assert!(parser.has_tmdb_service());
        assert!(parser.has_mikan_service());
        assert_eq!(
            parser.tmdb_parser("Anime", 2, "zh", Some(1)).unwrap(),
            (
                "官方标题".to_owned(),
                2,
                Some("2024".to_owned()),
                Some("poster".to_owned()),
                Some("source".to_owned())
            )
        );
        assert_eq!(
            parser.mikan_parser("https://example.com").unwrap(),
            (
                "poster.jpg".to_owned(),
                "Anime".to_owned(),
                Some("https://example.com/poster.jpg".to_owned())
            )
        );

        let fallback = TitleParser::new().with_tmdb_service(Arc::new(TmdbService(None)));
        assert_eq!(
            fallback.tmdb_parser("Raw", 3, "zh", None).unwrap(),
            ("Raw".to_owned(), 3, None, None, None)
        );
    }
}
