use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Local, NaiveDate};
use log::{info, warn};
use regex::Regex;
use reqwest::blocking::Client;
use serde_json::{json, Map, Value};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use unicode_normalization::UnicodeNormalization;

use crate::module::models::bangumi::Bangumi;

pub use crate::module::utils::BoxError;

pub const CACHE_PATH: &str = "data/ani-rss-metadata-cache.json";

pub const SUCCESS_TTL: i64 = 30 * 86_400;

pub const FAILURE_TTL: i64 = 6 * 3_600;

pub const ANI_RSS_TIMEOUT_SECS: u64 = 8;

pub const ANI_RSS_MATCH_VERSION: i64 = 2;

pub const ANI_RSS_DEFAULT_ORIGIN: &str = "http://192.168.64.1:7789";

pub const ANI_RSS_REQUEST_ATTEMPTS: usize = 2;

pub const ANI_RSS_RETRY_DELAY: Duration = Duration::from_millis(700);

pub const TMDB_QUERY_ATTEMPTS: usize = 2;

pub const TMDB_RETRY_DELAY: Duration = Duration::from_millis(800);

pub const MAX_REFRESH_CONCURRENCY: usize = 2;

static CACHE_LOCK: StdMutex<()> = StdMutex::new(());

static REFRESH_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

static TMDB_ID_PATTERN: OnceLock<Regex> = OnceLock::new();

static YEAR_PATTERN: OnceLock<Regex> = OnceLock::new();

static SEASON_PATTERN: OnceLock<Regex> = OnceLock::new();

static SEPARATOR_PATTERN: OnceLock<Regex> = OnceLock::new();

fn refresh_lock() -> &'static tokio::sync::Mutex<()> {
    REFRESH_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Explicit replacement for the two Python Database usages:
///
/// - `database.bangumi.search_all()`
/// - `database.downloaded_episode.latest_all()`
///
/// No unprovided Database implementation or SQLModel session is assumed.
pub trait AniRssRepository: Send + Sync {
    fn search_all(&self) -> Result<Vec<Bangumi>, BoxError>;

    fn latest_downloaded_episodes(&self) -> Result<HashMap<i64, f64>, BoxError>;
}

/// Typed representation of the subset returned by Python `tmdb_parser` that
/// this integration actually consumes.
#[derive(Debug, Clone, PartialEq)]
pub struct TmdbInfo {
    pub id: i64,
    pub title: String,
    pub original_title: String,
    pub season: Vec<TmdbSeason>,
    pub score: Option<f64>,
    pub poster_link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmdbSeason {
    pub season_number: i64,
    pub air_date: Option<String>,
    pub episode_count: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmdbSeasonDetails {
    pub episodes: Vec<TmdbEpisode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmdbEpisode {
    pub air_date: Option<String>,
}

/// Explicit replacement for:
///
/// - `tmdb_parser(title, "zh", test=True)`
/// - `tmdb_season_parser(id, season, "zh")`
pub trait TmdbMetadataSource: Send + Sync {
    fn search(&self, title: &str, language: &str, test: bool)
        -> Result<Option<TmdbInfo>, BoxError>;

    fn season(
        &self,
        tmdb_id: i64,
        season: i64,
        language: &str,
    ) -> Result<Option<TmdbSeasonDetails>, BoxError>;
}

/// Explicit clock abstraction.
///
/// Python calls `date.today()` and `time.time()` at several different points.
/// Injecting this trait preserves that behavior while making TTL/date tests
/// deterministic.
pub trait Clock: Send + Sync {
    fn unix_time(&self) -> i64;

    fn today(&self) -> NaiveDate;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn unix_time(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(duration) => i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),

            Err(error) => -i64::try_from(error.duration().as_secs()).unwrap_or(i64::MAX),
        }
    }

    fn today(&self) -> NaiveDate {
        Local::now().date_naive()
    }
}

/// ANI-RSS API abstraction.
///
/// Production uses `ReqwestAniRssApi`. Unit tests can inject an in-memory
/// implementation and never access the network.
pub trait AniRssApi: Send + Sync {
    fn post(&self, path: &str) -> Result<Value, AniRssError>;
}

pub struct ReqwestAniRssApi {
    client: Client,
    origin: String,
}

impl ReqwestAniRssApi {
    pub fn from_env() -> Result<Self, AniRssError> {
        Self::new(AniRssMetadataCache::ani_rss_origin())
    }

    pub fn new(origin: impl Into<String>) -> Result<Self, AniRssError> {
        let client = Client::builder()
            // Python:
            // `session.trust_env = False`
            //
            // Avoid HTTP(S)_PROXY environment configuration here.
            .no_proxy()
            .timeout(Duration::from_secs(ANI_RSS_TIMEOUT_SECS))
            .build()
            .map_err(AniRssError::Request)?;

        Ok(Self {
            client,
            origin: origin.into().trim_end_matches('/').to_owned(),
        })
    }

    fn post_once(&self, path: &str) -> Result<Value, AniRssError> {
        let url = format!("{}/api/{}", self.origin, path.trim_start_matches('/'),);

        let response = self
            .client
            .post(url)
            .send()
            .map_err(AniRssError::Request)?
            .error_for_status()
            .map_err(AniRssError::Request)?;

        let payload: Value = response.json().map_err(AniRssError::Request)?;

        if !payload.is_object() {
            return Err(AniRssError::InvalidData(
                "ANI-RSS response must be a JSON object".to_owned(),
            ));
        }

        let code = python_int_or_zero(payload.get("code")).map_err(AniRssError::InvalidCode)?;

        if !(200..300).contains(&code) {
            let message = payload
                .get("message")
                .filter(|value| value_truthy(Some(value)))
                .map(json_value_string)
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "ANI-RSS request failed".to_owned());

            // Python raises LookupError here. That exception is deliberately
            // outside its retry exception tuple.
            return Err(AniRssError::Lookup(message));
        }

        Ok(payload.get("data").cloned().unwrap_or(Value::Null))
    }
}

