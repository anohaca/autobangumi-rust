use serde::{Deserialize, Serialize};

/// SQLModel metadata from the Python implementation.
///
/// Table:
/// - name: `rssitem`
/// - primary key: `id`
///
/// The Python aliases for these fields are identical to their field names.
fn default_rss_url() -> String {
    "https://mikanani.me".to_owned()
}

fn default_parser() -> String {
    "mikan".to_owned()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RSSItem {
    /// Python declared `int` with `default=None`.
    /// `Option<i64>` represents the pre-insert state explicitly.
    #[serde(default)]
    pub id: Option<i64>,

    #[serde(default)]
    pub name: Option<String>,

    #[serde(default = "default_rss_url")]
    pub url: String,

    #[serde(default)]
    pub aggregate: bool,

    /// When enabled, this aggregate source skips torrent identities already
    /// seen by another aggregate source. Ordinary RSS sources are excluded.
    #[serde(default)]
    pub aggregate_deduplicate: bool,

    #[serde(default = "default_parser")]
    pub parser: String,

    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for RSSItem {
    fn default() -> Self {
        Self {
            id: None,
            name: None,
            url: default_rss_url(),
            aggregate: false,
            aggregate_deduplicate: false,
            parser: default_parser(),
            enabled: true,
        }
    }
}

/// Partial update payload for the RSS PATCH endpoint.
///
/// Python parses the model defaults but then calls `dict(exclude_unset=True)`;
/// therefore an omitted field must not be written back to the database. Using
/// `Option` with an all-`None` default gives serde the same behavior for an
/// empty or partial JSON object.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct RSSUpdate {
    #[serde(default)]
    pub name: Option<String>,

    #[serde(default)]
    pub url: Option<String>,

    #[serde(default)]
    pub aggregate: Option<bool>,

    #[serde(default)]
    pub aggregate_deduplicate: Option<bool>,

    #[serde(default)]
    pub parser: Option<String>,

    #[serde(default)]
    pub enabled: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_item_defaults_match_python_model() {
        let item = RSSItem::default();

        assert_eq!(item.id, None);
        assert_eq!(item.name, None);
        assert_eq!(item.url, "https://mikanani.me");
        assert!(!item.aggregate);
        assert!(!item.aggregate_deduplicate);
        assert_eq!(item.parser, "mikan");
        assert!(item.enabled);
    }

    #[test]
    fn rss_update_defaults_preserve_unset_fields() {
        let update = RSSUpdate::default();

        assert_eq!(update.name, None);
        assert_eq!(update.url, None);
        assert_eq!(update.aggregate, None);
        assert_eq!(update.aggregate_deduplicate, None);
        assert_eq!(update.parser, None);
        assert_eq!(update.enabled, None);
    }

    #[test]
    fn rss_update_deserialization_keeps_omitted_fields_unset() {
        let update: RSSUpdate =
            serde_json::from_str(r#"{"url":"https://example.com/rss","enabled":false}"#).unwrap();

        assert_eq!(update.name, None);
        assert_eq!(update.url.as_deref(), Some("https://example.com/rss"));
        assert_eq!(update.aggregate, None);
        assert_eq!(update.aggregate_deduplicate, None);
        assert_eq!(update.parser, None);
        assert_eq!(update.enabled, Some(false));
    }
}
