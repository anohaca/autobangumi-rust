#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::module::integration::ani_rss::AniRssMetadataCache;
    use crate::module::models::bangumi::Bangumi;

    fn rule() -> Bangumi {
        serde_json::from_value(json!({
            "id": 7,
            "official_title": "Ａｎｉｍｅ Season 2 (2024)",
            "title_raw": "Anime",
            "season": 2,
            "year": "2024"
        }))
        .expect("test Bangumi should deserialize")
    }

    #[test]
    fn test_normalize_removes_tmdb_year_and_season_noise() {
        assert_eq!(
            AniRssMetadataCache::normalize("[TMDBID=123] Ａｎｉｍｅ Season 2 (2024)"),
            "anime"
        );
    }

    #[test]
    fn test_rule_key_changes_when_matching_fields_change() {
        let original = AniRssMetadataCache::rule_key(&rule());
        let mut changed = rule();
        changed.season = 3;
        assert_ne!(AniRssMetadataCache::rule_key(&changed), original);
    }

    #[test]
    fn test_exact_candidate_prefers_requested_season() {
        let candidates = json!([
            {"id": 1, "nameCn": "测试动画", "season": 1},
            {"id": 2, "nameCn": "测试动画", "season": 2}
        ]);

        let selected = AniRssMetadataCache::exact_candidate(&candidates, "nameCn", "测试动画", 2)
            .expect("candidate should be selected");

        assert_eq!(
            selected.get("id").and_then(serde_json::Value::as_i64),
            Some(2)
        );
    }
}
