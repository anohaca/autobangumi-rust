use std::error::Error;
use std::fmt;

use chrono::{Datelike, Local, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::module::conf::TMDB_API;
use crate::module::network::request_url::RequestUrl;
pub use crate::module::utils::FileImageStore as FileTmdbImageStore;
pub use crate::module::utils::{BoxError, ImageStore as TmdbImageStore};

pub const TMDB_URL: &str = "https://api.themoviedb.org";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TMDBInfo {
    pub id: i64,

    pub title: String,

    pub original_title: String,

    pub season: Vec<Value>,

    pub last_season: i64,

    pub year: String,

    pub poster_link: Option<String>,

    pub poster_source_link: Option<String>,

    pub score: f64,
}

pub fn language_code(language: &str) -> Result<&'static str, TmdbParserError> {
    match language {
        "zh" => Ok("zh-CN"),
        "jp" => Ok("ja-JP"),
        "en" => Ok("en-US"),
        other => Err(TmdbParserError::UnsupportedLanguage(other.to_owned())),
    }
}

pub fn search_url(title: &str, language: &str) -> Result<String, TmdbParserError> {
    Ok(format!(
        "{TMDB_URL}/3/search/tv?api_key={TMDB_API}&page=1&query={title}&include_adult=false&language={}",
        language_code(language)?,
    ))
}

pub fn info_url(id: i64, language: &str) -> Result<String, TmdbParserError> {
    Ok(format!(
        "{TMDB_URL}/3/tv/{id}?api_key={TMDB_API}&language={}",
        language_code(language)?,
    ))
}

pub fn season_info_url(
    tv_id: i64,
    season_number: i64,
    language: &str,
) -> Result<String, TmdbParserError> {
    Ok(format!(
        "{TMDB_URL}/3/tv/{tv_id}/season/{season_number}?api_key={TMDB_API}&language={}",
        language_code(language)?,
    ))
}

pub trait TmdbHttpClient: Send + Sync {
    fn get_json(&self, url: &str) -> Result<Value, BoxError>;

    fn get_content(&self, url: &str) -> Result<Vec<u8>, BoxError>;
}

impl TmdbHttpClient for RequestUrl {
    fn get_json(&self, url: &str) -> Result<Value, BoxError> {
        RequestUrl::get_json(self, url).map_err(|error| Box::new(error) as BoxError)
    }

    fn get_content(&self, url: &str) -> Result<Vec<u8>, BoxError> {
        RequestUrl::get_content(self, url).map_err(|error| Box::new(error) as BoxError)
    }
}

pub trait TmdbParserService: Send + Sync {
    fn parse(
        &self,
        title: &str,
        language: &str,
        test: bool,
        season_number: Option<i64>,
        episode_number: Option<i64>,
        reference_date: Option<NaiveDate>,
    ) -> Result<Option<TMDBInfo>, TmdbParserError>;

    fn season_parser(
        &self,
        tv_id: i64,
        season_number: i64,
        language: &str,
    ) -> Result<Value, TmdbParserError>;
}

pub struct TmdbParser<C, S>
where
    C: TmdbHttpClient,
    S: TmdbImageStore,
{
    client: C,
    image_store: S,
}

impl<C, S> TmdbParser<C, S>
where
    C: TmdbHttpClient,
    S: TmdbImageStore,
{
    pub fn new(client: C, image_store: S) -> Self {
        Self {
            client,
            image_store,
        }
    }
}

impl<C, S> TmdbParserService for TmdbParser<C, S>
where
    C: TmdbHttpClient,
    S: TmdbImageStore,
{
    fn parse(
        &self,
        title: &str,
        language: &str,
        test: bool,
        season_number: Option<i64>,
        episode_number: Option<i64>,
        reference_date: Option<NaiveDate>,
    ) -> Result<Option<TMDBInfo>, TmdbParserError> {
        tmdb_parser_with(
            &self.client,
            &self.image_store,
            title,
            language,
            test,
            season_number,
            episode_number,
            reference_date,
        )
    }

    fn season_parser(
        &self,
        tv_id: i64,
        season_number: i64,
        language: &str,
    ) -> Result<Value, TmdbParserError> {
        tmdb_season_parser_with(&self.client, tv_id, season_number, language)
    }
}

