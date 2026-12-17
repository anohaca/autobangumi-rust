use std::error::Error;
use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use fancy_regex::Regex;

use crate::module::models::torrent::{
    EpisodeFile, EpisodeNumber, SubtitleFile, TorrentValidationError,
};

pub const RULES: [&str; 5] = [
    r"(.*) - (\d{1,4}(?:\.\d{1,2})?(?!\d|p))(?:v\d{1,2})?(?: )?(?:END)?(.*)",
    r"(.*)[\[\ E](\d{1,4}(?:\.\d{1,2})?)(?:v\d{1,2})?(?: )?(?:END)?[\]\ ](.*)",
    r"(.*)\[(?:第)?(\d{1,4}(?:\.\d{1,2})?)[话集話](?:END)?\](.*)",
    r"(.*)第?(\d{1,4}(?:\.\d{1,2})?)[话話集](?:END)?(.*)",
    r"(.*)(?:S\d{2})?EP?(\d{1,4}(?:\.\d{1,2})?)(.*)",
];

static COMPILED_RULES: OnceLock<Vec<Regex>> = OnceLock::new();

fn compiled_rules() -> &'static [Regex] {
    COMPILED_RULES.get_or_init(|| {
        RULES
            .iter()
            .map(|rule| Regex::new(rule).expect("constant torrent parser rule is valid"))
            .collect()
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParsedTorrentFile {
    Media(EpisodeFile),
    Subtitle(SubtitleFile),
}

pub fn get_path_basename(torrent_path: &str) -> String {
    Path::new(torrent_path)
        .file_name()
        .and_then(|value| value.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            torrent_path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(torrent_path)
                .to_owned()
        })
}

pub fn get_group(group_and_title: &str) -> Result<(Option<String>, String), TorrentParserError> {
    let split = regex::Regex::new(r"[\[\]()【】（）]").unwrap();

    let n = split
        .split(group_and_title)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();

    if n.len() > 1 {
        if regex::Regex::new(r"^\d+").unwrap().is_match(n[1]) {
            return Ok((None, group_and_title.to_owned()));
        }

        return Ok((Some(n[0].to_owned()), n[1].to_owned()));
    }

    n.first()
        .map(|title| (None, (*title).to_owned()))
        .ok_or(TorrentParserError::MissingTitle)
}

pub fn get_season_and_title(season_and_title: &str) -> (String, i64) {
    let rule = regex::Regex::new(r"(?i)([Ss]|Season )\d{1,3}").unwrap();

    let title = rule.replace_all(season_and_title, "").trim().to_owned();

    let season = rule
        .captures(season_and_title)
        .and_then(|captures| captures.get(0).map(|value| value.as_str()))
        .and_then(|matched| regex::Regex::new(r"\d{1,3}").unwrap().find(matched))
        .and_then(|value| value.as_str().parse::<i64>().ok())
        .unwrap_or(1);

    (title, season)
}

pub fn get_subtitle_lang(subtitle_name: &str) -> Option<String> {
    let lower = subtitle_name.to_lowercase();

    for (key, values) in [
        ("zh-tw", &["tc", "cht", "繁", "zh-tw"][..]),
        ("zh", &["sc", "chs", "简", "zh"][..]),
    ] {
        for value in values {
            if lower.contains(value) {
                return Some(key.to_owned());
            }
        }
    }

    None
}

pub fn torrent_parser(
    torrent_path: &str,
    torrent_name: Option<&str>,
    season: Option<i64>,
    file_type: &str,
) -> Result<Option<ParsedTorrentFile>, TorrentParserError> {
    let media_path = get_path_basename(torrent_path);

    let mut match_names = Vec::new();

    if let Some(torrent_name) = torrent_name {
        match_names.push(torrent_name.to_owned());
    }

    match_names.push(media_path.clone());

    for match_name in match_names {
        for rule in compiled_rules() {
            let Some(captures) = rule
                .captures(&match_name)
                .map_err(|error| TorrentParserError::Regex(error.to_string()))?
            else {
                continue;
            };

            let first = captures
                .get(1)
                .ok_or(TorrentParserError::MissingTitle)?
                .as_str();

            let (group, mut title) = get_group(first)?;

            let resolved_season = if let Some(season) = season {
                let (new_title, _) = get_season_and_title(&title);

                title = new_title;

                season
            } else {
                let (new_title, parsed_season) = get_season_and_title(&title);

                title = new_title;

                parsed_season
            };

            let episode_raw = captures
                .get(2)
                .ok_or(TorrentParserError::MissingEpisode)?
                .as_str();

            let episode = parse_episode_number(episode_raw)?;

            let suffix = Path::new(torrent_path)
                .extension()
                .and_then(|value| value.to_str())
                .map(|value| format!(".{value}"))
                .unwrap_or_default();

            match file_type {
                "media" => {
                    let file = EpisodeFile::new(
                        torrent_path,
                        group,
                        title,
                        resolved_season,
                        Some(episode),
                        suffix,
                    )
                    .map_err(TorrentParserError::Validation)?;

                    return Ok(Some(ParsedTorrentFile::Media(file)));
                }

                "subtitle" => {
                    let language = get_subtitle_lang(&media_path)
                        .ok_or(TorrentParserError::MissingSubtitleLanguage)?;

                    let file = SubtitleFile::new(
                        torrent_path,
                        group,
                        title,
                        resolved_season,
                        Some(episode),
                        language,
                        suffix,
                    )
                    .map_err(TorrentParserError::Validation)?;

                    return Ok(Some(ParsedTorrentFile::Subtitle(file)));
                }

                other => {
                    return Err(TorrentParserError::UnsupportedFileType(other.to_owned()));
                }
            }
        }
    }

    // Python falls through without an explicit return.
    Ok(None)
}

fn parse_episode_number(value: &str) -> Result<EpisodeNumber, TorrentParserError> {
    if value.contains('.') {
        return value
            .parse::<f64>()
            .map(EpisodeNumber::Float)
            .map_err(|_| TorrentParserError::InvalidEpisode(value.to_owned()));
    }

    value
        .parse::<i64>()
        .map(EpisodeNumber::Integer)
        .map_err(|_| TorrentParserError::InvalidEpisode(value.to_owned()))
}

#[derive(Debug)]
pub enum TorrentParserError {
    Regex(String),
    MissingTitle,
    MissingEpisode,
    InvalidEpisode(String),
    MissingSubtitleLanguage,
    UnsupportedFileType(String),
    Validation(TorrentValidationError),
}

impl fmt::Display for TorrentParserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Regex(error) => {
                write!(f, "torrent parser regex error: {error}")
            }
            Self::MissingTitle => f.write_str("torrent title is missing"),
            Self::MissingEpisode => f.write_str("torrent episode is missing"),
            Self::InvalidEpisode(value) => {
                write!(f, "invalid torrent episode: {value}")
            }
            Self::MissingSubtitleLanguage => f.write_str("cannot detect subtitle language"),
            Self::UnsupportedFileType(value) => {
                write!(f, "unsupported torrent file type: {value}")
            }
            Self::Validation(error) => {
                write!(f, "torrent file validation failed: {error}")
            }
        }
    }
}

