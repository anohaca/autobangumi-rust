use serde::{Deserialize, Serialize};

/// SQLModel metadata preserved from the Python source.
///
/// Bangumi uses table=True, has inferred table name bangumi, and uses id as
/// its primary key. Ordinary Rust structs do not enforce ORM behavior.
fn default_official_title() -> String {
    "official_title".to_owned()
}

fn default_title_raw() -> String {
    "title_raw".to_owned()
}

fn default_season() -> i64 {
    1
}

fn default_filter() -> String {
    r"720,\d+-\d+".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Bangumi {
    /// Option<i64> preserves the pre-insert/unassigned primary-key state.
    pub id: Option<i64>,
    #[serde(default = "default_official_title")]
    pub official_title: String,
    pub year: Option<String>,
    #[serde(default = "default_title_raw")]
    pub title_raw: String,
    pub title_zh: Option<String>,
    pub title_en: Option<String>,
    pub title_jp: Option<String>,
    #[serde(default = "default_season")]
    pub season: i64,
    pub season_raw: Option<String>,
    pub group_name: Option<String>,
    pub dpi: Option<String>,
    pub source: Option<String>,
    pub subtitle: Option<String>,
    pub eps_collect: bool,
    pub offset: i64,
    #[serde(default = "default_filter")]
    pub filter: String,
    pub rss_link: String,
    pub poster_link: Option<String>,
    pub poster_source_link: Option<String>,
    pub added: bool,
    pub rule_name: Option<String>,
    pub save_path: Option<String>,
    pub deleted: bool,
}

impl Default for Bangumi {
    fn default() -> Self {
        Self {
            id: None,
            official_title: default_official_title(),
            year: None,
            title_raw: default_title_raw(),
            title_zh: None,
            title_en: None,
            title_jp: None,
            season: 1,
            season_raw: None,
            group_name: None,
            dpi: None,
            source: None,
            subtitle: None,
            eps_collect: false,
            offset: 0,
            filter: default_filter(),
            rss_link: String::new(),
            poster_link: None,
            poster_source_link: None,
            added: false,
            rule_name: None,
            save_path: None,
            deleted: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct BangumiUpdate {
    #[serde(default = "default_official_title")]
    pub official_title: String,
    pub year: Option<String>,
    #[serde(default = "default_title_raw")]
    pub title_raw: String,
    pub title_zh: Option<String>,
    pub title_en: Option<String>,
    pub title_jp: Option<String>,
    #[serde(default = "default_season")]
    pub season: i64,
    pub season_raw: Option<String>,
    pub group_name: Option<String>,
    pub dpi: Option<String>,
    pub source: Option<String>,
    pub subtitle: Option<String>,
    pub eps_collect: bool,
    pub offset: i64,
    #[serde(default = "default_filter")]
    pub filter: String,
    pub rss_link: String,
    pub poster_link: Option<String>,
    pub poster_source_link: Option<String>,
    pub added: bool,
    pub rule_name: Option<String>,
    pub save_path: Option<String>,
    pub deleted: bool,
}

impl Default for BangumiUpdate {
    fn default() -> Self {
        Self {
            official_title: default_official_title(),
            year: None,
            title_raw: default_title_raw(),
            title_zh: None,
            title_en: None,
            title_jp: None,
            season: 1,
            season_raw: None,
            group_name: None,
            dpi: None,
            source: None,
            subtitle: None,
            eps_collect: false,
            offset: 0,
            filter: default_filter(),
            rss_link: String::new(),
            poster_link: None,
            poster_source_link: None,
            added: false,
            rule_name: None,
            save_path: None,
            deleted: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Notification {
    pub official_title: String,
    pub season: i64,
    pub episode: i64,
    #[serde(default)]
    pub poster_path: Option<String>,
    /// Public poster URL used by notification providers that cannot read the
    /// application's local `posters/` directory.
    #[serde(default)]
    pub poster_source_url: Option<String>,
}

impl Notification {
    pub fn new(
        official_title: impl Into<String>,
        season: i64,
        episode: i64,
        poster_path: Option<String>,
    ) -> Self {
        Self {
            official_title: official_title.into(),
            season,
            episode,
            poster_path,
            poster_source_url: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Episode {
    pub title_en: Option<String>,
    pub title_zh: Option<String>,
    pub title_jp: Option<String>,
    pub season: i64,
    pub season_raw: String,
    pub episode: i64,
    pub sub: String,
    pub group: String,
    pub resolution: String,
    pub source: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bangumi_defaults_match_python_model() {
        let value = Bangumi::default();
        assert_eq!(value.id, None);
        assert_eq!(value.official_title, "official_title");
        assert_eq!(value.year, None);
        assert_eq!(value.title_raw, "title_raw");
        assert_eq!(value.title_zh, None);
        assert_eq!(value.title_en, None);
        assert_eq!(value.title_jp, None);
        assert_eq!(value.season, 1);
        assert_eq!(value.season_raw, None);
        assert_eq!(value.group_name, None);
        assert_eq!(value.dpi, None);
        assert_eq!(value.source, None);
        assert_eq!(value.subtitle, None);
        assert!(!value.eps_collect);
        assert_eq!(value.offset, 0);
        assert_eq!(value.filter, r"720,\d+-\d+");
        assert_eq!(value.rss_link, "");
        assert_eq!(value.poster_link, None);
        assert_eq!(value.poster_source_link, None);
        assert!(!value.added);
        assert_eq!(value.rule_name, None);
        assert_eq!(value.save_path, None);
        assert!(!value.deleted);
    }

    #[test]
    fn bangumi_update_defaults_match_python_model() {
        let value = BangumiUpdate::default();
        assert_eq!(value.official_title, "official_title");
        assert_eq!(value.title_raw, "title_raw");
        assert_eq!(value.season, 1);
        assert_eq!(value.filter, r"720,\d+-\d+");
        assert!(!value.eps_collect);
        assert_eq!(value.offset, 0);
        assert_eq!(value.rss_link, "");
        assert!(!value.added);
        assert!(!value.deleted);
    }

    #[test]
    fn notification_preserves_optional_poster_path() {
        let value = Notification::new("Example", 2, 3, None);
        assert_eq!(value.official_title, "Example");
        assert_eq!(value.season, 2);
        assert_eq!(value.episode, 3);
        assert_eq!(value.poster_path, None);
    }
}
