use std::error::Error;
use std::fmt;
use std::sync::OnceLock;

use log::error;
use regex::Regex;

use crate::module::models::bangumi::Episode;

static EPISODE_RE: OnceLock<Regex> = OnceLock::new();

static TITLE_RE: OnceLock<Regex> = OnceLock::new();

static RESOLUTION_RE: OnceLock<Regex> = OnceLock::new();

static SOURCE_RE: OnceLock<Regex> = OnceLock::new();

static SUB_RE: OnceLock<Regex> = OnceLock::new();

static PREFIX_RE: OnceLock<Regex> = OnceLock::new();

static SEASON_RE: OnceLock<Regex> = OnceLock::new();

fn episode_re() -> &'static Regex {
    EPISODE_RE.get_or_init(|| Regex::new(r"\d+").unwrap())
}

fn title_re() -> &'static Regex {
    TITLE_RE.get_or_init(|| {
        Regex::new(
            r"^(.*|\[.*])( -? \d+|\[\d+\]|\[\d+.?[vV]\d\]|第\d+[话話集]|\[第?\d+[话話集]\]|\[\d+.?END\]|[Ee][Pp]?\d+)(.*)$",
        )
        .unwrap()
    })
}

fn resolution_re() -> &'static Regex {
    RESOLUTION_RE.get_or_init(|| Regex::new(r"1080|720|2160|4K").unwrap())
}

fn source_re() -> &'static Regex {
    SOURCE_RE.get_or_init(|| Regex::new(r"B-Global|[Bb]aha|[Bb]ilibili|AT-X|Web").unwrap())
}

fn sub_re() -> &'static Regex {
    SUB_RE.get_or_init(|| Regex::new(r"[简繁日字幕]|CH|BIG5|GB").unwrap())
}

fn prefix_re() -> &'static Regex {
    PREFIX_RE.get_or_init(|| {
        Regex::new(r"[^\w\s\u{4e00}-\u{9fff}\u{3040}-\u{309f}\u{30a0}-\u{30ff}-]").unwrap()
    })
}

fn season_re() -> &'static Regex {
    SEASON_RE.get_or_init(|| Regex::new(r"S\d{1,2}|Season \d{1,2}|[第].[季期]").unwrap())
}

pub fn get_group(name: &str) -> Result<String, RawParserError> {
    let split = Regex::new(r"[\[\]]")
        .unwrap()
        .split(name)
        .collect::<Vec<_>>();

    split
        .get(1)
        .map(|value| (*value).to_owned())
        .ok_or(RawParserError::MissingGroup)
}

pub fn pre_process(raw_name: &str) -> String {
    raw_name.replace('【', "[").replace('】', "]")
}

pub fn prefix_process(raw: &str, group: &str) -> String {
    let escaped_group = regex::escape(group);

    let group_re = Regex::new(&format!(r".{escaped_group}.")).unwrap();

    let mut raw = group_re.replace_all(raw, "").into_owned();

    let raw_process = prefix_re().replace_all(&raw, "/").into_owned();

    let mut arg_group = raw_process
        .split('/')
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();

    if arg_group.len() == 1 {
        arg_group = arg_group[0].split(' ').map(str::to_owned).collect();
    }

    let new_show_re = Regex::new(r"新番|月?番").unwrap();

    let region_re = Regex::new(r"港澳台地区").unwrap();

    for arg in arg_group {
        if (new_show_re.is_match(&arg) && arg.chars().count() <= 5) || region_re.is_match(&arg) {
            let escaped = regex::escape(&arg);

            let re = Regex::new(&format!(r".{escaped}.")).unwrap();

            raw = re.replace_all(&raw, "").into_owned();
        }
    }

    raw
}

pub fn season_process(season_info: &str) -> Result<(String, String, i64), RawParserError> {
    let name_season = season_info.replace(['[', ']'], " ");

    let seasons = season_re()
        .find_iter(&name_season)
        .map(|value| value.as_str().to_owned())
        .collect::<Vec<_>>();

    if seasons.is_empty() {
        return Ok((name_season, String::new(), 1));
    }

    let name = season_re().replace_all(&name_season, "").into_owned();

    let season_text = seasons
        .into_iter()
        .next()
        .expect("non-empty seasons after the guard");
    let season_raw = season_text.clone();

    if season_text.contains("Season") || season_text.starts_with('S') {
        let number = season_text
            .replace("Season", "")
            .replace('S', "")
            .trim()
            .parse::<i64>()
            .map_err(|_| RawParserError::InvalidSeason(season_text.clone()))?;

        return Ok((name, season_raw, number));
    }

    let season_pro = season_text.replace(['第', '季', '期', ' '], "");

    if let Ok(number) = season_pro.parse::<i64>() {
        return Ok((name, season_raw, number));
    }

    let number = chinese_number(&season_pro)
        .ok_or_else(|| RawParserError::InvalidSeason(season_text.clone()))?;

    Ok((name, season_raw, number))
}

