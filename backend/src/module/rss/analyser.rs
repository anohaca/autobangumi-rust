use std::error::Error;
use std::fmt;

use log::{debug, info, warn};
use regex::Regex;

use crate::module::models::bangumi::Bangumi;
use crate::module::models::rss::RSSItem;
use crate::module::models::torrent::Torrent;
use crate::module::parser::title_parser::{TitleParser, TmdbTitleResult};

use super::engine::{RSSEngine, RssEngineSource, RssRepository};

pub const PARTIAL_PARSE_FILTER: &str = r"\d+-\d+";

pub trait RssTitleParser: Send + Sync {
    fn raw_parser(&self, raw: &str) -> Option<Bangumi>;

    fn parse_episode_number(&self, raw: &str) -> Result<Option<i64>, String>;

    fn mikan_parser(&self, homepage: &str) -> Result<(String, String, Option<String>), String>;

    fn tmdb_parser(
        &self,
        title: &str,
        season: i64,
        language: &str,
        episode_number: Option<i64>,
    ) -> Result<TmdbTitleResult, String>;
}

impl RssTitleParser for TitleParser {
    fn raw_parser(&self, raw: &str) -> Option<Bangumi> {
        TitleParser::raw_parser(self, raw)
    }

    fn parse_episode_number(&self, raw: &str) -> Result<Option<i64>, String> {
        crate::module::parser::analyser::raw_parser::raw_parser(raw)
            .map(|episode| Some(episode.episode))
            .map_err(|error_value| error_value.to_string())
    }

    fn mikan_parser(&self, homepage: &str) -> Result<(String, String, Option<String>), String> {
        TitleParser::mikan_parser(self, homepage).map_err(|error_value| error_value.to_string())
    }

    fn tmdb_parser(
        &self,
        title: &str,
        season: i64,
        language: &str,
        episode_number: Option<i64>,
    ) -> Result<TmdbTitleResult, String> {
        TitleParser::tmdb_parser(self, title, season, language, episode_number)
            .map_err(|error_value| error_value.to_string())
    }
}

pub struct RSSAnalyser<P, S>
where
    P: RssTitleParser,
    S: RssEngineSource,
{
    parser: P,
    source: S,
    language: String,
}