impl AniRssApi for ReqwestAniRssApi {
    fn post(&self, path: &str) -> Result<Value, AniRssError> {
        let mut last_error: Option<AniRssError> = None;

        for attempt in 0..ANI_RSS_REQUEST_ATTEMPTS {
            match self.post_once(path) {
                Ok(data) => {
                    return Ok(data);
                }

                Err(error) if error.ani_rss_retryable() => {
                    last_error = Some(error);

                    if attempt == 0 {
                        thread::sleep(ANI_RSS_RETRY_DELAY);
                    }
                }

                Err(error) => {
                    return Err(error);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            AniRssError::InvalidData("ANI-RSS request failed without an error".to_owned())
        }))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AniRssVerified {
    pub bgm_id: i64,
    pub bgm_name: String,
    pub score: f64,
    pub current_episode_number: i64,
    pub total_episode_number: i64,
    pub matched_by: String,
}

/// Rust equivalent of the Python class.
///
/// Python used classmethods plus global Database/parser/network dependencies.
/// Rust stores those dependencies explicitly. This prevents module import from
/// doing network, file or database work and makes all integrations testable.
#[derive(Clone)]
pub struct AniRssMetadataCache {
    cache_path: PathBuf,
    repository: Arc<dyn AniRssRepository>,
    tmdb: Arc<dyn TmdbMetadataSource>,
    ani_rss: Arc<dyn AniRssApi>,
    clock: Arc<dyn Clock>,
}

impl AniRssMetadataCache {
    /// Production constructor using the original cache path and ANI-RSS HTTP
    /// transport. Database/TMDB implementations remain explicit.
    pub fn new(
        repository: Arc<dyn AniRssRepository>,
        tmdb: Arc<dyn TmdbMetadataSource>,
    ) -> Result<Self, AniRssError> {
        let ani_rss = ReqwestAniRssApi::from_env()?;

        Ok(Self {
            cache_path: PathBuf::from(CACHE_PATH),
            repository,
            tmdb,
            ani_rss: Arc::new(ani_rss),
            clock: Arc::new(SystemClock),
        })
    }

    /// Fully explicit constructor for tests and custom integrations.
    #[cfg(test)]
    pub fn with_dependencies(
        cache_path: impl Into<PathBuf>,
        repository: Arc<dyn AniRssRepository>,
        tmdb: Arc<dyn TmdbMetadataSource>,
        ani_rss: Arc<dyn AniRssApi>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            cache_path: cache_path.into(),
            repository,
            tmdb,
            ani_rss,
            clock,
        }
    }

    /// Python `_normalize`.
    pub fn normalize(value: &str) -> String {
        let mut text = value.nfkc().collect::<String>().to_lowercase();

        let tmdb_id = TMDB_ID_PATTERN.get_or_init(|| {
            Regex::new(r"\[(?:tmdbid=)?\d+\]").expect("constant TMDB id regex is valid")
        });

        let year = YEAR_PATTERN.get_or_init(|| {
            Regex::new(r"\((?:19|20)\d{2}\)").expect("constant year regex is valid")
        });

        let season = SEASON_PATTERN.get_or_init(|| {
            Regex::new(r"(?:season|part|第)\s*[0-9ivx]+\s*(?:季|部)?")
                .expect("constant season regex is valid")
        });

        let separators = SEPARATOR_PATTERN.get_or_init(|| {
            Regex::new(r#"[\s\-_:~!,.'"：·・～！？，。]"#)
                .expect("constant separator regex is valid")
        });

        text = tmdb_id.replace_all(&text, "").into_owned();

        text = year.replace_all(&text, "").into_owned();

        text = season.replace_all(&text, "").into_owned();

        separators.replace_all(&text, "").into_owned()
    }

    /// Python `_rule_key`.
    pub fn rule_key(rule: &Bangumi) -> String {
        let id = rule
            .id
            .map(|value| value.to_string())
            // Python `str(None)`.
            .unwrap_or_else(|| "None".to_owned());

        let season = if rule.season == 0 { 1 } else { rule.season };

        format!(
            "{}:{}:{}:{}:{}",
            id,
            Self::normalize(&rule.official_title,),
            Self::normalize(&rule.title_raw,),
            season,
            rule.year.as_deref().unwrap_or(""),
        )
    }

    /// Python `_ani_rss_origin`.
    pub fn ani_rss_origin() -> String {
        std::env::var("ANI_RSS_ORIGIN")
            .unwrap_or_else(|_| ANI_RSS_DEFAULT_ORIGIN.to_owned())
            .trim_end_matches('/')
            .to_owned()
    }

    /// Python `_exact_candidate`.
    pub fn exact_candidate(
        candidates: &Value,
        field: &str,
        expected: &str,
        season: i64,
    ) -> Option<Value> {
        let candidates = candidates.as_array()?;

        let exact = candidates
            .iter()
            .filter(|candidate| {
                candidate
                    .get(field)
                    .map(json_value_string)
                    .unwrap_or_default()
                    == expected
            })
            .collect::<Vec<_>>();

        if exact.is_empty() {
            return None;
        }

        exact
            .iter()
            .find(|candidate| candidate_season(candidate) == season)
            .copied()
            .or_else(|| exact.first().copied())
            .cloned()
    }

    /// Python `_query_ani_rss`.
    #[cfg(test)]
    pub fn query_ani_rss(
        &self,
        rule: &Bangumi,
        jp_title: &str,
    ) -> Result<AniRssVerified, AniRssError> {
        query_ani_rss_with(self.ani_rss.as_ref(), rule, jp_title)
    }

    /// Python `_load`.
    pub fn load_cache(&self) -> Result<Value, AniRssError> {
        Self::load_cache_from(&self.cache_path)
    }

    /// Testable/path-explicit form of `_load`.
    pub fn load_cache_from(path: &Path) -> Result<Value, AniRssError> {
        let _guard = CACHE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        match fs::read_to_string(path) {
            Ok(text) => {
                match serde_json::from_str(&text) {
                    Ok(value) => Ok(value),

                    // Python catches JSONDecodeError and returns
                    // {"entries": {}}.
                    Err(_) => Ok(empty_cache()),
                }
            }

            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(empty_cache()),

            Err(error) => Err(AniRssError::Io(error)),
        }
    }

    /// Testable/path-explicit form of `_save`.
    pub fn save_cache_to(path: &Path, cache: &Value) -> Result<(), AniRssError> {
        let _guard = CACHE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(AniRssError::Io)?;
            }
        }

        // Python Path.with_suffix(".tmp"):
        // ani-rss-metadata-cache.json
        // -> ani-rss-metadata-cache.tmp
        let temporary = path.with_extension("tmp");

        // serde_json compact output is equivalent to
        // separators=(",", ":"). serde_json writes UTF-8 rather than
        // forcing non-ASCII to \uXXXX, matching ensure_ascii=False.
        let encoded = serde_json::to_vec(cache).map_err(AniRssError::Json)?;

        fs::write(&temporary, encoded).map_err(AniRssError::Io)?;

        replace_file(&temporary, path)
    }

    /// Python `_query_rule`.
    #[cfg(test)]
    pub fn query_rule(&self, rule: &Bangumi) -> Result<Map<String, Value>, AniRssError> {
        query_rule_with(
            self.tmdb.as_ref(),
            self.ani_rss.as_ref(),
            self.clock.as_ref(),
            rule,
        )
    }