fn chinese_number(value: &str) -> Option<i64> {
    match value {
        "一" => Some(1),
        "二" => Some(2),
        "三" => Some(3),
        "四" => Some(4),
        "五" => Some(5),
        "六" => Some(6),
        "七" => Some(7),
        "八" => Some(8),
        "九" => Some(9),
        "十" => Some(10),
        _ => None,
    }
}

pub fn name_process(name: &str) -> (Option<String>, Option<String>, Option<String>) {
    let mut name_en = None;

    let mut name_zh = None;

    let mut name_jp = None;

    let region = Regex::new(r"[(（]仅限港澳台地区[）)]").unwrap();

    let name = region.replace_all(name.trim(), "").into_owned();

    let split_re = Regex::new(r"/|\s{2}|-\s{2}").unwrap();

    let mut split = split_re
        .split(&name)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();

    if split.len() == 1 {
        if name.contains('_') {
            split = name.split('_').map(str::to_owned).collect();
        } else if name.contains(" - ") {
            split = name.split('-').map(str::to_owned).collect();
        }
    }

    if split.len() == 1 {
        let mut split_space = split[0].split(' ').map(str::to_owned).collect::<Vec<_>>();
        let chinese = Regex::new(r"^[\u{4e00}-\u{9fa5}]{2,}").unwrap();

        for index in [0_isize, -1_isize] {
            if split_space.is_empty() {
                break;
            }

            let actual = if index == -1 {
                split_space.len() - 1
            } else {
                0
            };

            let candidate = split_space[actual].clone();

            if chinese.is_match(&candidate) {
                split_space.remove(actual);

                split = vec![candidate, split_space.join(" ")];

                break;
            }
        }
    }

    let japanese = Regex::new(r"[\u{0800}-\u{4e00}]{2,}").unwrap();

    let chinese = Regex::new(r"[\u{4e00}-\u{9fa5}]{2,}").unwrap();

    let english = Regex::new(r"[a-zA-Z]{3,}").unwrap();

    for item in split {
        if japanese.is_match(&item) && name_jp.is_none() {
            name_jp = Some(item.trim().to_owned());
        } else if chinese.is_match(&item) && name_zh.is_none() {
            name_zh = Some(item.trim().to_owned());
        } else if english.is_match(&item) && name_en.is_none() {
            name_en = Some(item.trim().to_owned());
        }
    }

    (name_en, name_zh, name_jp)
}

pub fn find_tags(other: &str) -> (Option<String>, Option<String>, Option<String>) {
    let brackets = Regex::new(r"[\[\]()（）]").unwrap();

    let elements = brackets
        .replace_all(other, " ")
        .split(' ')
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();

    let mut sub = None;

    let mut resolution = None;

    let mut source = None;

    for element in elements {
        if sub_re().is_match(&element) {
            sub = Some(element);
        } else if resolution_re().is_match(&element) {
            resolution = Some(element);
        } else if source_re().is_match(&element) {
            source = Some(element);
        }
    }

    (clean_sub(sub), resolution, source)
}