impl Error for TorrentParserError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Validation(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basename_is_extracted() {
        assert_eq!(
            get_path_basename("/downloads/Anime/episode.mkv"),
            "episode.mkv"
        );
    }

    #[test]
    fn subtitle_language_detection_matches_source_order() {
        assert_eq!(
            get_subtitle_lang("[Group][CHT].srt").as_deref(),
            Some("zh-tw")
        );

        assert_eq!(get_subtitle_lang("[Group][CHS].srt").as_deref(), Some("zh"));
    }

    #[test]
    fn parses_s01e02_media_filename() {
        let parsed =
            torrent_parser(
                "/不时用俄语小声说真心话的邻桌艾莉同学/Season 1/不时用俄语小声说真心话的邻桌艾莉同学 S01E02.mp4",
                None,
                None,
                "media",
            )
            .unwrap()
            .unwrap();

        let ParsedTorrentFile::Media(file) = parsed else {
            panic!("expected media");
        };

        assert_eq!(file.season, 1);

        assert_eq!(file.suffix, ".mp4");

        assert_eq!(file.episode, Some(EpisodeNumber::Integer(2)));
    }

    #[test]
    fn parses_fractional_episode() {
        let parsed =
            torrent_parser(
                "/downloads/[ANi] 關於我轉生變成史萊姆這檔事 第三季 - 48.5 [1080P][Baha][WEB-DL][AAC AVC][CHT].mp4",
                None,
                Some(3),
                "media",
            )
            .unwrap()
            .unwrap();

        let ParsedTorrentFile::Media(file) = parsed else {
            panic!("expected media");
        };

        assert_eq!(file.episode, Some(EpisodeNumber::Float(48.5)));

        assert_eq!(file.season, 3);
    }

    #[test]
    fn parses_subtitle_and_language() {
        let parsed = torrent_parser(
            "/downloads/[ANi] Anime - 48.5 [CHT].srt",
            None,
            Some(3),
            "subtitle",
        )
        .unwrap()
        .unwrap();

        let ParsedTorrentFile::Subtitle(file) = parsed else {
            panic!("expected subtitle");
        };

        assert_eq!(file.language, "zh-tw");

        assert_eq!(file.suffix, ".srt");
    }

    #[test]
    fn unmatched_name_returns_none() {
        assert_eq!(
            torrent_parser("README.txt", None, None, "media",).unwrap(),
            None
        );
    }
}