    /// Same retry behavior with an injected sleeper for deterministic tests.
    #[cfg(test)]
    pub fn query_with_retry_using<S>(
        &self,
        rule: &Bangumi,
        sleep: S,
    ) -> Result<Map<String, Value>, AniRssError>
    where
        S: FnMut(Duration),
    {
        query_with_retry_with_sleep(
            self.tmdb.as_ref(),
            self.ani_rss.as_ref(),
            self.clock.as_ref(),
            rule,
            sleep,
        )
    }

    /// Python `get_all(force=False)`.
    ///
    /// Differences forced by Rust:
    ///
    /// - Database access is represented by AniRssRepository.
    /// - TMDB parser calls are represented by TmdbMetadataSource.
    /// - ANI-RSS HTTP is represented by AniRssApi.
    /// - the returned Python dict is represented as serde_json::Value.
    ///
    /// Cache TTL, two-at-a-time refreshes, notFound caching, downloaded
    /// episode overlay and result field names remain unchanged.
    pub async fn get_all(&self, force: bool) -> Result<Value, AniRssError> {
        let _refresh_guard = refresh_lock().lock().await;

        let rules = self
            .repository
            .search_all()
            .map_err(|error| AniRssError::Repository(error.to_string()))?;

        let rule_payloads = rules
            .iter()
            .map(|rule| serde_json::to_value(rule).map_err(AniRssError::Json))
            .collect::<Result<Vec<_>, _>>()?;

        let mut cache = self.load_cache()?;

        ensure_cache_shape(&mut cache)?;

        let now = self.clock.unix_time();

        let mut missing: Vec<(Bangumi, String)> = Vec::new();

        {
            let entries = entries_object(&cache)?;

            for rule in &rules {
                let key = Self::rule_key(rule);

                let entry = entries.get(&key);

                if force || entry_needs_refresh(entry, now)? {
                    missing.push((rule.clone(), key));
                }
            }
        }

        let missing_len = missing.len();

        info!(
            "[TMDB Calendar] {} rules, {} cache hits, {} to refresh",
            rules.len(),
            rules.len().saturating_sub(missing_len,),
            missing_len,
        );

        let shared_cache = Arc::new(StdMutex::new(cache));

        let semaphore = Arc::new(Semaphore::new(MAX_REFRESH_CONCURRENCY));

        let mut tasks = JoinSet::new();

        for (rule, key) in missing {
            let permit = Arc::clone(&semaphore)
                .acquire_owned()
                .await
                .map_err(|error| AniRssError::Join(error.to_string()))?;

            let tmdb = Arc::clone(&self.tmdb);

            let ani_rss = Arc::clone(&self.ani_rss);

            let clock = Arc::clone(&self.clock);

            let cache = Arc::clone(&shared_cache);

            let cache_path = self.cache_path.clone();

            let official_title = rule.official_title.clone();

            tasks.spawn(async move {
                let _permit = permit;

                let query_rule = rule.clone();

                let tmdb_for_query = Arc::clone(&tmdb);

                let ani_for_query = Arc::clone(&ani_rss);

                let clock_for_query = Arc::clone(&clock);

                let query = tokio::task::spawn_blocking(move || {
                    query_with_retry_with_sleep(
                        tmdb_for_query.as_ref(),
                        ani_for_query.as_ref(),
                        clock_for_query.as_ref(),
                        &query_rule,
                        thread::sleep,
                    )
                })
                .await
                .map_err(|error| AniRssError::Join(error.to_string()))?;

                let metadata = match query {
                    Ok(metadata) => metadata,

                    Err(error) => {
                        warn!("[TMDB Calendar] {} -> 未匹配 ({})", official_title, error,);

                        let mut metadata = Map::new();

                        metadata.insert("notFound".to_owned(), Value::Bool(true));

                        metadata.insert("error".to_owned(), Value::String(error.to_string()));

                        metadata.insert("cachedAt".to_owned(), json!(clock.unix_time()));

                        metadata
                    }
                };

                {
                    let mut cache = cache
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());

                    let entries = entries_object_mut(&mut cache)?;

                    entries.insert(key, Value::Object(metadata));

                    // Python saves after each refreshed rule.
                    AniRssMetadataCache::save_cache_to(&cache_path, &cache)?;
                }

                Ok::<(), AniRssError>(())
            });
        }

        while let Some(result) = tasks.join_next().await {
            result.map_err(|error| AniRssError::Join(error.to_string()))??;
        }

        let cache = shared_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();

        let downloaded_episodes = self
            .repository
            .latest_downloaded_episodes()
            .map_err(|error| AniRssError::Repository(error.to_string()))?;

        let entries = entries_object(&cache)?;

        let mut items = Vec::with_capacity(rules.len());

        for (rule, payload) in rules.iter().zip(rule_payloads.into_iter()) {
            let key = Self::rule_key(rule);

            let mut metadata = match entries.get(&key) {
                Some(Value::Object(metadata)) => metadata.clone(),

                Some(_) => {
                    return Err(AniRssError::InvalidCache(format!(
                        "cache entry {key:?} is not an object"
                    )));
                }

                None => Map::new(),
            };

            if let Some(rule_id) = rule.id {
                if let Some(downloaded_episode) = downloaded_episodes.get(&rule_id) {
                    metadata.insert(
                        "downloadedEpisodeNumber".to_owned(),
                        json!(downloaded_episode),
                    );

                    let current = value_to_f64(metadata.get("currentEpisodeNumber")).unwrap_or(0.0);

                    metadata.insert(
                        "currentEpisodeNumber".to_owned(),
                        json!(current.max(*downloaded_episode,)),
                    );
                }
            }

            items.push(json!({
                "rule": payload,
                "metadata":
                    Value::Object(
                        metadata,
                    ),
            }));
        }

        let resolved = items
            .iter()
            .filter(|item| {
                !value_truthy(
                    item.get("metadata")
                        .and_then(|metadata| metadata.get("notFound")),
                )
            })
            .count();

        let result = json!({
            "items": items,
            "cached":
                rules.len()
                    .saturating_sub(
                        missing_len,
                    ),
            "refreshed":
                missing_len,
            "updatedAt":
                self.clock
                    .unix_time(),
        });

        info!(
            "[TMDB Calendar] Ready: {} items ({} resolved)",
            rules.len(),
            resolved,
        );

        Ok(result)
    }
}