pub fn clean_sub(sub: Option<String>) -> Option<String> {
    sub.map(|sub| {
        Regex::new(r"_MP4|_MKV")
            .unwrap()
            .replace_all(&sub, "")
            .into_owned()
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawParseData {
    pub name_en: Option<String>,

    pub name_zh: Option<String>,

    pub name_jp: Option<String>,

    pub season: i64,

    pub season_raw: String,

    pub episode: i64,

    pub sub: Option<String>,

    pub resolution: Option<String>,

    pub source: Option<String>,

    pub group: String,
}

pub fn process(raw_title: &str) -> Result<RawParseData, RawParserError> {
    let raw_title = raw_title.trim().replace('\n', " ");

    let content_title = pre_process(&raw_title);

    // Release groups are common in the leading `[Group]` form, but some RSS
    // providers put them in a suffix such as `-VARYG` or omit them entirely.
    // Keep the group optional here; the title and episode markers are enough
    // for the rest of the parser to identify a bangumi.
    let group = get_group(&content_title).unwrap_or_default();

    let captures = title_re()
        .captures(&content_title)
        .ok_or_else(|| RawParserError::TitleMismatch(content_title.clone()))?;

    let season_info = captures.get(1).unwrap().as_str().trim();

    let episode_info = captures.get(2).unwrap().as_str().trim();

    let other = captures.get(3).unwrap().as_str().trim();

    let process_raw = if group.is_empty() {
        season_info.to_owned()
    } else {
        prefix_process(season_info, &group)
    };

    let (raw_name, season_raw, season) = season_process(&process_raw)?;

    let (name_en, name_zh, name_jp) = name_process(&raw_name);

    let episode = episode_re()
        .find(episode_info)
        .and_then(|value| value.as_str().parse::<i64>().ok())
        .unwrap_or(0);

    let (sub, resolution, source) = find_tags(other);

    Ok(RawParseData {
        name_en,
        name_zh,
        name_jp,
        season,
        season_raw,
        episode,
        sub,
        resolution,
        source,
        group,
    })
}

/// Rust equivalent of Python `raw_parser`.
///
/// Python can throw from `process`; Rust exposes those failures as Result.
/// On success the current Rust Episode model uses empty strings where the
/// Python parser produced None for string fields.
pub fn raw_parser(raw: &str) -> Result<Episode, RawParserError> {
    match process(raw) {
        Ok(value) => Ok(Episode {
            title_en: value.name_en,

            title_zh: value.name_zh,

            title_jp: value.name_jp,

            season: value.season,

            season_raw: value.season_raw,

            episode: value.episode,

            sub: value.sub.unwrap_or_default(),

            group: value.group,

            resolution: value.resolution.unwrap_or_default(),

            source: value.source.unwrap_or_default(),
        }),

        Err(error_value) => {
            error!("Parser cannot analyse {}", raw);

            Err(error_value)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawParserError {
    MissingGroup,
    TitleMismatch(String),
    InvalidSeason(String),
}

impl fmt::Display for RawParserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingGroup => f.write_str("cannot find subtitle group"),
            Self::TitleMismatch(title) => {
                write!(f, "cannot match title: {title}")
            }
            Self::InvalidSeason(season) => {
                write!(f, "invalid season: {season}")
            }
        }
    }
}

impl Error for RawParserError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preprocess_converts_chinese_brackets() {
        assert_eq!(pre_process("【Group】Title"), "[Group]Title");
    }

    #[test]
    fn clean_sub_removes_container_suffix() {
        assert_eq!(clean_sub(Some("GB_MP4".to_owned(),)), Some("GB".to_owned()));
    }

    #[test]
    fn season_process_parses_s02() {
        let (title, season_raw, season) = season_process("Anime S02").unwrap();

        assert_eq!(title.trim(), "Anime");

        assert_eq!(season_raw, "S02");

        assert_eq!(season, 2);
    }

    #[test]
    fn raw_parser_parses_sample_title() {
        let episode =
            raw_parser(
                "[动漫国字幕组&LoliHouse] THE MARGINAL SERVICE - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
            )
            .unwrap();

        assert_eq!(episode.group, "动漫国字幕组&LoliHouse");

        assert_eq!(episode.episode, 8);

        assert_eq!(episode.season, 1);

        assert_eq!(episode.resolution, "1080p");
    }

    #[test]
    fn raw_parser_accepts_title_without_subtitle_group() {
        let episode = raw_parser(
            "I Became a Legend after My 10 Year Long Last Stand S01E09 Mythical Beasts That Lurk in the Darkness 1080p CR WEB-DL AAC2.0 H.264-VARYG (Multi-Subs)",
        )
        .unwrap();

        assert_eq!(episode.group, "");
        assert_eq!(episode.episode, 9);
        assert_eq!(episode.season, 1);
        assert_eq!(
            episode.title_en.as_deref(),
            Some("I Became a Legend after My 10 Year Long Last Stand")
        );
    }

    #[test]
    fn name_process_detects_chinese_and_english() {
        let (en, zh, _jp) = name_process("夏日重现 / Summer Time Rendering");

        assert_eq!(zh.as_deref(), Some("夏日重现"));

        assert_eq!(en.as_deref(), Some("Summer Time Rendering"));
    }
}
