use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;
use url::Url;

/// SQLModel/SQLAlchemy metadata preserved from the Python implementation.
///
/// `Torrent`:
/// - table name: `torrent`
/// - primary key: `id`
/// - `bangumi_id` external/Pydantic alias: `refer_id`
/// - `bangumi_id` foreign key: `bangumi.id`
/// - `rss_id` foreign key: `rssitem.id`
///
/// `DownloadedEpisode`:
/// - table name: `downloadedepisode`
/// - primary key: `id`
/// - `bangumi_id` foreign key: `bangumi.id`
/// - index: `bangumi_id`
/// - unique constraint:
///   `uq_downloaded_episode (bangumi_id, season, episode)`
///
/// These constants document database metadata only. `serde` does not enforce
/// primary keys, foreign keys, indexes, or SQL uniqueness.
pub const EPISODE_FILE_SUFFIX_PATTERN: &str = r".(mkv|mp4|MKV|MP4)$";
pub const SUBTITLE_FILE_LANGUAGE_PATTERN: &str = r"(zh|zh-tw)";
pub const SUBTITLE_FILE_SUFFIX_PATTERN: &str = r".(ass|srt|ASS|SRT)$";

fn default_torrent_url() -> String {
    "https://example.com/torrent".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Torrent {
    /// Python declared `int` with `default=None`.
    #[serde(default)]
    pub id: Option<i64>,

    /// Pydantic alias: `refer_id`.
    ///
    /// Rust serialization uses the API alias while deserialization accepts
    /// both `refer_id` and the Rust/Python field name `bangumi_id`.
    #[serde(default, rename = "refer_id", alias = "bangumi_id")]
    pub bangumi_id: Option<i64>,

    #[serde(default)]
    pub rss_id: Option<i64>,

    #[serde(default)]
    pub name: String,

    #[serde(default = "default_torrent_url")]
    pub url: String,

    #[serde(default)]
    pub homepage: Option<String>,

    #[serde(default)]
    pub downloaded: bool,

    #[serde(default)]
    pub retry_count: i64,

    #[serde(default)]
    pub retry_after: i64,
}

impl Default for Torrent {
    fn default() -> Self {
        Self {
            id: None,
            bangumi_id: None,
            rss_id: None,
            name: String::new(),
            url: default_torrent_url(),
            homepage: None,
            downloaded: false,
            retry_count: 0,
            retry_after: 0,
        }
    }
}

impl Torrent {
    pub fn validate(&self) -> Result<(), TorrentValidationError> {
        // The original Torrent model has no explicit Pydantic validation
        // rules beyond its field types.
        Ok(())
    }

    /// Returns the safest identity available for cross-source RSS de-duplication.
    ///
    /// Magnet infohashes are preferred because feed download URLs can differ
    /// between providers. When no infohash is present, the stored torrent URL
    /// is retained as the repository's existing stable identity. Titles are
    /// deliberately not used: different releases can share a title.
    pub fn stable_identity(&self) -> Option<String> {
        for candidate in std::iter::once(self.url.as_str()).chain(self.homepage.as_deref()) {
            if let Some(infohash) = magnet_infohash(candidate) {
                return Some(format!("btih:{infohash}"));
            }
        }

        let url = self.url.trim();
        (!url.is_empty()).then(|| format!("url:{url}"))
    }
}

fn magnet_infohash(value: &str) -> Option<String> {
    let parsed = Url::parse(value).ok()?;
    if parsed.scheme() != "magnet" {
        return None;
    }

    parsed.query_pairs().find_map(|(key, value)| {
        if !key.eq_ignore_ascii_case("xt") {
            return None;
        }

        let value = value.as_ref();
        let prefix = "urn:btih:";
        let prefix_part = value.get(..prefix.len())?;
        if !prefix_part.eq_ignore_ascii_case(prefix) {
            return None;
        }
        let hash = value.get(prefix.len()..)?;
        canonical_btih(hash)
    })
}

fn canonical_btih(value: &str) -> Option<String> {
    if value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Some(value.to_ascii_lowercase());
    }

    if value.len() != 32 {
        return None;
    }

    let mut buffer = 0_u64;
    let mut bits = 0_u8;
    let mut bytes = Vec::with_capacity(20);
    for byte in value.bytes() {
        let digit = match byte.to_ascii_uppercase() {
            b'A'..=b'Z' => byte.to_ascii_uppercase() - b'A',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => return None,
        };
        buffer = (buffer << 5) | u64::from(digit);
        bits += 5;
        while bits >= 8 {
            bits -= 8;
            bytes.push(((buffer >> bits) & 0xff) as u8);
            if bits == 0 {
                buffer = 0;
            } else {
                buffer &= (1_u64 << bits) - 1;
            }
        }
    }

    (bytes.len() == 20 && bits == 0).then(|| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DownloadedEpisode {
    #[serde(default)]
    pub id: Option<i64>,

    pub bangumi_id: i64,
    pub season: i64,
    pub episode: f64,

    #[serde(default)]
    pub name: String,

    #[serde(default)]
    pub torrent_hash: Option<String>,

    #[serde(default)]
    pub size: i64,

    #[serde(default)]
    pub completed_at: i64,
}

impl DownloadedEpisode {
    pub fn validate(&self) -> Result<(), TorrentValidationError> {
        // SQL uniqueness and foreign-key checks require a database and
        // therefore cannot be reproduced by a pure Rust value validator.
        Ok(())
    }
}

/// Lossless representation of Python's `int | float` for JSON-like model data.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum EpisodeNumber {
    Integer(i64),
    Float(f64),
}

impl From<i64> for EpisodeNumber {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<i32> for EpisodeNumber {
    fn from(value: i32) -> Self {
        Self::Integer(i64::from(value))
    }
}

impl From<f64> for EpisodeNumber {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<f32> for EpisodeNumber {
    fn from(value: f32) -> Self {
        Self::Float(f64::from(value))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EpisodeFile {
    pub media_path: String,

    #[serde(default)]
    pub group: Option<String>,

    pub title: String,
    pub season: i64,

    /// The Python annotation is `int | float`, but its default is `None`.
    /// `Option<EpisodeNumber>` preserves that actual nullable behavior.
    #[serde(default)]
    pub episode: Option<EpisodeNumber>,

    pub suffix: String,
}

impl EpisodeFile {
    pub fn new(
        media_path: impl Into<String>,
        group: Option<String>,
        title: impl Into<String>,
        season: i64,
        episode: Option<EpisodeNumber>,
        suffix: impl Into<String>,
    ) -> Result<Self, TorrentValidationError> {
        let value = Self {
            media_path: media_path.into(),
            group,
            title: title.into(),
            season,
            episode,
            suffix: suffix.into(),
        };

        value.validate()?;
        Ok(value)
    }

    pub fn validate(&self) -> Result<(), TorrentValidationError> {
        validate_episode_suffix(&self.suffix)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubtitleFile {
    pub media_path: String,

    #[serde(default)]
    pub group: Option<String>,

    pub title: String,
    pub season: i64,

    /// The Python annotation is `int | float`, but its default is `None`.
    #[serde(default)]
    pub episode: Option<EpisodeNumber>,

    pub language: String,
    pub suffix: String,
}

impl SubtitleFile {
    pub fn new(
        media_path: impl Into<String>,
        group: Option<String>,
        title: impl Into<String>,
        season: i64,
        episode: Option<EpisodeNumber>,
        language: impl Into<String>,
        suffix: impl Into<String>,
    ) -> Result<Self, TorrentValidationError> {
        let value = Self {
            media_path: media_path.into(),
            group,
            title: title.into(),
            season,
            episode,
            language: language.into(),
            suffix: suffix.into(),
        };

        value.validate()?;
        Ok(value)
    }

    pub fn validate(&self) -> Result<(), TorrentValidationError> {
        validate_subtitle_language(&self.language)?;
        validate_subtitle_suffix(&self.suffix)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum TorrentValidationError {
    InvalidEpisodeSuffix { suffix: String },
    InvalidSubtitleSuffix { suffix: String },
    InvalidSubtitleLanguage { language: String },
}

impl fmt::Display for TorrentValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEpisodeSuffix { suffix } => write!(
                f,
                "invalid episode suffix {suffix:?}; expected .mkv or .mp4 \
                 (case-insensitive, source rule: {EPISODE_FILE_SUFFIX_PATTERN})"
            ),
            Self::InvalidSubtitleSuffix { suffix } => write!(
                f,
                "invalid subtitle suffix {suffix:?}; expected .ass or .srt \
                 (case-insensitive, source rule: {SUBTITLE_FILE_SUFFIX_PATTERN})"
            ),
            Self::InvalidSubtitleLanguage { language } => write!(
                f,
                "invalid subtitle language {language:?}; expected \"zh\" or \
                 \"zh-tw\" (source rule: {SUBTITLE_FILE_LANGUAGE_PATTERN})"
            ),
        }
    }
}

impl Error for TorrentValidationError {}

pub fn validate_episode_suffix(suffix: &str) -> Result<(), TorrentValidationError> {
    if suffix.eq_ignore_ascii_case(".mkv") || suffix.eq_ignore_ascii_case(".mp4") {
        Ok(())
    } else {
        Err(TorrentValidationError::InvalidEpisodeSuffix {
            suffix: suffix.to_owned(),
        })
    }
}

pub fn validate_subtitle_suffix(suffix: &str) -> Result<(), TorrentValidationError> {
    if suffix.eq_ignore_ascii_case(".ass") || suffix.eq_ignore_ascii_case(".srt") {
        Ok(())
    } else {
        Err(TorrentValidationError::InvalidSubtitleSuffix {
            suffix: suffix.to_owned(),
        })
    }
}

pub fn validate_subtitle_language(language: &str) -> Result<(), TorrentValidationError> {
    if matches!(language, "zh" | "zh-tw") {
        Ok(())
    } else {
        Err(TorrentValidationError::InvalidSubtitleLanguage {
            language: language.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torrent_defaults_match_python_model() {
        let torrent = Torrent::default();

        assert_eq!(torrent.id, None);
        assert_eq!(torrent.bangumi_id, None);
        assert_eq!(torrent.rss_id, None);
        assert_eq!(torrent.name, "");
        assert_eq!(torrent.url, "https://example.com/torrent");
        assert_eq!(torrent.homepage, None);
        assert!(!torrent.downloaded);
        assert_eq!(torrent.retry_count, 0);
        assert_eq!(torrent.retry_after, 0);
    }

    #[test]
    fn stable_identity_prefers_infohash_over_feed_url() {
        let torrent = Torrent {
            url: "magnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567".to_owned(),
            homepage: Some("https://provider.example/item/1".to_owned()),
            ..Torrent::default()
        };

        assert_eq!(
            torrent.stable_identity().as_deref(),
            Some("btih:0123456789abcdef0123456789abcdef01234567")
        );
    }

    #[test]
    fn stable_identity_normalizes_equivalent_hex_and_base32_infohashes() {
        let hex = Torrent {
            url: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".to_owned(),
            ..Torrent::default()
        };
        let base32 = Torrent {
            url: "magnet:?xt=urn:BTIH:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH".to_owned(),
            ..Torrent::default()
        };

        assert_eq!(hex.stable_identity(), base32.stable_identity());
        assert_eq!(
            base32.stable_identity().as_deref(),
            Some("btih:0123456789abcdef0123456789abcdef01234567")
        );
    }

    #[test]
    fn invalid_infohash_keeps_safe_url_fallback() {
        let torrent = Torrent {
            url: "magnet:?xt=urn:BTIH:not-a-valid-hash".to_owned(),
            ..Torrent::default()
        };

        assert_eq!(
            torrent.stable_identity().as_deref(),
            Some("url:magnet:?xt=urn:BTIH:not-a-valid-hash")
        );
    }

    #[test]
    fn stable_identity_falls_back_to_url_without_using_title() {
        let torrent = Torrent {
            name: "same title as another release".to_owned(),
            url: "https://provider.example/torrent?id=1".to_owned(),
            ..Torrent::default()
        };

        assert_eq!(
            torrent.stable_identity().as_deref(),
            Some("url:https://provider.example/torrent?id=1")
        );
    }

    #[test]
    fn episode_suffix_validation_accepts_supported_formats() {
        assert!(validate_episode_suffix(".mkv").is_ok());
        assert!(validate_episode_suffix(".MKV").is_ok());
        assert!(validate_episode_suffix(".mp4").is_ok());
        assert!(validate_episode_suffix(".MP4").is_ok());
    }

    #[test]
    fn episode_suffix_validation_rejects_other_formats() {
        assert!(validate_episode_suffix(".avi").is_err());
        assert!(validate_episode_suffix("mkv").is_err());
        assert!(validate_episode_suffix("video.mkv").is_err());
    }

    #[test]
    fn subtitle_suffix_validation_accepts_supported_formats() {
        assert!(validate_subtitle_suffix(".ass").is_ok());
        assert!(validate_subtitle_suffix(".ASS").is_ok());
        assert!(validate_subtitle_suffix(".srt").is_ok());
        assert!(validate_subtitle_suffix(".SRT").is_ok());
    }

    #[test]
    fn subtitle_language_validation_accepts_supported_languages() {
        assert!(validate_subtitle_language("zh").is_ok());
        assert!(validate_subtitle_language("zh-tw").is_ok());
    }

    #[test]
    fn subtitle_language_validation_rejects_unsupported_languages() {
        assert!(validate_subtitle_language("en").is_err());
        assert!(validate_subtitle_language("zh-cn").is_err());
        assert!(validate_subtitle_language("zh-other").is_err());
    }

    #[test]
    fn constructors_apply_validation() {
        assert!(EpisodeFile::new(
            "/media/example.mkv",
            None,
            "Example",
            1,
            Some(1_i64.into()),
            ".mkv",
        )
        .is_ok());

        assert!(SubtitleFile::new(
            "/media/example.ass",
            None,
            "Example",
            1,
            Some(1.5_f64.into()),
            "zh-tw",
            ".ass",
        )
        .is_ok());
    }
}