fn query_ani_rss_with(
    api: &dyn AniRssApi,
    rule: &Bangumi,
    jp_title: &str,
) -> Result<AniRssVerified, AniRssError> {
    let season = if rule.season == 0 { 1 } else { rule.season };

    let chinese_title = rule.official_title.clone();

    let candidates = api.post(&format!(
        "searchBgm?name={}",
        quote_like_requests(&chinese_title,),
    ))?;

    let mut selected =
        AniRssMetadataCache::exact_candidate(&candidates, "nameCn", &chinese_title, season);

    let mut matched_by = "中文".to_owned();

    if selected.is_none() && !jp_title.is_empty() {
        let candidates = api.post(&format!(
            "searchBgm?name={}",
            quote_like_requests(jp_title,),
        ))?;

        selected = AniRssMetadataCache::exact_candidate(&candidates, "name", jp_title, season);

        matched_by = "日文".to_owned();
    }

    let selected = selected.ok_or_else(|| AniRssError::Lookup("ANI-RSS not found".to_owned()))?;

    let bgm_id = selected
        .get("id")
        .and_then(|value| value_to_i64(Some(value)))
        .ok_or_else(|| {
            AniRssError::InvalidData("ANI-RSS selected candidate has no valid id".to_owned())
        })?;

    let detail = api.post(&format!(
        "getAniBySubjectId?id={}",
        quote_like_requests(&bgm_id.to_string(),),
    ))?;

    Ok(AniRssVerified {
        bgm_id,

        bgm_name: selected
            .get("name")
            .map(json_value_string)
            .unwrap_or_default(),

        score: value_to_f64(detail.get("score")).unwrap_or(0.0),

        current_episode_number: value_to_i64(detail.get("currentEpisodeNumber")).unwrap_or(0),

        total_episode_number: value_to_i64(detail.get("totalEpisodeNumber")).unwrap_or(0),

        matched_by,
    })
}

fn verify_with_ani_rss_with(
    api: &dyn AniRssApi,
    clock: &dyn Clock,
    mut metadata: Map<String, Value>,
    rule: &Bangumi,
) -> Result<Map<String, Value>, AniRssError> {
    let total = value_to_i64(metadata.get("totalEpisodeNumber")).unwrap_or(0);

    let score = value_to_f64(metadata.get("score")).unwrap_or(0.0);

    if total >= 12 && score > 0.0 {
        return Ok(metadata);
    }

    let jp_title = metadata
        .get("jpTitle")
        .map(json_value_string)
        .unwrap_or_default();

    let verified = query_ani_rss_with(api, rule, &jp_title)?;

    metadata.insert("bgmId".to_owned(), json!(verified.bgm_id));

    metadata.insert(
        "bgmName".to_owned(),
        Value::String(verified.bgm_name.clone()),
    );

    metadata.insert(
        "aniRssMatchedBy".to_owned(),
        Value::String(verified.matched_by.clone()),
    );

    if score <= 0.0 && verified.score > 0.0 {
        metadata.insert(
            "score".to_owned(),
            json!(round_one_decimal(verified.score,)),
        );
    }

    if total < 12 && verified.total_episode_number > 0 {
        metadata.insert(
            "totalEpisodeNumber".to_owned(),
            json!(verified.total_episode_number),
        );
    }

    metadata.insert("aniRssCheckedAt".to_owned(), json!(clock.unix_time()));

    metadata.insert(
        "aniRssMatchVersion".to_owned(),
        json!(ANI_RSS_MATCH_VERSION),
    );

    info!(
        "[Calendar] ANI-RSS verified by {}: {} | episodes {} -> {} | score {} -> {}",
        verified.matched_by,
        rule.official_title,
        if total == 0 {
            "未知".to_owned()
        } else {
            total.to_string()
        },
        metadata
            .get("totalEpisodeNumber",)
            .map(json_value_string,)
            .filter(|value| { value != "0" && value != "null" })
            .unwrap_or_else(|| { "未知".to_owned() }),
        if score == 0.0 {
            "无".to_owned()
        } else {
            score.to_string()
        },
        metadata
            .get("score")
            .map(json_value_string,)
            .filter(|value| { value != "0" && value != "0.0" && value != "null" })
            .unwrap_or_else(|| { "无".to_owned() }),
    );

    Ok(metadata)
}

fn query_rule_with(
    tmdb: &dyn TmdbMetadataSource,
    ani_rss: &dyn AniRssApi,
    clock: &dyn Clock,
    rule: &Bangumi,
) -> Result<Map<String, Value>, AniRssError> {
    let info = tmdb
        .search(&rule.official_title, "zh", true)
        .map_err(|error| AniRssError::External(error.to_string()))?
        .ok_or_else(|| AniRssError::Lookup("not found".to_owned()))?;

    let season_number = if rule.season == 0 { 1 } else { rule.season };

    // Keep the Python calendar contract: the rule season must have its own
    // TMDB air date. Candidate disambiguation by episode air date already
    // happens inside tmdb_parser; silently substituting another season here
    // would hide an incorrect RSS season instead of repairing the rule.
    let season = info
        .season
        .iter()
        .find(|item| item.season_number == season_number);

    let release_date = season
        .and_then(|season| season.air_date.as_deref())
        .unwrap_or("");

    if release_date.is_empty() {
        return Err(AniRssError::Lookup(format!(
            "TMDB season {} has no air date",
            season_number
        )));
    }

    let parsed = parse_iso_date(release_date)?;

    let season_details = tmdb
        .season(info.id, season_number, "zh")
        .map_err(|error| AniRssError::External(error.to_string()))?
        .unwrap_or_else(|| TmdbSeasonDetails {
            episodes: Vec::new(),
        });

    let today = clock.today();

    let mut aired_episode_count = 0_i64;

    for episode in &season_details.episodes {
        let Some(air_date) = episode.air_date.as_deref().filter(|date| !date.is_empty()) else {
            continue;
        };

        let date = parse_iso_date(air_date)?;

        if date <= today {
            aired_episode_count += 1;
        }
    }

    // Python:
    // `(season or {}).get("episode_count") or len(episodes) or 0`
    let tmdb_episode_count = season.and_then(|season| season.episode_count).unwrap_or(0);

    let total_episode_count = if tmdb_episode_count != 0 {
        tmdb_episode_count
    } else {
        i64::try_from(season_details.episodes.len()).unwrap_or(i64::MAX)
    };

    let week_label = match parsed.weekday().num_days_from_monday() {
        0 => "星期一",
        1 => "星期二",
        2 => "星期三",
        3 => "星期四",
        4 => "星期五",
        5 => "星期六",
        6 => "星期日",
        _ => unreachable!(),
    };

    info!(
        "[TMDB Calendar] {} -> {} | {} | TMDB S{} {}",
        rule.official_title, info.title, week_label, season_number, release_date,
    );

    let score = round_one_decimal(info.score.unwrap_or(0.0));

    let mut metadata = Map::new();

    metadata.insert("tmdbId".to_owned(), Value::String(info.id.to_string()));

    metadata.insert("title".to_owned(), Value::String(info.title));

    metadata.insert("jpTitle".to_owned(), Value::String(info.original_title));

    metadata.insert("season".to_owned(), json!(season_number));

    metadata.insert("score".to_owned(), json!(score));

    metadata.insert(
        "currentEpisodeNumber".to_owned(),
        json!(aired_episode_count),
    );

    metadata.insert(
        "totalEpisodeNumber".to_owned(),
        if total_episode_count != 0 {
            json!(total_episode_count)
        } else {
            Value::Null
        },
    );

    metadata.insert(
        "image".to_owned(),
        Value::String(info.poster_link.unwrap_or_default()),
    );

    metadata.insert(
        "releaseDate".to_owned(),
        Value::String(release_date.to_owned()),
    );

    metadata.insert("weekLabel".to_owned(), Value::String(week_label.to_owned()));

    metadata.insert("cachedAt".to_owned(), json!(clock.unix_time()));

    if total_episode_count < 12 || score == 0.0 {
        match verify_with_ani_rss_with(ani_rss, clock, metadata.clone(), rule) {
            Ok(verified) => {
                metadata = verified;
            }

            Err(error) => {
                metadata.insert("aniRssCheckedAt".to_owned(), json!(clock.unix_time()));

                metadata.insert(
                    "aniRssMatchVersion".to_owned(),
                    json!(ANI_RSS_MATCH_VERSION),
                );

                metadata.insert("aniRssError".to_owned(), Value::String(error.to_string()));

                warn!(
                    "[Calendar] ANI-RSS verification failed: {} ({})",
                    rule.official_title, error,
                );
            }
        }
    }

    Ok(metadata)
}