pub fn tmdb_season_parser_with<C>(
    client: &C,
    tv_id: i64,
    season_number: i64,
    language: &str,
) -> Result<Value, TmdbParserError>
where
    C: TmdbHttpClient,
{
    client
        .get_json(&season_info_url(tv_id, season_number, language)?)
        .map_err(|error| TmdbParserError::Network(error.to_string()))
}

pub fn is_animation<C>(client: &C, tv_id: i64, language: &str) -> Result<bool, TmdbParserError>
where
    C: TmdbHttpClient,
{
    let type_id = client
        .get_json(&info_url(tv_id, language)?)
        .map_err(|error| TmdbParserError::Network(error.to_string()))?;

    let genres = type_id
        .get("genres")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            TmdbParserError::InvalidResponse("TMDB info has no genres array".to_owned())
        })?;

    Ok(genres
        .iter()
        .any(|genre| genre.get("id").and_then(Value::as_i64) == Some(16)))
}

pub fn normalized_title(title: Option<&str>) -> String {
    Regex::new(r"\s+")
        .unwrap()
        .replace_all(title.unwrap_or(""), "")
        .to_lowercase()
}

pub fn is_animation_candidate<C>(
    client: &C,
    content: &Value,
    language: &str,
) -> Result<bool, TmdbParserError>
where
    C: TmdbHttpClient,
{
    if let Some(genre_ids) = content.get("genre_ids").and_then(Value::as_array) {
        return Ok(genre_ids.iter().any(|id| id.as_i64() == Some(16)));
    }

    let id = content
        .get("id")
        .and_then(Value::as_i64)
        .ok_or_else(|| TmdbParserError::InvalidResponse("TMDB candidate has no id".to_owned()))?;

    is_animation(client, id, language)
}

pub fn episode_air_date<C>(
    client: &C,
    tv_id: i64,
    season_number: i64,
    episode_number: i64,
    language: &str,
) -> Result<Option<NaiveDate>, TmdbParserError>
where
    C: TmdbHttpClient,
{
    let season = tmdb_season_parser_with(client, tv_id, season_number, language)?;

    let episodes = season
        .get("episodes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for episode in episodes {
        if episode.get("episode_number").and_then(Value::as_i64) != Some(episode_number) {
            continue;
        }

        let Some(air_date) = episode
            .get("air_date")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        else {
            return Ok(None);
        };

        return Ok(Some(parse_date(air_date)?));
    }

    Ok(None)
}

pub fn select_tmdb_candidate<C>(
    client: &C,
    contents: &[Value],
    title: &str,
    language: &str,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    reference_date: Option<NaiveDate>,
) -> Result<Option<Value>, TmdbParserError>
where
    C: TmdbHttpClient,
{
    let mut animated = Vec::new();

    for content in contents {
        if is_animation_candidate(client, content, language)? {
            animated.push(content.clone());
        }
    }

    if animated.is_empty() {
        return Ok(None);
    }

    if animated.len() == 1 || season_number.is_none() || episode_number.is_none() {
        return Ok(Some(title_best_match(animated, title)));
    }

    let season_number = season_number.unwrap();

    let episode_number = episode_number.unwrap();

    let observed = reference_date.unwrap_or_else(|| Local::now().date_naive());

    let mut dated_candidates: Vec<(i64, Value, NaiveDate)> = Vec::new();

    for content in &animated {
        let Some(id) = content.get("id").and_then(Value::as_i64) else {
            continue;
        };

        // Python catches KeyError/TypeError/ValueError from this step and
        // treats that candidate as having no episode date. Network failures
        // remain explicit Rust errors.
        let air_date = match episode_air_date(client, id, season_number, episode_number, language) {
            Ok(value) => value,

            Err(TmdbParserError::InvalidResponse(_) | TmdbParserError::InvalidDate(_)) => None,

            Err(error) => {
                return Err(error);
            }
        };

        if let Some(air_date) = air_date {
            dated_candidates.push((
                (observed - air_date).num_days().abs(),
                content.clone(),
                air_date,
            ));
        }
    }

    if !dated_candidates.is_empty() {
        let normalized = normalized_title(Some(title));

        dated_candidates.sort_by_key(|(days, content, _)| {
            (
                *days,
                normalized_title(content.get("name").and_then(Value::as_str)) != normalized,
            )
        });

        return Ok(dated_candidates.first().map(|value| value.1.clone()));
    }

    Ok(Some(title_best_match(animated, title)))
}

