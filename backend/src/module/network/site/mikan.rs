use std::error::Error;
use std::fmt;

use serde::Deserialize;

pub type RssParserOutput = (Vec<String>, Vec<Option<String>>, Vec<String>);

#[derive(Debug, Deserialize)]
struct RssDocument {
    channel: RssChannel,
}

#[derive(Debug, Deserialize)]
struct RssChannel {
    #[serde(default)]
    title: Option<String>,

    #[serde(default)]
    item: Vec<RssItem>,
}

#[derive(Debug, Deserialize)]
struct RssItem {
    title: String,
    link: String,

    #[serde(default)]
    enclosure: Option<RssEnclosure>,
}

#[derive(Debug, Deserialize)]
struct RssEnclosure {
    #[serde(rename = "@url")]
    url: Option<String>,
}

/// 对应 Python `rss_parser(soup)`。
///
/// 返回三个平行 Vec：
/// 1. item/title
/// 2. enclosure/@url；没有 enclosure 时使用 item/link
/// 3. 有 enclosure 时 homepage=item/link；没有 enclosure 时 homepage=""
///
/// enclosure 存在但缺少 url 属性时保留 None，这与 Python
/// `enclosure.attrib.get("url")` 返回 None 的行为一致。
pub fn rss_parser(xml: &str) -> Result<RssParserOutput, MikanParseError> {
    let document: RssDocument =
        quick_xml::de::from_str(xml).map_err(|error| MikanParseError::Xml(error.to_string()))?;

    let mut torrent_titles = Vec::with_capacity(document.channel.item.len());

    let mut torrent_urls = Vec::with_capacity(document.channel.item.len());

    let mut torrent_homepages = Vec::with_capacity(document.channel.item.len());

    for item in document.channel.item {
        torrent_titles.push(item.title);

        match item.enclosure {
            Some(enclosure) => {
                torrent_urls.push(enclosure.url);
                torrent_homepages.push(item.link);
            }
            None => {
                torrent_urls.push(Some(item.link));
                torrent_homepages.push(String::new());
            }
        }
    }

    Ok((torrent_titles, torrent_urls, torrent_homepages))
}

/// RequestUrl::get_rss_title 对应
/// `soup.find("./channel/title").text`。
pub fn rss_channel_title(xml: &str) -> Result<String, MikanParseError> {
    let document: RssDocument =
        quick_xml::de::from_str(xml).map_err(|error| MikanParseError::Xml(error.to_string()))?;

    document
        .channel
        .title
        .ok_or(MikanParseError::MissingChannelTitle)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MikanParseError {
    Xml(String),
    MissingChannelTitle,
}

impl fmt::Display for MikanParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Xml(error) => {
                write!(f, "invalid Mikan XML: {error}")
            }
            Self::MissingChannelTitle => f.write_str("RSS channel has no title element"),
        }
    }
}

impl Error for MikanParseError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_enclosure_and_fallback_link() {
        let xml = r#"
            <rss version="2.0">
              <channel>
                <title>Example RSS</title>
                <item>
                  <title>Episode 01</title>
                  <link>https://example.com/home/1</link>
                  <enclosure url="https://example.com/1.torrent"/>
                </item>
                <item>
                  <title>Episode 02</title>
                  <link>https://example.com/2.torrent</link>
                </item>
              </channel>
            </rss>
        "#;

        let (titles, urls, homepages) = rss_parser(xml).unwrap();

        assert_eq!(
            titles,
            vec!["Episode 01".to_owned(), "Episode 02".to_owned(),]
        );

        assert_eq!(
            urls,
            vec![
                Some("https://example.com/1.torrent".to_owned()),
                Some("https://example.com/2.torrent".to_owned()),
            ]
        );

        assert_eq!(
            homepages,
            vec!["https://example.com/home/1".to_owned(), String::new(),]
        );
    }

    #[test]
    fn enclosure_without_url_preserves_none() {
        let xml = r#"
            <rss>
              <channel>
                <item>
                  <title>Episode 01</title>
                  <link>https://example.com/home/1</link>
                  <enclosure type="application/x-bittorrent"/>
                </item>
              </channel>
            </rss>
        "#;

        let (_, urls, homepages) = rss_parser(xml).unwrap();

        assert_eq!(urls, vec![None]);
        assert_eq!(homepages, vec!["https://example.com/home/1"]);
    }

    #[test]
    fn parses_channel_title() {
        let xml = r#"
            <rss>
              <channel>
                <title>My Subscription</title>
              </channel>
            </rss>
        "#;

        assert_eq!(rss_channel_title(xml).unwrap(), "My Subscription");
    }
}