fn query_with_retry_with_sleep<S>(
    tmdb: &dyn TmdbMetadataSource,
    ani_rss: &dyn AniRssApi,
    clock: &dyn Clock,
    rule: &Bangumi,
    mut sleep: S,
) -> Result<Map<String, Value>, AniRssError>
where
    S: FnMut(Duration),
{
    let mut last_error: Option<AniRssError> = None;

    for attempt in 0..TMDB_QUERY_ATTEMPTS {
        match query_rule_with(tmdb, ani_rss, clock, rule) {
            Ok(metadata) => {
                return Ok(metadata);
            }

            // Python:
            //
            // except LookupError:
            //     raise
            Err(error @ AniRssError::Lookup(_)) => {
                return Err(error);
            }

            Err(error) => {
                last_error = Some(error);

                if attempt == 0 {
                    sleep(TMDB_RETRY_DELAY);
                }
            }
        }
    }

    Err(last_error.unwrap_or_else(|| {
        AniRssError::InvalidData("TMDB query failed without an error".to_owned())
    }))
}

fn entry_needs_refresh(entry: Option<&Value>, now: i64) -> Result<bool, AniRssError> {
    let Some(entry) = entry else {
        return Ok(true);
    };

    let entry = entry
        .as_object()
        .ok_or_else(|| AniRssError::InvalidCache("cache entry must be an object".to_owned()))?;

    let not_found = value_truthy(entry.get("notFound"));

    let ttl = if not_found { FAILURE_TTL } else { SUCCESS_TTL };

    let missing_episode_metadata = !not_found
        && (!entry.contains_key("currentEpisodeNumber")
            || !entry.contains_key("totalEpisodeNumber")
            || !entry.contains_key("score"));

    let total = value_to_i64(entry.get("totalEpisodeNumber")).unwrap_or(0);

    let score = value_to_f64(entry.get("score")).unwrap_or(0.0);

    let checked_before = entry.contains_key("aniRssCheckedAt");

    let version_matches = entry.get("aniRssMatchVersion") == Some(&json!(ANI_RSS_MATCH_VERSION));

    let needs_ani_verification =
        !not_found && (total < 12 || score == 0.0 || checked_before) && !version_matches;

    let cached_at = value_to_i64(entry.get("cachedAt")).unwrap_or(0);

    Ok(missing_episode_metadata || needs_ani_verification || now.saturating_sub(cached_at) >= ttl)
}

fn empty_cache() -> Value {
    json!({
        "entries": {}
    })
}

fn ensure_cache_shape(cache: &mut Value) -> Result<(), AniRssError> {
    let root = cache
        .as_object_mut()
        .ok_or_else(|| AniRssError::InvalidCache("cache root must be a JSON object".to_owned()))?;

    if !root.contains_key("entries") {
        root.insert("entries".to_owned(), Value::Object(Map::new()));
    }

    if !root.get("entries").is_some_and(Value::is_object) {
        return Err(AniRssError::InvalidCache(
            "cache entries must be a JSON object".to_owned(),
        ));
    }

    Ok(())
}

fn entries_object(cache: &Value) -> Result<&Map<String, Value>, AniRssError> {
    cache
        .get("entries")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            AniRssError::InvalidCache("cache has no object-valued entries field".to_owned())
        })
}

fn entries_object_mut(cache: &mut Value) -> Result<&mut Map<String, Value>, AniRssError> {
    cache
        .get_mut("entries")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            AniRssError::InvalidCache("cache has no object-valued entries field".to_owned())
        })
}

fn replace_file(temporary: &Path, destination: &Path) -> Result<(), AniRssError> {
    match fs::rename(temporary, destination) {
        Ok(()) => Ok(()),

        // Unix rename replaces an existing destination. Windows' behavior can
        // differ, so preserve Path.replace semantics with a fallback.
        Err(_) if cfg!(windows) && destination.exists() => {
            fs::remove_file(destination).map_err(AniRssError::Io)?;

            fs::rename(temporary, destination).map_err(AniRssError::Io)
        }

        Err(error) => Err(AniRssError::Io(error)),
    }
}

fn parse_iso_date(value: &str) -> Result<NaiveDate, AniRssError> {
    let prefix = value.chars().take(10).collect::<String>();

    NaiveDate::parse_from_str(&prefix, "%Y-%m-%d")
        .map_err(|error| AniRssError::Date(error.to_string()))
}

fn candidate_season(candidate: &Value) -> i64 {
    let season = candidate.get("season");

    match value_to_i64(season) {
        Some(0) | None => 1,
        Some(value) => value,
    }
}

fn value_to_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Null => None,

        Value::Bool(value) => Some(if *value { 1 } else { 0 }),

        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_u64().and_then(|value| i64::try_from(value).ok()))
            .or_else(|| number.as_f64().map(|value| value as i64)),

        Value::String(value) => value
            .parse::<i64>()
            .ok()
            .or_else(|| value.parse::<f64>().ok().map(|value| value as i64)),

        _ => None,
    }
}