fn title_best_match(animated: Vec<Value>, title: &str) -> Value {
    let normalized = normalized_title(Some(title));

    animated
        .into_iter()
        .min_by_key(|content| {
            normalized_title(content.get("name").and_then(Value::as_str)) != normalized
        })
        .expect("caller guarantees animated is non-empty")
}

pub fn get_season(seasons: &[Value]) -> Result<(i64, Option<String>), TmdbParserError> {
    get_season_at_year(seasons, Local::now().year())
}

pub fn get_season_at_year(
    seasons: &[Value],
    now_year: i32,
) -> Result<(i64, Option<String>), TmdbParserError> {
    let mut ss = seasons
        .iter()
        .filter(|season| {
            !season.get("air_date").is_none_or(Value::is_null)
                && !season
                    .get("season")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .contains("特别")
        })
        .cloned()
        .collect::<Vec<_>>();

    ss.sort_by(|a, b| {
        b.get("air_date")
            .and_then(Value::as_str)
            .unwrap_or("")
            .cmp(a.get("air_date").and_then(Value::as_str).unwrap_or(""))
    });

    let numbered = Regex::new(r"第 \d 季").unwrap();

    let digit = Regex::new(r"\d").unwrap();

    for season in &ss {
        let season_name = season.get("season").and_then(Value::as_str).unwrap_or("");

        if numbered.is_match(season_name) {
            let air_date = season
                .get("air_date")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    TmdbParserError::InvalidResponse("season air_date is missing".to_owned())
                })?;

            let year = air_date
                .split('-')
                .next()
                .ok_or_else(|| TmdbParserError::InvalidDate(air_date.to_owned()))?
                .parse::<i32>()
                .map_err(|_| TmdbParserError::InvalidDate(air_date.to_owned()))?;

            if year <= now_year {
                let number = digit
                    .find(season_name)
                    .ok_or_else(|| {
                        TmdbParserError::InvalidResponse(format!(
                            "season name has no digit: {season_name}"
                        ))
                    })?
                    .as_str()
                    .parse::<i64>()
                    .unwrap();

                return Ok((
                    number,
                    season
                        .get("poster_path")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                ));
            }
        }
    }

    let last = ss.last().ok_or(TmdbParserError::NoValidSeason)?;

    Ok((
        i64::try_from(ss.len()).unwrap_or(i64::MAX),
        last.get("poster_path")
            .and_then(Value::as_str)
            .map(str::to_owned),
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn tmdb_parser_with<C, S>(
    client: &C,
    image_store: &S,
    title: &str,
    language: &str,
    test: bool,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    reference_date: Option<NaiveDate>,
) -> Result<Option<TMDBInfo>, TmdbParserError>
where
    C: TmdbHttpClient,
    S: TmdbImageStore,
{
    let first = client
        .get_json(&search_url(title, language)?)
        .map_err(|error| TmdbParserError::Network(error.to_string()))?;

    let mut contents = first
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    if contents.is_empty() {
        let no_spaces = title.replace(' ', "");

        let second = client
            .get_json(&search_url(&no_spaces, language)?)
            .map_err(|error| TmdbParserError::Network(error.to_string()))?;

        contents = second
            .get("results")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
    }

    if contents.is_empty() {
        return Ok(None);
    }

    let Some(selected) = select_tmdb_candidate(
        client,
        &contents,
        title,
        language,
        season_number,
        episode_number,
        reference_date,
    )?
    else {
        return Ok(None);
    };

    let id = selected.get("id").and_then(Value::as_i64).ok_or_else(|| {
        TmdbParserError::InvalidResponse("selected TMDB candidate has no id".to_owned())
    })?;

    let info_content = client
        .get_json(&info_url(id, language)?)
        .map_err(|error| TmdbParserError::Network(error.to_string()))?;

    let seasons = info_content
        .get("seasons")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            TmdbParserError::InvalidResponse("TMDB info has no seasons array".to_owned())
        })?;

    let season = seasons
        .iter()
        .map(|season| {
            json!({
                "season":
                    season.get("name")
                        .cloned()
                        .unwrap_or(
                            Value::Null,
                        ),
                "season_number":
                    season.get("season_number")
                        .cloned()
                        .unwrap_or(
                            Value::Null,
                        ),
                "air_date":
                    season.get("air_date")
                        .cloned()
                        .unwrap_or(
                            Value::Null,
                        ),
                "episode_count":
                    season.get("episode_count")
                        .cloned()
                        .unwrap_or(
                            Value::Null,
                        ),
                "poster_path":
                    season.get("poster_path")
                        .cloned()
                        .unwrap_or(
                            Value::Null,
                        ),
            })
        })
        .collect::<Vec<_>>();

    let (last_season, mut poster_path) = get_season(&season)?;

    if poster_path.is_none() {
        poster_path = info_content
            .get("poster_path")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }

    let original_title = info_content
        .get("original_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();

    let official_title = info_content
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();

    let first_air_date = info_content
        .get("first_air_date")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            TmdbParserError::InvalidResponse("TMDB info has no first_air_date".to_owned())
        })?;

    let year_number = first_air_date.split('-').next().unwrap_or("");

    let (poster_link, poster_source_link) = if let Some(poster_path) = poster_path {
        let source = format!("https://image.tmdb.org/t/p/w780{poster_path}");

        if test {
            (Some(source.clone()), Some(source))
        } else {
            let image = client
                .get_content(&source)
                .map_err(|error| TmdbParserError::Network(error.to_string()))?;

            let cached = image_store
                .save_image(&image, "jpg")
                .map_err(|error| TmdbParserError::Image(error.to_string()))?;

            (Some(cached), Some(source))
        }
    } else {
        (None, None)
    };

    Ok(Some(TMDBInfo {
        id,
        title: official_title,
        original_title,
        season,
        last_season,
        year: year_number.to_owned(),
        poster_link,
        poster_source_link,
        score: info_content
            .get("vote_average")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
    }))
}

