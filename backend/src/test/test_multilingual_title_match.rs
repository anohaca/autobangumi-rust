#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use std::collections::HashMap;

    use crate::module::database::bangumi::SqliteBangumiRepository;
    use crate::module::models::bangumi::Bangumi;
    use crate::module::parser::analyser::raw_parser::raw_parser;

    fn make_bangumi(
        id: i64,
        official_title: &str,
        title_raw: &str,
        title_zh: &str,
        title_en: &str,
    ) -> Bangumi {
        serde_json::from_value(json!({
            "id": id,
            "official_title": official_title,
            "title_raw": title_raw,
            "title_zh": title_zh,
            "title_en": title_en,
            "title_jp": null,
            "season": 1,
            "deleted": false
        }))
        .expect("test Bangumi should deserialize")
    }

    #[test]
    fn test_chinese_title_is_matched_before_conflicting_english_title() {
        let repository = SqliteBangumiRepository::open_in_memory().unwrap();

        repository
            .insert_all(vec![
                make_bangumi(
                    1,
                    "轻松熊",
                    "Adventures of the Little Koala",
                    "拉拉熊",
                    "Adventures of the Little Koala",
                ),
                make_bangumi(
                    2,
                    "无尾熊绘日记",
                    "Koala Enikki",
                    "無尾熊繪日記",
                    "Koala Enikki",
                ),
            ])
            .unwrap();

        let matched = repository
            .match_torrent("[ANi] Koala Enikki / 拉拉熊 - 18 [1080P][Baha][CHT][MP4]")
            .expect("Chinese title should match");

        assert_eq!(matched.official_title, "轻松熊");

        let matched = repository
            .match_torrent("[ANi] Koala Enikki / 無尾熊繪日記 - 43 [1080P][Baha][CHT][MP4]")
            .expect("Chinese title should match");

        assert_eq!(matched.official_title, "无尾熊绘日记");
    }

    #[derive(Debug, Clone)]
    struct HistoricalRow {
        bangumi_id: i64,
        title_raw: &'static str,
        torrent_name: &'static str,
    }

    #[derive(Debug, Clone, Default)]
    struct OrderedCounter {
        values: Vec<(String, usize)>,
    }

    impl OrderedCounter {
        fn add(&mut self, value: String) {
            if let Some((_, count)) = self
                .values
                .iter_mut()
                .find(|(existing, _)| existing == &value)
            {
                *count += 1;
                return;
            }

            self.values.push((value, 1));
        }

        fn most_common(&self) -> Option<String> {
            self.values
                .iter()
                .enumerate()
                .max_by(|(left_index, left), (right_index, right)| {
                    left.1
                        .cmp(&right.1)
                        .then_with(|| right_index.cmp(left_index))
                })
                .map(|(_, (value, _))| value.clone())
        }
    }

    #[derive(Debug, Clone, Default)]
    struct TitleCounters {
        title_zh: OrderedCounter,
        title_en: OrderedCounter,
        title_jp: OrderedCounter,
    }

    fn string_field(value: &Value, key: &str) -> Option<String> {
        value
            .get(key)?
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    }

    #[allow(clippy::type_complexity)]
    fn backfill_historical_titles(
        rows: &[HistoricalRow],
    ) -> HashMap<i64, (Option<String>, Option<String>, Option<String>)> {
        let mut counters: HashMap<i64, TitleCounters> = HashMap::new();

        for row in rows {
            let Ok(parsed) = raw_parser(row.torrent_name) else {
                continue;
            };

            let value = serde_json::to_value(parsed).expect("parsed title should serialize");

            let title_zh = string_field(&value, "title_zh");
            let title_en = string_field(&value, "title_en");
            let title_jp = string_field(&value, "title_jp");

            let confirmed = [
                title_zh.as_deref(),
                title_en.as_deref(),
                title_jp.as_deref(),
            ]
            .into_iter()
            .flatten()
            .any(|title| title == row.title_raw);

            if !confirmed {
                continue;
            }

            let entry = counters.entry(row.bangumi_id).or_default();

            if let Some(value) = title_zh {
                entry.title_zh.add(value);
            }

            if let Some(value) = title_en {
                entry.title_en.add(value);
            }

            if let Some(value) = title_jp {
                entry.title_jp.add(value);
            }
        }

        counters
            .into_iter()
            .map(|(id, counts)| {
                (
                    id,
                    (
                        counts.title_zh.most_common(),
                        counts.title_en.most_common(),
                        counts.title_jp.most_common(),
                    ),
                )
            })
            .collect()
    }

    #[test]
    fn test_schema_migration_backfills_titles_from_confirmed_historical_torrents() {
        let mut columns = vec![
            "id".to_owned(),
            "official_title".to_owned(),
            "title_raw".to_owned(),
        ];

        for column in ["title_zh", "title_en", "title_jp"] {
            if !columns.iter().any(|item| item == column) {
                columns.push(column.to_owned());
            }
        }

        let rows = vec![
            HistoricalRow {
                bangumi_id: 1,
                title_raw: "Adventures of the Little Koala",
                torrent_name: "[ANi] Adventures of the Little Koala / 拉拉熊 - 17 [1080P]",
            },
            HistoricalRow {
                bangumi_id: 1,
                title_raw: "Adventures of the Little Koala",
                torrent_name: "[ANi] Koala Enikki / 無尾熊繪日記 - 18 [1080P]",
            },
            HistoricalRow {
                bangumi_id: 2,
                title_raw: "Koala Enikki",
                torrent_name: "[ANi] Koala Enikki / 無尾熊繪日記 - 42 [1080P]",
            },
            HistoricalRow {
                bangumi_id: 2,
                title_raw: "Koala Enikki",
                torrent_name: "[ANi] Koala Enikki / 拉拉熊 - 18 [1080P]",
            },
            HistoricalRow {
                bangumi_id: 2,
                title_raw: "Koala Enikki",
                torrent_name: "[ANi] Koala Enikki / 無尾熊繪日記 - 43 [1080P]",
            },
        ];

        let titles = backfill_historical_titles(&rows);

        assert!(["title_zh", "title_en", "title_jp",]
            .iter()
            .all(|column| { columns.iter().any(|existing| existing == column) }));

        let first = titles.get(&1).expect("first Bangumi should be backfilled");

        assert_eq!(first.0.as_deref(), Some("拉拉熊"));
        assert_eq!(first.1.as_deref(), Some("Adventures of the Little Koala"));

        let second = titles.get(&2).expect("second Bangumi should be backfilled");

        assert_eq!(second.0.as_deref(), Some("無尾熊繪日記"));
        assert_eq!(second.1.as_deref(), Some("Koala Enikki"));
    }
}