fn value_to_f64(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Null => None,

        Value::Bool(value) => Some(if *value { 1.0 } else { 0.0 }),

        Value::Number(number) => number.as_f64(),

        Value::String(value) => value.parse::<f64>().ok(),

        _ => None,
    }
}

fn python_int_or_zero(value: Option<&Value>) -> Result<i64, String> {
    let Some(value) = value else {
        return Ok(0);
    };

    if !value_truthy(Some(value)) {
        return Ok(0);
    }

    value_to_i64(Some(value)).ok_or_else(|| format!("cannot convert {value} to int"))
}

fn value_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,

        Some(Value::Bool(value)) => *value,

        Some(Value::Number(value)) => value.as_f64().is_some_and(|value| value != 0.0),

        Some(Value::String(value)) => !value.is_empty(),

        Some(Value::Array(value)) => !value.is_empty(),

        Some(Value::Object(value)) => !value.is_empty(),
    }
}

fn json_value_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),

        Value::String(value) => value.clone(),

        Value::Bool(true) => "True".to_owned(),

        Value::Bool(false) => "False".to_owned(),

        other => other.to_string(),
    }
}

fn round_one_decimal(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// Equivalent to urllib.parse.quote / requests.utils.quote with default
/// `safe="/"`.
fn quote_like_requests(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    let mut output = String::with_capacity(value.len());

    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            output.push(char::from(*byte));
        } else {
            output.push('%');

            output.push(char::from(HEX[(byte >> 4) as usize]));

            output.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }

    output
}

#[derive(Debug)]
pub enum AniRssError {
    /// Python LookupError equivalent. `_query_with_retry` deliberately does
    /// not retry this variant.
    Lookup(String),

    Request(reqwest::Error),

    Io(io::Error),

    Json(serde_json::Error),

    Date(String),

    InvalidCode(String),

    InvalidData(String),

    InvalidCache(String),

    Repository(String),

    External(String),

    Join(String),
}

impl AniRssError {
    fn ani_rss_retryable(&self) -> bool {
        // Python _ani_rss_post retries requests.RequestException and
        // ValueError. reqwest decoding errors are represented by Request;
        // invalid integer "code" conversion is InvalidCode.
        matches!(self, Self::Request(_) | Self::InvalidCode(_))
    }
}

impl fmt::Display for AniRssError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lookup(message) => f.write_str(message),

            Self::Request(error) => {
                write!(f, "ANI-RSS request error: {error}")
            }

            Self::Io(error) => {
                write!(f, "ANI-RSS cache I/O error: {error}")
            }

            Self::Json(error) => {
                write!(f, "ANI-RSS cache JSON error: {error}")
            }

            Self::Date(error) => {
                write!(f, "invalid TMDB date: {error}")
            }

            Self::InvalidCode(error) => {
                write!(f, "invalid ANI-RSS response code: {error}")
            }

            Self::InvalidData(error) => {
                write!(f, "invalid ANI-RSS/TMDB data: {error}")
            }

            Self::InvalidCache(error) => {
                write!(f, "invalid ANI-RSS cache: {error}")
            }

            Self::Repository(error) => {
                write!(f, "ANI-RSS repository error: {error}")
            }

            Self::External(error) => {
                write!(f, "TMDB integration error: {error}")
            }

            Self::Join(error) => {
                write!(f, "ANI-RSS refresh task error: {error}")
            }
        }
    }
}