impl<P, S> RSSAnalyser<P, S>
where
    P: RssTitleParser,
    S: RssEngineSource,
{
    pub fn new(parser: P, source: S, language: impl Into<String>) -> Self {
        Self {
            parser,
            source,
            language: language.into(),
        }
    }

    pub fn official_title_parser(
        &self,
        bangumi: &mut Bangumi,
        rss: &RSSItem,
        torrent: &Torrent,
    ) -> Result<(), RssAnalyserError> {
        match rss.parser.as_str() {
            "mikan" => {
                let Some(homepage) = torrent
                    .homepage
                    .as_deref()
                    .filter(|value| !value.is_empty())
                else {
                    // Corresponds to the Python AttributeError handling when
                    // Mikan has no usable homepage information.
                    warn!("[Parser] Mikan torrent has no homepage info.");

                    sanitize_official_title(bangumi);

                    return Ok(());
                };

                match self.parser.mikan_parser(homepage) {
                    Ok((poster_link, official_title, poster_source_link)) => {
                        bangumi.poster_link = Some(poster_link);
                        bangumi.poster_source_link = poster_source_link;
                        bangumi.official_title = official_title;
                    }
                    Err(error) => {
                        // Python catches AttributeError from an incomplete
                        // Mikan page and keeps the raw-parsed bangumi. The
                        // Rust parser exposes that failure as a Result; do
                        // not let one malformed RSS item abort the whole
                        // refresh cycle.
                        warn!("[Parser] Cannot parse Mikan torrent homepage {homepage}: {error}");
                    }
                }
            }

            "tmdb" => {
                let episode = self
                    .parser
                    .parse_episode_number(&torrent.name)
                    .map_err(RssAnalyserError::Parser)?;

                let old_title = bangumi.official_title.clone();

                let (tmdb_title, season, year, poster_link, poster_source_link) = self
                    .parser
                    .tmdb_parser(
                        &bangumi.official_title,
                        bangumi.season,
                        &self.language,
                        episode,
                    )
                    .map_err(RssAnalyserError::Parser)?;

                bangumi.official_title = tmdb_title.clone();

                bangumi.year = year;

                bangumi.season = season;

                bangumi.poster_link = poster_link;

                bangumi.poster_source_link = poster_source_link;

                info!(
                    "[Parser] {} E{} -> {}",
                    old_title,
                    episode
                        .map(|value| { value.to_string() })
                        .unwrap_or_else(|| { "None".to_owned() }),
                    tmdb_title,
                );
            }

            _ => {
                // Feeds such as Nyaa do not expose a provider-specific
                // parser, but their raw title is still enough for TMDB to
                // supply the canonical title, season, year and poster.
                // Without this fallback an `unknown` feed creates a valid
                // download rule with no poster metadata at all.
                if bangumi
                    .poster_link
                    .as_deref()
                    .unwrap_or_default()
                    .is_empty()
                {
                    let episode = self
                        .parser
                        .parse_episode_number(&torrent.name)
                        .ok()
                        .flatten();
                    if let Err(error) = self.enrich_tmdb_metadata(bangumi, episode) {
                        warn!(
                            "[Parser] Cannot enrich unknown RSS title {} with TMDB: {error}",
                            bangumi.title_raw
                        );
                    }
                }
            }
        }

        sanitize_official_title(bangumi);

        Ok(())
    }

    /// Fill provider-independent RSS rules with the metadata that the
    /// `tmdb` parser normally attaches during provider-specific parsing.
    ///
    /// This is also used by the runtime to repair rules created before the
    /// fallback existed, so the operation is deliberately best-effort at the
    /// caller boundary and leaves the original rule intact on a lookup error.
    pub fn enrich_tmdb_metadata(
        &self,
        bangumi: &mut Bangumi,
        episode_number: Option<i64>,
    ) -> Result<(), RssAnalyserError> {
        let (official_title, season, year, poster_link, poster_source_link) = self
            .parser
            .tmdb_parser(
                &bangumi.official_title,
                bangumi.season,
                &self.language,
                episode_number,
            )
            .map_err(RssAnalyserError::Parser)?;

        bangumi.official_title = official_title;
        bangumi.season = season;
        bangumi.year = year;
        if poster_link.is_some() {
            bangumi.poster_link = poster_link;
        }
        if poster_source_link.is_some() {
            bangumi.poster_source_link = poster_source_link;
        }
        sanitize_official_title(bangumi);

        Ok(())
    }

    pub fn get_rss_torrents(
        &self,
        rss_link: &str,
        full_parse: bool,
    ) -> Result<Vec<Torrent>, RssAnalyserError> {
        let filter = if full_parse {
            None
        } else {
            Some(PARTIAL_PARSE_FILTER)
        };

        self.source
            .get_torrents(rss_link, filter)
            .map_err(|error_value| RssAnalyserError::Source(error_value.to_string()))
    }

    pub fn torrents_to_data(
        &self,
        torrents: &[Torrent],
        rss: &RSSItem,
        full_parse: bool,
    ) -> Result<Vec<Bangumi>, RssAnalyserError> {
        let mut new_data: Vec<Bangumi> = Vec::new();

        for torrent in torrents {
            let Some(mut bangumi) = self.parser.raw_parser(&torrent.name) else {
                continue;
            };

            if new_data
                .iter()
                .any(|existing| existing.title_raw == bangumi.title_raw)
            {
                continue;
            }

            self.official_title_parser(&mut bangumi, rss, torrent)?;

            // Aggregate RSS discovery persists these values directly. Keep
            // the source feed on every generated rule so the subsequent
            // refresh can match and download new episodes from that feed.
            bangumi.rss_link = rss.url.clone();

            if !full_parse {
                return Ok(vec![bangumi]);
            }

            info!("[RSS] New bangumi founded: {}", bangumi.official_title);

            new_data.push(bangumi);
        }

        Ok(new_data)
    }

    pub fn torrent_to_data(
        &self,
        torrent: &Torrent,
        rss: &RSSItem,
    ) -> Result<Option<Bangumi>, RssAnalyserError> {
        let Some(mut bangumi) = self.parser.raw_parser(&torrent.name) else {
            return Ok(None);
        };

        self.official_title_parser(&mut bangumi, rss, torrent)?;

        bangumi.rss_link = rss.url.clone();

        Ok(Some(bangumi))
    }

    pub fn rss_to_data<R, ES>(
        &self,
        rss: &RSSItem,
        engine: &mut RSSEngine<R, ES>,
        full_parse: bool,
    ) -> Result<Vec<Bangumi>, RssAnalyserError>
    where
        R: RssRepository,
        ES: RssEngineSource,
    {
        let rss_torrents = self.get_rss_torrents(&rss.url, full_parse)?;
        let mut new_rss_torrents = engine
            .filter_new_torrents(rss_torrents)
            .map_err(|error_value| RssAnalyserError::Engine(error_value.to_string()))?;

        if rss.aggregate && rss.aggregate_deduplicate {
            if let Some(rss_id) = rss.id {
                new_rss_torrents = engine
                    .filter_other_aggregate_duplicates(new_rss_torrents, rss_id)
                    .map_err(|error_value| RssAnalyserError::Engine(error_value.to_string()))?;
            }
        }

        let torrents_to_add = engine
            .match_bangumi_list(&new_rss_torrents, &rss.url)
            .map_err(|error_value| RssAnalyserError::Engine(error_value.to_string()))?;

        if torrents_to_add.is_empty() {
            // A successful source with no new rule still counts as seen for
            // later aggregate sources; source/parser errors return before this
            // point and therefore do not poison the cycle cache.
            if rss.aggregate {
                engine.remember_aggregate_identities(rss.id, &new_rss_torrents);
            }
            debug!("[RSS] No new title has been found.");

            return Ok(Vec::new());
        }

        let new_data = self.torrents_to_data(&torrents_to_add, rss, full_parse)?;

        // Aggregate analysis runs before torrent rows are persisted. Keep the
        // successfully parsed identities in the engine for later aggregate
        // sources in this same refresh cycle.
        if rss.aggregate {
            engine.remember_aggregate_identities(rss.id, &new_rss_torrents);
        }

        if !new_data.is_empty() {
            engine
                .add_bangumi_all(&new_data)
                .map_err(|error_value| RssAnalyserError::Engine(error_value.to_string()))?;
        }

        Ok(new_data)
    }

    pub fn link_to_data(&self, rss: &RSSItem) -> Result<Bangumi, RssAnalyserError> {
        let torrents = self.get_rss_torrents(&rss.url, false)?;

        if torrents.is_empty() {
            return Err(RssAnalyserError::NotAcceptable {
                msg_en: "Cannot find any torrent.".to_owned(),
                msg_zh: "无法找到种子。".to_owned(),
            });
        }

        for torrent in torrents {
            if let Some(data) = self.torrent_to_data(&torrent, rss)? {
                return Ok(data);
            }
        }

        Err(RssAnalyserError::NotAcceptable {
            msg_en: "Cannot parse this link.".to_owned(),
            msg_zh: "无法解析此链接。".to_owned(),
        })
    }
}

