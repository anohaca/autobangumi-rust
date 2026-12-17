#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::module::parser::analyser::tmdb_parser::{
        get_season_at_year, language_code, normalized_title,
    };

    #[test]
    fn test_tmdb_language_code_and_title_normalization() {
        assert_eq!(
            language_code("zh").expect("Chinese should be supported"),
            "zh-CN"
        );
        assert_eq!(
            language_code("jp").expect("Japanese should be supported"),
            "ja-JP"
        );
        assert_eq!(normalized_title(Some("海盗战记 2019")), "海盗战记2019");
    }

    #[test]
    fn test_tmdb_season_selection_uses_year() {
        let seasons = vec![
            json!({"season": "特别篇", "air_date": "2025-01-01"}),
            json!({"season": "第 2 季", "air_date": "2026-04-01", "poster_path": "poster.jpg"}),
        ];
        let (season, date) = get_season_at_year(&seasons, 2026).expect("season should parse");
        assert_eq!(season, 2);
        assert_eq!(date.as_deref(), Some("poster.jpg"));
    }
}
