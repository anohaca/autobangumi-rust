#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use serde_json::{json, Value};

    use crate::module::parser::analyser::tmdb_parser::{
        select_tmdb_candidate, BoxError, TmdbHttpClient,
    };

    struct FakeClient;

    impl TmdbHttpClient for FakeClient {
        fn get_json(&self, url: &str) -> Result<Value, BoxError> {
            if url.contains("/10/season/") {
                return Ok(json!({
                    "episodes": [{"episode_number": 17, "air_date": "1977-04-05"}]
                }));
            }
            Ok(json!({
                "episodes": [{"episode_number": 17, "air_date": "2026-07-24"}]
            }))
        }

        fn get_content(&self, _url: &str) -> Result<Vec<u8>, BoxError> {
            Ok(Vec::new())
        }
    }

    fn candidate(id: i64, name: &str) -> Value {
        json!({"id": id, "name": name, "genre_ids": [16]})
    }

    #[test]
    fn test_single_candidate_is_selected_without_episode_lookup() {
        let client = FakeClient;
        let only = candidate(1, "唯一候选");
        let selected = select_tmdb_candidate(
            &client,
            std::slice::from_ref(&only),
            "种子标题",
            "zh",
            Some(1),
            Some(4),
            Some(NaiveDate::from_ymd_opt(2026, 7, 26).expect("valid date")),
        )
        .expect("single candidate should be selected")
        .expect("candidate should exist");
        assert_eq!(selected, only);
    }

    #[test]
    fn test_episode_air_date_disambiguates_multiple_candidates() {
        let client = FakeClient;
        let old = candidate(10, "浣熊拉斯卡尔");
        let current = candidate(20, "轻松熊");
        let selected = select_tmdb_candidate(
            &client,
            &[old, current.clone()],
            "拉拉熊",
            "zh",
            Some(1),
            Some(17),
            Some(NaiveDate::from_ymd_opt(2026, 7, 26).expect("valid date")),
        )
        .expect("candidate should be selected")
        .expect("candidate should exist");
        assert_eq!(selected, current);
    }

    #[test]
    fn test_missing_episode_dates_preserves_exact_title_match() {
        let client = FakeClient;
        let exact = candidate(10, "不愉快的妖怪庵");
        let fuzzy = candidate(20, "其他作品");
        let selected = select_tmdb_candidate(
            &client,
            &[fuzzy, exact.clone()],
            "不愉快的妖怪庵",
            "zh",
            None,
            None,
            None,
        )
        .expect("candidate should be selected")
        .expect("candidate should exist");
        assert_eq!(selected, exact);
    }
}
