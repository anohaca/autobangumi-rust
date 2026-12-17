use std::sync::Arc;

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

use crate::module::conf::Settings;
use crate::module::integration::ani_rss::{
    AniRssMetadataCache, AniRssRepository, TmdbEpisode, TmdbInfo, TmdbMetadataSource, TmdbSeason,
    TmdbSeasonDetails,
};
use crate::module::network::request_url::{
    proxy_config_from_settings, RequestUrl, RequestUrlConfig,
};
use crate::module::parser::analyser::tmdb_parser::{
    FileTmdbImageStore, TMDBInfo, TmdbParser, TmdbParserService,
};
use crate::server::auth::runtime_handle;
use crate::server::response::detail_response;
use crate::server::AppState;

pub(crate) const PREFIX: &str = "/integration";
pub(crate) const TAG: &str = "integration";

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new().route("/ani-rss", get(ani_rss_handler))
}

#[derive(Debug, Deserialize, Default)]
struct ForceQuery {
    #[serde(default)]
    force: bool,
}

struct RuntimeTmdbSource {
    parser: TmdbParser<RequestUrl, FileTmdbImageStore>,
}

impl RuntimeTmdbSource {
    fn new(settings: &Settings) -> Result<Self, String> {
        let request_config = RequestUrlConfig {
            proxy: proxy_config_from_settings(&settings.proxy)
                .map_err(|error| error.to_string())?,
            ..RequestUrlConfig::default()
        };
        let request_url = RequestUrl::new(request_config).map_err(|error| error.to_string())?;
        Ok(Self {
            parser: TmdbParser::new(request_url, FileTmdbImageStore),
        })
    }
}

impl TmdbMetadataSource for RuntimeTmdbSource {
    fn search(
        &self,
        title: &str,
        language: &str,
        test: bool,
    ) -> Result<Option<TmdbInfo>, crate::module::integration::ani_rss::BoxError> {
        self.parser
            .parse(title, language, test, None, None, None)
            .map(|value| value.map(map_tmdb_info))
            .map_err(|error| {
                Box::new(std::io::Error::other(error.to_string()))
                    as crate::module::integration::ani_rss::BoxError
            })
    }

    fn season(
        &self,
        tmdb_id: i64,
        season: i64,
        language: &str,
    ) -> Result<Option<TmdbSeasonDetails>, crate::module::integration::ani_rss::BoxError> {
        let value = self
            .parser
            .season_parser(tmdb_id, season, language)
            .map_err(|error| {
                Box::new(std::io::Error::other(error.to_string()))
                    as crate::module::integration::ani_rss::BoxError
            })?;
        let Some(episodes) = value.get("episodes").and_then(serde_json::Value::as_array) else {
            return Ok(None);
        };

        Ok(Some(TmdbSeasonDetails {
            episodes: episodes
                .iter()
                .map(|episode| TmdbEpisode {
                    air_date: episode
                        .get("air_date")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned),
                })
                .collect(),
        }))
    }
}

fn map_tmdb_info(info: TMDBInfo) -> TmdbInfo {
    TmdbInfo {
        id: info.id,
        title: info.title,
        original_title: info.original_title,
        season: info
            .season
            .into_iter()
            .map(|season| TmdbSeason {
                season_number: season
                    .get("season_number")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                air_date: season
                    .get("air_date")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                episode_count: season
                    .get("episode_count")
                    .and_then(serde_json::Value::as_i64),
            })
            .collect(),
        score: Some(info.score),
        poster_link: info.poster_link,
    }
}

async fn ani_rss_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ForceQuery>,
) -> Response {
    let runtime = match runtime_handle(&state) {
        Ok(runtime) => runtime,
        Err(error) => return error.into_response(),
    };

    let repository: Arc<dyn AniRssRepository> = runtime.clone();
    let settings = match runtime.settings.read() {
        Ok(settings) => settings.clone(),
        Err(_) => return detail_response(500, "settings lock poisoned"),
    };
    let force = query.force;
    let result = tokio::task::spawn_blocking(move || {
        let tmdb = RuntimeTmdbSource::new(&settings).map_err(|error| error.to_string())?;
        let tmdb: Arc<dyn TmdbMetadataSource> = Arc::new(tmdb);
        let cache =
            AniRssMetadataCache::new(repository, tmdb).map_err(|error| error.to_string())?;
        tokio::runtime::Handle::current()
            .block_on(cache.get_all(force))
            .map_err(|error| error.to_string())
    })
    .await;
    match result {
        Ok(Ok(payload)) => Json(payload).into_response(),
        Ok(Err(error)) => detail_response(500, error),
        Err(error) => detail_response(500, error),
    }
}