impl Error for AniRssError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Request(error) => Some(error),

            Self::Io(error) => Some(error),

            Self::Json(error) => Some(error),

            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::io;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FixedClock {
        now: i64,
        today: NaiveDate,
    }

    impl Clock for FixedClock {
        fn unix_time(&self) -> i64 {
            self.now
        }

        fn today(&self) -> NaiveDate {
            self.today
        }
    }

    struct MockRepository {
        rules: Vec<Bangumi>,
        downloaded: HashMap<i64, f64>,
    }

    impl AniRssRepository for MockRepository {
        fn search_all(&self) -> Result<Vec<Bangumi>, BoxError> {
            Ok(self.rules.clone())
        }

        fn latest_downloaded_episodes(&self) -> Result<HashMap<i64, f64>, BoxError> {
            Ok(self.downloaded.clone())
        }
    }

    struct MockTmdb {
        info: Option<TmdbInfo>,
        details: Option<TmdbSeasonDetails>,
        failures_before_success: usize,
        search_calls: AtomicUsize,
    }

    impl TmdbMetadataSource for MockTmdb {
        fn search(
            &self,
            _title: &str,
            _language: &str,
            _test: bool,
        ) -> Result<Option<TmdbInfo>, BoxError> {
            let call = self.search_calls.fetch_add(1, Ordering::SeqCst);

            if call < self.failures_before_success {
                return Err(Box::new(io::Error::other("temporary TMDB error")));
            }

            Ok(self.info.clone())
        }

        fn season(
            &self,
            _tmdb_id: i64,
            _season: i64,
            _language: &str,
        ) -> Result<Option<TmdbSeasonDetails>, BoxError> {
            Ok(self.details.clone())
        }
    }

    struct MockAniRss {
        calls: AtomicUsize,
        chinese_match: bool,
    }

    impl AniRssApi for MockAniRss {
        fn post(&self, path: &str) -> Result<Value, AniRssError> {
            self.calls.fetch_add(1, Ordering::SeqCst);

            if path.starts_with("searchBgm?name=") {
                if self.chinese_match && path.contains("%E6%B5%8B%E8%AF%95%E5%8A%A8%E7%94%BB") {
                    return Ok(json!([
                        {
                            "id": 42,
                            "nameCn": "测试动画",
                            "name": "テストアニメ",
                            "season": 1
                        }
                    ]));
                }

                if path.contains("%E3%83%86%E3%82%B9%E3%83%88%E3%82%A2%E3%83%8B%E3%83%A1") {
                    return Ok(json!([
                        {
                            "id": 42,
                            "nameCn": "测试动画",
                            "name": "テストアニメ",
                            "season": 1
                        }
                    ]));
                }

                return Ok(json!([]));
            }

            if path == "getAniBySubjectId?id=42" {
                return Ok(json!({
                    "score": 8.24,
                    "currentEpisodeNumber": 7,
                    "totalEpisodeNumber": 12
                }));
            }

            Err(AniRssError::Lookup("not found".to_owned()))
        }
    }

    struct NeverAniRss {
        calls: AtomicUsize,
    }

    impl AniRssApi for NeverAniRss {
        fn post(&self, _path: &str) -> Result<Value, AniRssError> {
            self.calls.fetch_add(1, Ordering::SeqCst);

            Err(AniRssError::Lookup(
                "ANI-RSS should not be called".to_owned(),
            ))
        }
    }

    fn test_rule() -> Bangumi {
        Bangumi {
            id: Some(1),
            official_title: "测试动画".to_owned(),
            year: Some("2026".to_owned()),
            title_raw: "テストアニメ".to_owned(),
            season: 1,
            ..Bangumi::default()
        }
    }

    fn tmdb_info(episode_count: i64, score: f64) -> TmdbInfo {
        TmdbInfo {
            id: 100,
            title: "测试动画".to_owned(),
            original_title: "テストアニメ".to_owned(),
            season: vec![TmdbSeason {
                season_number: 1,
                air_date: Some("2026-01-05".to_owned()),
                episode_count: Some(episode_count),
            }],
            score: Some(score),
            poster_link: Some("poster.jpg".to_owned()),
        }
    }

    fn tmdb_details() -> TmdbSeasonDetails {
        TmdbSeasonDetails {
            episodes: vec![
                TmdbEpisode {
                    air_date: Some("2026-01-05".to_owned()),
                },
                TmdbEpisode {
                    air_date: Some("2026-01-09".to_owned()),
                },
                TmdbEpisode {
                    air_date: Some("2026-01-20".to_owned()),
                },
            ],
        }
    }

    fn fixed_clock() -> Arc<dyn Clock> {
        Arc::new(FixedClock {
            now: 1_800_000_000,

            today: NaiveDate::from_ymd_opt(2026, 1, 10).unwrap(),
        })
    }

    fn temp_cache_path(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        std::env::temp_dir()
            .join(format!(
                "autobangumi-ani-rss-{name}-{}-{nonce}",
                std::process::id(),
            ))
            .join("ani-rss-metadata-cache.json")
    }

    #[test]
    fn normalize_preserves_python_nfkc_and_filtering() {
        let normalized =
            AniRssMetadataCache::normalize("[TMDBID=123] Ａｎｉｍｅ Season 2 (2024) - 标题！");

        assert_eq!(normalized, "anime标题");

        assert_eq!(AniRssMetadataCache::normalize("Anime 第III季",), "anime");
    }

    #[test]
    fn rule_key_preserves_source_components() {
        let mut rule = test_rule();

        rule.id = Some(7);

        rule.official_title = "Anime Season 2".to_owned();

        rule.title_raw = "[123]".to_owned();

        rule.season = 2;

        assert_eq!(AniRssMetadataCache::rule_key(&rule,), "7:anime::2:2026");
    }

    #[test]
    fn exact_candidate_prefers_matching_season() {
        let candidates = json!([
            {
                "id": 1,
                "nameCn": "Anime",
                "season": 1
            },
            {
                "id": 2,
                "nameCn": "Anime",
                "season": 2
            }
        ]);

        let selected =
            AniRssMetadataCache::exact_candidate(&candidates, "nameCn", "Anime", 2).unwrap();

        assert_eq!(selected["id"], 2);
    }

    #[test]
    fn exact_candidate_falls_back_to_first_exact_title() {
        let candidates = json!([
            {
                "id": 1,
                "nameCn": "Anime",
                "season": 1
            },
            {
                "id": 2,
                "nameCn": "Anime",
                "season": 2
            }
        ]);

        let selected =
            AniRssMetadataCache::exact_candidate(&candidates, "nameCn", "Anime", 3).unwrap();

        assert_eq!(selected["id"], 1);
    }

    #[test]
    fn cache_save_and_load_round_trip_is_compact_utf8() {
        let path = temp_cache_path("roundtrip");

        let cache = json!({
            "entries": {
                "测试": {
                    "cachedAt": 123
                }
            }
        });

        AniRssMetadataCache::save_cache_to(&path, &cache).unwrap();

        let text = fs::read_to_string(&path).unwrap();

        assert!(text.contains("\"测试\""));

        assert!(!text.contains(": "));

        let loaded = AniRssMetadataCache::load_cache_from(&path).unwrap();

        assert_eq!(loaded, cache);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn missing_or_invalid_cache_returns_empty_entries() {
        let path = temp_cache_path("invalid");

        assert_eq!(
            AniRssMetadataCache::load_cache_from(&path,).unwrap(),
            json!({
                "entries": {}
            })
        );

        fs::create_dir_all(path.parent().unwrap()).unwrap();

        fs::write(&path, "{broken-json").unwrap();

        assert_eq!(
            AniRssMetadataCache::load_cache_from(&path,).unwrap(),
            json!({
                "entries": {}
            })
        );

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn ani_rss_query_can_fall_back_to_japanese_title() {
        let path = temp_cache_path("jp");

        let cache = AniRssMetadataCache::with_dependencies(
            path,
            Arc::new(MockRepository {
                rules: Vec::new(),
                downloaded: HashMap::new(),
            }),
            Arc::new(MockTmdb {
                info: None,
                details: None,
                failures_before_success: 0,
                search_calls: AtomicUsize::new(0),
            }),
            Arc::new(MockAniRss {
                calls: AtomicUsize::new(0),
                chinese_match: false,
            }),
            fixed_clock(),
        );

        let result = cache.query_ani_rss(&test_rule(), "テストアニメ").unwrap();

        assert_eq!(result.bgm_id, 42);

        assert_eq!(result.matched_by, "日文");

        assert_eq!(result.total_episode_number, 12);
    }

    #[test]
    fn short_tmdb_season_is_verified_by_ani_rss() {
        let path = temp_cache_path("verify");

        let ani = Arc::new(MockAniRss {
            calls: AtomicUsize::new(0),
            chinese_match: true,
        });

        let cache = AniRssMetadataCache::with_dependencies(
            path,
            Arc::new(MockRepository {
                rules: Vec::new(),
                downloaded: HashMap::new(),
            }),
            Arc::new(MockTmdb {
                info: Some(tmdb_info(10, 0.0)),
                details: Some(tmdb_details()),
                failures_before_success: 0,
                search_calls: AtomicUsize::new(0),
            }),
            ani.clone(),
            fixed_clock(),
        );

        let metadata = cache.query_rule(&test_rule()).unwrap();

        assert_eq!(metadata["tmdbId"], "100");

        assert_eq!(metadata["currentEpisodeNumber"], 2);

        // ANI-RSS currentEpisodeNumber is deliberately not copied by the
        // Python implementation.
        assert_ne!(metadata["currentEpisodeNumber"], 7);

        assert_eq!(metadata["totalEpisodeNumber"], 12);

        assert_eq!(metadata["score"], 8.2);

        assert_eq!(metadata["bgmId"], 42);

        assert_eq!(metadata["aniRssMatchedBy"], "中文");

        assert_eq!(metadata["aniRssMatchVersion"], ANI_RSS_MATCH_VERSION);

        assert_eq!(metadata["weekLabel"], "星期一");

        assert_eq!(ani.calls.load(Ordering::SeqCst,), 2);
    }

    #[test]
    fn full_scored_season_skips_ani_rss() {
        let path = temp_cache_path("skip-ani");

        let ani = Arc::new(NeverAniRss {
            calls: AtomicUsize::new(0),
        });

        let cache = AniRssMetadataCache::with_dependencies(
            path,
            Arc::new(MockRepository {
                rules: Vec::new(),
                downloaded: HashMap::new(),
            }),
            Arc::new(MockTmdb {
                info: Some(tmdb_info(12, 8.0)),
                details: Some(tmdb_details()),
                failures_before_success: 0,
                search_calls: AtomicUsize::new(0),
            }),
            ani.clone(),
            fixed_clock(),
        );

        let metadata = cache.query_rule(&test_rule()).unwrap();

        assert_eq!(metadata["score"], 8.0);

        assert_eq!(ani.calls.load(Ordering::SeqCst,), 0);
    }

    #[test]
    fn query_retry_retries_non_lookup_error_once_without_sleeping() {
        let path = temp_cache_path("retry");

        let tmdb = Arc::new(MockTmdb {
            info: Some(tmdb_info(12, 8.0)),
            details: Some(tmdb_details()),
            failures_before_success: 1,
            search_calls: AtomicUsize::new(0),
        });

        let cache = AniRssMetadataCache::with_dependencies(
            path,
            Arc::new(MockRepository {
                rules: Vec::new(),
                downloaded: HashMap::new(),
            }),
            tmdb.clone(),
            Arc::new(NeverAniRss {
                calls: AtomicUsize::new(0),
            }),
            fixed_clock(),
        );

        let sleeps = AtomicUsize::new(0);

        let metadata = cache
            .query_with_retry_using(&test_rule(), |duration| {
                assert_eq!(duration, TMDB_RETRY_DELAY);

                sleeps.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();

        assert_eq!(metadata["tmdbId"], "100");

        assert_eq!(tmdb.search_calls.load(Ordering::SeqCst,), 2);

        assert_eq!(sleeps.load(Ordering::SeqCst,), 1);
    }

    #[test]
    fn lookup_error_is_not_retried() {
        let path = temp_cache_path("lookup");

        let tmdb = Arc::new(MockTmdb {
            info: None,
            details: None,
            failures_before_success: 0,
            search_calls: AtomicUsize::new(0),
        });

        let cache = AniRssMetadataCache::with_dependencies(
            path,
            Arc::new(MockRepository {
                rules: Vec::new(),
                downloaded: HashMap::new(),
            }),
            tmdb.clone(),
            Arc::new(NeverAniRss {
                calls: AtomicUsize::new(0),
            }),
            fixed_clock(),
        );

        let sleeps = AtomicUsize::new(0);

        assert!(matches!(
            cache.query_with_retry_using(&test_rule(), |_| {
                sleeps.fetch_add(1, Ordering::SeqCst);
            },),
            Err(AniRssError::Lookup(_))
        ));

        assert_eq!(tmdb.search_calls.load(Ordering::SeqCst,), 1);

        assert_eq!(sleeps.load(Ordering::SeqCst,), 0);
    }

    #[test]
    fn failure_and_success_ttls_match_python() {
        let success = json!({
            "cachedAt": 1_000,
            "currentEpisodeNumber": 1,
            "totalEpisodeNumber": 12,
            "score": 8.0
        });

        assert!(!entry_needs_refresh(Some(&success,), 1_000 + SUCCESS_TTL - 1,).unwrap());

        assert!(entry_needs_refresh(Some(&success,), 1_000 + SUCCESS_TTL,).unwrap());

        let failure = json!({
            "notFound": true,
            "cachedAt": 2_000
        });

        assert!(!entry_needs_refresh(Some(&failure,), 2_000 + FAILURE_TTL - 1,).unwrap());

        assert!(entry_needs_refresh(Some(&failure,), 2_000 + FAILURE_TTL,).unwrap());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn get_all_refreshes_then_reuses_cache_and_overlays_downloaded_episode() {
        let path = temp_cache_path("get-all");

        let rule = test_rule();

        let repository = Arc::new(MockRepository {
            rules: vec![rule],

            downloaded: HashMap::from([(1, 5.5)]),
        });

        let tmdb = Arc::new(MockTmdb {
            info: Some(tmdb_info(12, 8.0)),

            details: Some(tmdb_details()),

            failures_before_success: 0,

            search_calls: AtomicUsize::new(0),
        });

        let ani = Arc::new(NeverAniRss {
            calls: AtomicUsize::new(0),
        });

        let cache = AniRssMetadataCache::with_dependencies(
            &path,
            repository,
            tmdb.clone(),
            ani,
            fixed_clock(),
        );

        let first = cache.get_all(false).await.unwrap();

        assert_eq!(first["refreshed"], 1);

        assert_eq!(first["cached"], 0);

        assert_eq!(
            first["items"][0]["metadata"]["downloadedEpisodeNumber"],
            5.5
        );

        assert_eq!(first["items"][0]["metadata"]["currentEpisodeNumber"], 5.5);

        assert_eq!(tmdb.search_calls.load(Ordering::SeqCst,), 1);

        let second = cache.get_all(false).await.unwrap();

        assert_eq!(second["refreshed"], 0);

        assert_eq!(second["cached"], 1);

        // Fresh cache means TMDB is not queried again.
        assert_eq!(tmdb.search_calls.load(Ordering::SeqCst,), 1);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn query_failure_is_cached_as_not_found() {
        let path = temp_cache_path("not-found");

        let tmdb = Arc::new(MockTmdb {
            info: None,
            details: None,
            failures_before_success: 0,
            search_calls: AtomicUsize::new(0),
        });

        let cache = AniRssMetadataCache::with_dependencies(
            &path,
            Arc::new(MockRepository {
                rules: vec![test_rule()],
                downloaded: HashMap::new(),
            }),
            tmdb.clone(),
            Arc::new(NeverAniRss {
                calls: AtomicUsize::new(0),
            }),
            fixed_clock(),
        );

        let first = cache.get_all(false).await.unwrap();

        assert_eq!(first["items"][0]["metadata"]["notFound"], true);

        assert_eq!(first["refreshed"], 1);

        let calls = tmdb.search_calls.load(Ordering::SeqCst);

        let second = cache.get_all(false).await.unwrap();

        assert_eq!(second["refreshed"], 0);

        assert_eq!(tmdb.search_calls.load(Ordering::SeqCst,), calls);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
