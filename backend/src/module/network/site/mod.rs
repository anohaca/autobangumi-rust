pub mod mikan;

// 保留 Python `from .mikan import rss_parser` 的公开用途。
pub use mikan::rss_parser;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_parser_is_reexported() {
        let xml = r#"
            <rss>
              <channel>
                <item>
                  <title>Episode 01</title>
                  <link>https://example.com/1</link>
                </item>
              </channel>
            </rss>
        "#;

        let (titles, urls, homepages) = rss_parser(xml).unwrap();

        assert_eq!(titles, vec!["Episode 01"]);
        assert_eq!(urls, vec![Some("https://example.com/1".to_owned())]);
        assert_eq!(homepages, vec![""]);
    }
}