fn parse_date(value: &str) -> Result<NaiveDate, TmdbParserError> {
    let prefix = value.chars().take(10).collect::<String>();

    NaiveDate::parse_from_str(&prefix, "%Y-%m-%d")
        .map_err(|_| TmdbParserError::InvalidDate(value.to_owned()))
}

#[derive(Debug)]
pub enum TmdbParserError {
    UnsupportedLanguage(String),
    Network(String),
    Image(String),
    InvalidResponse(String),
    InvalidDate(String),
    NoValidSeason,
}

impl fmt::Display for TmdbParserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedLanguage(language) => {
                write!(f, "unsupported TMDB language: {language}")
            }
            Self::Network(error) => {
                write!(f, "TMDB request failed: {error}")
            }
            Self::Image(error) => {
                write!(f, "TMDB poster cache failed: {error}")
            }
            Self::InvalidResponse(error) => {
                write!(f, "invalid TMDB response: {error}")
            }
            Self::InvalidDate(value) => {
                write!(f, "invalid TMDB date: {value}")
            }
            Self::NoValidSeason => f.write_str("TMDB response has no valid season"),
        }
    }
}

impl Error for TmdbParserError {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct MockClient {
        responses: HashMap<String, Value>,
    }

    impl TmdbHttpClient for MockClient {
        fn get_json(&self, url: &str) -> Result<Value, BoxError> {
            self.responses.get(url).cloned().ok_or_else(|| {
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    url.to_owned(),
                )) as BoxError
            })
        }

        fn get_content(&self, _url: &str) -> Result<Vec<u8>, BoxError> {
            Ok(b"poster".to_vec())
        }
    }

    struct MockStore {
        saved: Mutex<bool>,
    }

    impl TmdbImageStore for MockStore {
        fn save_image(&self, bytes: &[u8], suffix: &str) -> Result<String, BoxError> {
            assert_eq!(bytes, b"poster");

            assert_eq!(suffix, "jpg");

            *self.saved.lock().unwrap() = true;

            Ok("posters/test.jpg".to_owned())
        }
    }

    #[test]
    fn normalized_title_removes_spaces_and_case() {
        assert_eq!(
            normalized_title(Some("Summer Time Rendering")),
            "summertimerendering"
        );
    }

    #[test]
    fn candidate_selection_prefers_exact_title_without_episode_context() {
        let client = MockClient {
            responses: HashMap::new(),
        };

        let contents = vec![
            json!({
                "id": 1,
                "name": "Other",
                "genre_ids": [16]
            }),
            json!({
                "id": 2,
                "name": "Anime Title",
                "genre_ids": [16]
            }),
        ];

        let selected =
            select_tmdb_candidate(&client, &contents, "Anime Title", "zh", None, None, None)
                .unwrap()
                .unwrap();

        assert_eq!(selected["id"], 2);
    }

    #[test]
    fn candidate_selection_uses_episode_air_date_when_ambiguous() {
        let mut responses = HashMap::new();

        responses.insert(
            season_info_url(1, 1, "zh").unwrap(),
            json!({
                "episodes": [{
                    "episode_number": 3,
                    "air_date": "2024-01-01"
                }]
            }),
        );

        responses.insert(
            season_info_url(2, 1, "zh").unwrap(),
            json!({
                "episodes": [{
                    "episode_number": 3,
                    "air_date": "2024-05-01"
                }]
            }),
        );

        let client = MockClient { responses };

        let selected = select_tmdb_candidate(
            &client,
            &[
                json!({
                    "id": 1,
                    "name": "Anime",
                    "genre_ids": [16]
                }),
                json!({
                    "id": 2,
                    "name": "Anime",
                    "genre_ids": [16]
                }),
            ],
            "Anime",
            "zh",
            Some(1),
            Some(3),
            Some(NaiveDate::from_ymd_opt(2024, 5, 2).unwrap()),
        )
        .unwrap()
        .unwrap();

        assert_eq!(selected["id"], 2);
    }

    #[test]
    fn get_season_preserves_latest_valid_numbered_season_logic() {
        let seasons = vec![
            json!({
                "season": "第 1 季",
                "air_date": "2022-01-01",
                "poster_path": "/s1.jpg"
            }),
            json!({
                "season": "第 2 季",
                "air_date": "2024-01-01",
                "poster_path": "/s2.jpg"
            }),
        ];

        assert_eq!(
            get_season_at_year(&seasons, 2024,).unwrap(),
            (2, Some("/s2.jpg".to_owned()))
        );
    }

    #[test]
    fn full_tmdb_parser_can_run_without_real_network() {
        let search = search_url("Anime", "zh").unwrap();

        let info = info_url(10, "zh").unwrap();

        let mut responses = HashMap::new();

        responses.insert(
            search,
            json!({
                "results": [{
                    "id": 10,
                    "name": "Anime",
                    "genre_ids": [16]
                }]
            }),
        );

        responses.insert(
            info,
            json!({
                "name": "动画",
                "original_name": "Anime",
                "first_air_date": "2024-01-01",
                "vote_average": 8.5,
                "poster_path": "/poster.jpg",
                "seasons": [{
                    "name": "第 1 季",
                    "season_number": 1,
                    "air_date": "2024-01-01",
                    "episode_count": 12,
                    "poster_path": "/poster.jpg"
                }]
            }),
        );

        let client = MockClient { responses };

        let store = MockStore {
            saved: Mutex::new(false),
        };

        let result = tmdb_parser_with(&client, &store, "Anime", "zh", true, None, None, None)
            .unwrap()
            .unwrap();

        assert_eq!(result.id, 10);

        assert_eq!(result.title, "动画");

        assert_eq!(
            result.poster_link.as_deref(),
            Some("https://image.tmdb.org/t/p/w780/poster.jpg")
        );

        assert!(!*store.saved.lock().unwrap());
    }

    #[test]
    fn tmdb_helpers_cover_language_response_and_date_failures() {
        assert_eq!(language_code("zh").unwrap(), "zh-CN");
        assert_eq!(language_code("jp").unwrap(), "ja-JP");
        assert_eq!(language_code("en").unwrap(), "en-US");
        assert!(matches!(
            language_code("fr"),
            Err(TmdbParserError::UnsupportedLanguage(_))
        ));
        assert_eq!(normalized_title(None), "");

        let client = MockClient {
            responses: HashMap::from([
                (info_url(1, "zh").unwrap(), json!({"genres": [{"id": 16}]})),
                (
                    season_info_url(1, 1, "zh").unwrap(),
                    json!({"episodes": [
                        {"episode_number": 1, "air_date": ""},
                        {"episode_number": 2, "air_date": "bad-date"},
                    ]}),
                ),
            ]),
        };
        assert!(is_animation(&client, 1, "zh").unwrap());
        assert!(!is_animation_candidate(&client, &json!({"genre_ids": [18]}), "zh").unwrap());
        assert!(matches!(
            is_animation_candidate(&client, &json!({}), "zh"),
            Err(TmdbParserError::InvalidResponse(_))
        ));
        assert_eq!(episode_air_date(&client, 1, 1, 1, "zh").unwrap(), None);
        assert!(matches!(
            episode_air_date(&client, 1, 1, 2, "zh"),
            Err(TmdbParserError::InvalidDate(_))
        ));
        assert!(!is_animation(
            &MockClient {
                responses: HashMap::from([(
                    info_url(2, "zh").unwrap(),
                    json!({"genres": [{"id": 18}]}),
                )]),
            },
            2,
            "zh"
        )
        .unwrap());

        assert!(matches!(
            get_season_at_year(&[], 2024),
            Err(TmdbParserError::NoValidSeason)
        ));
        assert!(matches!(
            get_season_at_year(&[json!({"season": "第 1 季", "air_date": "bad"})], 2024),
            Err(TmdbParserError::InvalidDate(_))
        ));
        assert_eq!(
            tmdb_season_parser_with(&client, 1, 1, "zh").unwrap()["episodes"][0]["episode_number"],
            1
        );
    }

    #[test]
    fn tmdb_parser_uses_space_free_retry_and_caches_posters() {
        let mut responses = HashMap::new();
        responses.insert(
            search_url("Anime Title", "zh").unwrap(),
            json!({"results": []}),
        );
        responses.insert(
            search_url("AnimeTitle", "zh").unwrap(),
            json!({"results": [{"id": 11, "name": "AnimeTitle", "genre_ids": [16]}]}),
        );
        responses.insert(
            info_url(11, "zh").unwrap(),
            json!({
                "name": "动画",
                "original_name": "AnimeTitle",
                "first_air_date": "2024-01-01",
                "poster_path": "/poster.jpg",
                "seasons": [{
                    "name": "第 1 季",
                    "season_number": 1,
                    "air_date": "2024-01-01",
                    "episode_count": 12,
                    "poster_path": null
                }]
            }),
        );
        let store = MockStore {
            saved: Mutex::new(false),
        };
        let result = tmdb_parser_with(
            &MockClient { responses },
            &store,
            "Anime Title",
            "zh",
            false,
            None,
            None,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(result.id, 11);
        assert_eq!(result.poster_link.as_deref(), Some("posters/test.jpg"));
        assert!(*store.saved.lock().unwrap());
    }
}