fn sanitize_official_title(bangumi: &mut Bangumi) {
    let invalid = Regex::new(r"[/:.\\]").expect("constant title sanitizer regex is valid");

    bangumi.official_title = invalid
        .replace_all(&bangumi.official_title, " ")
        .into_owned();
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RssAnalyserError {
    NotAcceptable { msg_en: String, msg_zh: String },
    Source(String),
    Parser(String),
    Engine(String),
}

impl fmt::Display for RssAnalyserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAcceptable { msg_en, .. } => f.write_str(msg_en),
            Self::Source(error_value) => {
                write!(f, "RSS source error: {error_value}")
            }

            Self::Parser(error_value) => {
                write!(f, "RSS parser error: {error_value}")
            }

            Self::Engine(error_value) => {
                write!(f, "RSS engine error: {error_value}")
            }
        }
    }
}

impl Error for RssAnalyserError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::rss::engine::{BoxError, RssRepository};
    use std::collections::VecDeque;
    use std::io;
    use std::sync::Mutex;

    struct MockParser;

    impl RssTitleParser for MockParser {
        fn raw_parser(&self, raw: &str) -> Option<Bangumi> {
            if raw == "bad" {
                return None;
            }

            Some(Bangumi {
                official_title: raw.to_owned(),

                title_raw: raw.split('#').next().unwrap_or(raw).to_owned(),

                ..Bangumi::default()
            })
        }

        fn parse_episode_number(&self, _raw: &str) -> Result<Option<i64>, String> {
            Ok(Some(3))
        }

        fn mikan_parser(
            &self,
            _homepage: &str,
        ) -> Result<(String, String, Option<String>), String> {
            if _homepage == "missing" {
                return Err("missing Mikan page metadata".to_owned());
            }

            Ok((
                "poster.jpg".to_owned(),
                "Mikan/Title".to_owned(),
                Some("https://mikanani.me/poster.jpg".to_owned()),
            ))
        }

        fn tmdb_parser(
            &self,
            _title: &str,
            _season: i64,
            _language: &str,
            _episode_number: Option<i64>,
        ) -> Result<TmdbTitleResult, String> {
            Ok((
                "TMDB.Title".to_owned(),
                2,
                Some("2024".to_owned()),
                Some("poster".to_owned()),
                Some("source".to_owned()),
            ))
        }
    }

    struct MockSource {
        torrents: Mutex<VecDeque<Vec<Torrent>>>,

        filters: Mutex<Vec<Option<String>>>,
    }

    impl RssEngineSource for MockSource {
        fn get_torrents(&self, _url: &str, filter: Option<&str>) -> Result<Vec<Torrent>, BoxError> {
            self.filters.lock().unwrap().push(filter.map(str::to_owned));

            Ok(self
                .torrents
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_default())
        }
    }

    struct FailOnceSource {
        failed: Mutex<bool>,
        torrents: Vec<Torrent>,
    }

    impl RssEngineSource for FailOnceSource {
        fn get_torrents(
            &self,
            _url: &str,
            _filter: Option<&str>,
        ) -> Result<Vec<Torrent>, BoxError> {
            let mut failed = self.failed.lock().unwrap();
            if !*failed {
                *failed = true;
                return Err(Box::new(io::Error::other("fixture feed failed")));
            }
            Ok(self.torrents.clone())
        }
    }

    #[derive(Default)]
    struct AggregateRepository {
        filter_calls: usize,
        added: Vec<Bangumi>,
        skip_first: bool,
    }

    impl RssRepository for AggregateRepository {
        fn rss_search_id(&mut self, _rss_id: i64) -> Result<Option<RSSItem>, BoxError> {
            Ok(None)
        }

        fn rss_search_active(&mut self) -> Result<Vec<RSSItem>, BoxError> {
            Ok(Vec::new())
        }

        fn torrent_check_new(&mut self, torrents: Vec<Torrent>) -> Result<Vec<Torrent>, BoxError> {
            Ok(torrents)
        }

        fn torrent_filter_other_aggregate_duplicates(
            &mut self,
            torrents: Vec<Torrent>,
            _rss_id: i64,
        ) -> Result<Vec<Torrent>, BoxError> {
            self.filter_calls += 1;
            if self.skip_first {
                Ok(torrents.into_iter().skip(1).collect())
            } else {
                Ok(torrents)
            }
        }

        fn torrent_mark_downloaded(&mut self, _torrent: &mut Torrent) -> Result<(), BoxError> {
            Ok(())
        }

        fn torrent_schedule_retry(&mut self, _torrent: &mut Torrent) -> Result<(), BoxError> {
            Ok(())
        }

        fn torrent_add_all(&mut self, _torrents: &[Torrent]) -> Result<(), BoxError> {
            Ok(())
        }

        fn bangumi_match_torrent(
            &mut self,
            _torrent_name: &str,
        ) -> Result<Option<Bangumi>, BoxError> {
            Ok(None)
        }

        fn bangumi_match_list(
            &mut self,
            torrents: &[Torrent],
            _rss_url: &str,
        ) -> Result<Vec<Torrent>, BoxError> {
            Ok(torrents.to_vec())
        }

        fn bangumi_add_all(&mut self, bangumi: &[Bangumi]) -> Result<(), BoxError> {
            self.added.extend_from_slice(bangumi);
            Ok(())
        }

        fn downloaded_episode_upsert(
            &mut self,
            _episode: crate::module::models::torrent::DownloadedEpisode,
        ) -> Result<(), BoxError> {
            Ok(())
        }
    }

    fn torrent(name: &str) -> Torrent {
        Torrent {
            name: name.to_owned(),

            url: format!("https://example.com/{name}.torrent"),

            ..Torrent::default()
        }
    }

    #[test]
    fn partial_parse_uses_range_filter() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::from([Vec::new()])),

                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );

        analyser.get_rss_torrents("rss", false).unwrap();

        assert_eq!(
            analyser.source.filters.lock().unwrap().as_slice(),
            &[Some(r"\d+-\d+".to_owned(),),]
        );
    }

    #[test]
    fn full_parse_uses_default_source_filter() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::from([Vec::new()])),

                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );

        analyser.get_rss_torrents("rss", true).unwrap();

        assert_eq!(analyser.source.filters.lock().unwrap().as_slice(), &[None]);
    }

    #[test]
    fn torrents_to_data_deduplicates_title_raw() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::new()),

                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );

        let rss = RSSItem {
            parser: "unknown".to_owned(),

            ..RSSItem::default()
        };

        let result = analyser
            .torrents_to_data(
                &[torrent("Anime#1"), torrent("Anime#2"), torrent("Other")],
                &rss,
                true,
            )
            .unwrap();

        assert_eq!(result.len(), 2);

        assert_eq!(result[0].title_raw, "Anime");

        assert_eq!(result[0].rss_link, rss.url);

        assert_eq!(result[1].title_raw, "Other");

        assert_eq!(result[1].rss_link, rss.url);
    }

    #[test]
    fn partial_parse_returns_first_unique_title() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::new()),

                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );

        let rss = RSSItem {
            parser: "unknown".to_owned(),

            ..RSSItem::default()
        };

        let result = analyser
            .torrents_to_data(&[torrent("First"), torrent("Second")], &rss, false)
            .unwrap();

        assert_eq!(result.len(), 1);

        assert_eq!(result[0].title_raw, "First");

        assert_eq!(result[0].rss_link, rss.url);
    }

    #[test]
    fn aggregate_deduplication_is_applied_only_when_enabled() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::from([vec![torrent("First"), torrent("Second")]])),
                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );
        let mut engine = RSSEngine::new(
            AggregateRepository {
                skip_first: true,
                ..AggregateRepository::default()
            },
            MockSource {
                torrents: Mutex::new(VecDeque::new()),
                filters: Mutex::new(Vec::new()),
            },
        );
        let rss = RSSItem {
            id: Some(2),
            aggregate: true,
            aggregate_deduplicate: true,
            parser: "unknown".to_owned(),
            ..RSSItem::default()
        };

        let result = analyser.rss_to_data(&rss, &mut engine, true).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(engine.repository().filter_calls, 1);

        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::from([vec![torrent("First"), torrent("Second")]])),
                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );
        let mut engine = RSSEngine::new(
            AggregateRepository {
                skip_first: true,
                ..AggregateRepository::default()
            },
            MockSource {
                torrents: Mutex::new(VecDeque::new()),
                filters: Mutex::new(Vec::new()),
            },
        );
        let rss = RSSItem {
            id: Some(2),
            aggregate: true,
            aggregate_deduplicate: false,
            parser: "unknown".to_owned(),
            ..RSSItem::default()
        };
        let result = analyser.rss_to_data(&rss, &mut engine, true).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(engine.repository().filter_calls, 0);
    }

    #[test]
    fn aggregate_analyser_deduplicates_sources_before_torrent_rows_exist() {
        let mut first_torrent = torrent("First source");
        first_torrent.url =
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".to_owned();
        let first_analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::from([vec![first_torrent]])),
                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );
        let mut engine = RSSEngine::new(
            AggregateRepository::default(),
            MockSource {
                torrents: Mutex::new(VecDeque::new()),
                filters: Mutex::new(Vec::new()),
            },
        );

        let first = RSSItem {
            id: Some(1),
            aggregate: true,
            aggregate_deduplicate: false,
            parser: "unknown".to_owned(),
            ..RSSItem::default()
        };
        assert_eq!(
            first_analyser
                .rss_to_data(&first, &mut engine, true)
                .unwrap()
                .len(),
            1
        );

        let mut duplicate = torrent("Second source duplicate");
        duplicate.url =
            "magnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567&dn=rewritten".to_owned();
        let fresh = torrent("Second source fresh");
        let second_analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::from([vec![duplicate, fresh]])),
                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );
        let second = RSSItem {
            id: Some(2),
            aggregate: true,
            aggregate_deduplicate: true,
            parser: "unknown".to_owned(),
            ..RSSItem::default()
        };

        let result = second_analyser
            .rss_to_data(&second, &mut engine, true)
            .unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].title_raw, "Second source fresh");
    }

    #[test]
    fn failed_aggregate_source_does_not_poison_same_cycle_cache() {
        let mut duplicate = torrent("failed-source duplicate");
        duplicate.url = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".to_owned();
        let fresh = torrent("new-source fresh");
        let analyser = RSSAnalyser::new(
            MockParser,
            FailOnceSource {
                failed: Mutex::new(false),
                torrents: vec![duplicate, fresh],
            },
            "zh",
        );
        let mut engine = RSSEngine::new(
            AggregateRepository::default(),
            MockSource {
                torrents: Mutex::new(VecDeque::new()),
                filters: Mutex::new(Vec::new()),
            },
        );
        let first = RSSItem {
            id: Some(1),
            aggregate: true,
            aggregate_deduplicate: false,
            parser: "unknown".to_owned(),
            ..RSSItem::default()
        };
        assert!(analyser.rss_to_data(&first, &mut engine, true).is_err());

        let second = RSSItem {
            id: Some(2),
            aggregate: true,
            aggregate_deduplicate: true,
            parser: "unknown".to_owned(),
            ..RSSItem::default()
        };
        let result = analyser.rss_to_data(&second, &mut engine, true).unwrap();
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn mikan_parser_sets_poster_title_and_sanitizes() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::new()),
                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );

        let rss = RSSItem {
            parser: "mikan".to_owned(),

            ..RSSItem::default()
        };

        let torrent = Torrent {
            homepage: Some("https://mikan".to_owned()),

            ..torrent("Anime")
        };

        let mut bangumi = Bangumi::default();

        analyser
            .official_title_parser(&mut bangumi, &rss, &torrent)
            .unwrap();

        assert_eq!(bangumi.official_title, "Mikan Title");

        assert_eq!(bangumi.poster_link.as_deref(), Some("poster.jpg"));

        assert_eq!(
            bangumi.poster_source_link.as_deref(),
            Some("https://mikanani.me/poster.jpg")
        );
    }

    #[test]
    fn incomplete_mikan_page_keeps_raw_bangumi_instead_of_aborting_refresh() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::new()),
                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );

        let rss = RSSItem {
            parser: "mikan".to_owned(),
            ..RSSItem::default()
        };
        let torrent = Torrent {
            homepage: Some("missing".to_owned()),
            ..torrent("Anime")
        };
        let mut bangumi = Bangumi::default();

        analyser
            .official_title_parser(&mut bangumi, &rss, &torrent)
            .unwrap();

        assert_eq!(bangumi.official_title, "official_title");
        assert!(bangumi.poster_link.is_none());
    }

    #[test]
    fn unknown_rss_falls_back_to_tmdb_metadata() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::new()),
                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );
        let rss = RSSItem {
            parser: "unknown".to_owned(),
            ..RSSItem::default()
        };
        let mut bangumi = Bangumi {
            official_title: "Raw title".to_owned(),
            title_raw: "Raw title".to_owned(),
            ..Bangumi::default()
        };

        analyser
            .official_title_parser(&mut bangumi, &rss, &torrent("Raw title - 03"))
            .unwrap();

        assert_eq!(bangumi.official_title, "TMDB Title");
        assert_eq!(bangumi.season, 2);
        assert_eq!(bangumi.year.as_deref(), Some("2024"));
        assert_eq!(bangumi.poster_link.as_deref(), Some("poster"));
        assert_eq!(bangumi.poster_source_link.as_deref(), Some("source"));
    }

    #[test]
    fn tmdb_parser_updates_metadata() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::new()),
                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );

        let rss = RSSItem {
            parser: "tmdb".to_owned(),

            ..RSSItem::default()
        };

        let mut bangumi = Bangumi {
            official_title: "Old".to_owned(),

            season: 1,

            ..Bangumi::default()
        };

        analyser
            .official_title_parser(&mut bangumi, &rss, &torrent("Anime"))
            .unwrap();

        assert_eq!(bangumi.official_title, "TMDB Title");

        assert_eq!(bangumi.season, 2);

        assert_eq!(bangumi.year.as_deref(), Some("2024"));
    }

    #[test]
    fn link_without_torrents_returns_406() {
        let analyser = RSSAnalyser::new(
            MockParser,
            MockSource {
                torrents: Mutex::new(VecDeque::from([Vec::new()])),

                filters: Mutex::new(Vec::new()),
            },
            "zh",
        );

        let error = analyser.link_to_data(&RSSItem::default()).unwrap_err();
        assert!(matches!(error, RssAnalyserError::NotAcceptable { .. }));
    }

    #[test]
    fn source_errors_are_explicit() {
        struct FailedSource;

        impl RssEngineSource for FailedSource {
            fn get_torrents(
                &self,
                _url: &str,
                _filter: Option<&str>,
            ) -> Result<Vec<Torrent>, BoxError> {
                Err(Box::new(io::Error::other("offline")))
            }
        }

        let analyser = RSSAnalyser::new(MockParser, FailedSource, "zh");

        assert!(matches!(
            analyser.get_rss_torrents("rss", true,),
            Err(RssAnalyserError::Source(_))
        ));
    }
}
