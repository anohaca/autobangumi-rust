use std::collections::{HashMap, HashSet};
use std::env;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, RwLock};

mod auth;
mod bangumi;
mod config;
mod downloader;
mod episodes;
mod error;
mod program;
mod renamer;
mod rss;
mod workers;

use crate::module::conf::Settings;
use crate::module::database::bangumi::SqliteBangumiRepository;
use crate::module::database::downloaded_episode::SqliteDownloadedEpisodeRepository;
use crate::module::database::rss::SqliteRSSRepository;
use crate::module::database::torrent::SqliteTorrentRepository;
use crate::module::database::user::{SqliteUserRepository, UserDatabase};
use crate::module::database::AppDatabase;
use crate::module::downloader::download_client::DownloadClient;
use crate::module::models::torrent::EpisodeNumber;
use crate::module::network::request_url::RequestUrl;
use crate::module::security::jwt::app_pwd_key;
#[cfg(test)]
use crate::module::utils::path::{
    file_depth, leading_digits, parse_season_component, path_parts, path_to_bangumi,
};

pub use auth::{
    login_response_payload, response_cookies_header, token_payload, update_user_payload,
};
use config::request_url_from_settings;
pub use error::{RuntimeError, RuntimeMessage, RuntimeResult};
use workers::RuntimeWorkers;

pub const DEFAULT_DATABASE_PATH: &str = "data/data.db";

#[derive(Clone)]
pub struct AppRuntime {
    pub settings: Arc<RwLock<Settings>>,
    http_client: Arc<RwLock<RequestUrl>>,
    download_client: Arc<Mutex<Option<(u64, DownloadClient)>>>,
    download_client_generation: Arc<AtomicU64>,
    rss_refresh: Arc<Mutex<()>>,
    bangumi_mutation: Arc<Mutex<()>>,
    tmdb_metadata_failures: Arc<Mutex<HashMap<String, std::time::Instant>>>,
    renamed_torrents: Arc<Mutex<HashSet<String>>>,
    pub users: Arc<SqliteUserRepository>,
    pub bangumi: Arc<SqliteBangumiRepository>,
    pub rss: Arc<SqliteRSSRepository>,
    pub torrent: Arc<SqliteTorrentRepository>,
    pub downloaded_episode: Arc<SqliteDownloadedEpisodeRepository>,
    database: Option<Arc<AppDatabase>>,
    program_command: Arc<Mutex<()>>,
    workers: Arc<Mutex<RuntimeWorkers>>,
    pub jwt_key: Arc<str>,
    /// Whether the SQLite file was absent before repositories opened it.
    /// Python uses database existence for startup branching, while its public
    /// `first_run` property is based on whether the config is still default.
    pub database_missing: bool,
}

impl AppRuntime {
    pub fn open(settings: Settings) -> RuntimeResult<Self> {
        let http_client = request_url_from_settings(&settings)?;
        let database_path = database_path();
        let database_missing = !database_path.exists();
        let (database, repositories) =
            AppDatabase::open(&database_path).map_err(RuntimeError::storage)?;
        let database = Arc::new(database);
        let users = Arc::new(repositories.users);
        let bangumi = Arc::new(repositories.bangumi);
        let rss = Arc::new(repositories.rss);
        let torrent = Arc::new(repositories.torrent);
        let downloaded_episode = Arc::new(repositories.downloaded_episode);

        UserDatabase::new(Arc::clone(&users))
            .add_default_user()
            .map_err(RuntimeError::storage)?;

        Ok(Self {
            settings: Arc::new(RwLock::new(settings)),
            http_client: Arc::new(RwLock::new(http_client)),
            download_client: Arc::new(Mutex::new(None)),
            download_client_generation: Arc::new(AtomicU64::new(0)),
            rss_refresh: Arc::new(Mutex::new(())),
            bangumi_mutation: Arc::new(Mutex::new(())),
            tmdb_metadata_failures: Arc::new(Mutex::new(HashMap::new())),
            renamed_torrents: Arc::new(Mutex::new(HashSet::new())),
            users,
            bangumi,
            rss,
            torrent,
            downloaded_episode,
            database: Some(database),
            program_command: Arc::new(Mutex::new(())),
            workers: Arc::new(Mutex::new(RuntimeWorkers::default())),
            jwt_key: Arc::from(app_pwd_key().to_owned()),
            database_missing,
        })
    }

    pub fn from_repository(
        settings: Settings,
        users: SqliteUserRepository,
        bangumi: SqliteBangumiRepository,
        rss: SqliteRSSRepository,
        torrent: SqliteTorrentRepository,
        downloaded_episode: SqliteDownloadedEpisodeRepository,
        database_missing: bool,
    ) -> RuntimeResult<Self> {
        let http_client = request_url_from_settings(&settings)?;
        let users = Arc::new(users);
        let bangumi = Arc::new(bangumi);
        let rss = Arc::new(rss);
        let torrent = Arc::new(torrent);
        let downloaded_episode = Arc::new(downloaded_episode);

        UserDatabase::new(Arc::clone(&users))
            .add_default_user()
            .map_err(RuntimeError::storage)?;

        Ok(Self {
            settings: Arc::new(RwLock::new(settings)),
            http_client: Arc::new(RwLock::new(http_client)),
            download_client: Arc::new(Mutex::new(None)),
            download_client_generation: Arc::new(AtomicU64::new(0)),
            rss_refresh: Arc::new(Mutex::new(())),
            bangumi_mutation: Arc::new(Mutex::new(())),
            tmdb_metadata_failures: Arc::new(Mutex::new(HashMap::new())),
            renamed_torrents: Arc::new(Mutex::new(HashSet::new())),
            users,
            bangumi,
            rss,
            torrent,
            downloaded_episode,
            database: None,
            program_command: Arc::new(Mutex::new(())),
            workers: Arc::new(Mutex::new(RuntimeWorkers::default())),
            jwt_key: Arc::from(app_pwd_key().to_owned()),
            database_missing,
        })
    }
}

pub fn database_path() -> PathBuf {
    let configured =
        env::var("AB_DATABASE_PATH").unwrap_or_else(|_| DEFAULT_DATABASE_PATH.to_owned());

    configured
        .strip_prefix("sqlite:///")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(configured))
}

fn episode_number_as_f64(value: EpisodeNumber) -> f64 {
    match value {
        EpisodeNumber::Integer(value) => value as f64,
        EpisodeNumber::Float(value) => value,
    }
}

#[cfg(test)]
mod path_tests {
    use std::collections::HashMap;

    use super::auth::{RuntimeTokenProvider, SqliteAuthSecurity};
    use super::episodes::{insert_largest_local_episode, normalized_match_text};
    use super::rss::RuntimeRssRepository;
    use super::*;
    use crate::module::api::auth::{
        AccessTokenProvider, AuthSecurity, CookieOperation, LoginResponse, ResponseCookies,
        TokenResponse, UpdateUserResponse,
    };
    use crate::module::api::response::{ApiResponse, JsonResponseContent};
    use crate::module::integration::ani_rss::AniRssRepository;
    use crate::module::models::bangumi::{Bangumi, BangumiUpdate};
    use crate::module::models::config::Config;
    use crate::module::models::rss::{RSSItem, RSSUpdate};
    use crate::module::models::torrent::{DownloadedEpisode, EpisodeNumber, Torrent};
    use crate::module::models::user::UserUpdate;
    use crate::module::rss::engine::RssRepository;
    use crate::module::security::api::ACTIVE_USER;
    use serde_json::json;

    fn test_runtime() -> AppRuntime {
        test_runtime_with_config(Config::default())
    }

    fn test_runtime_with_fast_downloader_failure() -> AppRuntime {
        let mut config = Config::default();
        // Tests that expect downloader failures should not spend time retrying
        // authentication against the default qBittorrent host.
        config.downloader.r#type = "unsupported".to_owned();
        test_runtime_with_config(config)
    }

    fn test_runtime_with_config(config: Config) -> AppRuntime {
        test_runtime_with_config_at(config, "/tmp/autobangumi-runtime-test.json")
    }

    fn test_runtime_with_config_at(
        config: Config,
        path: impl Into<std::path::PathBuf>,
    ) -> AppRuntime {
        AppRuntime::from_repository(
            Settings::from_config(config, path),
            SqliteUserRepository::open_in_memory().unwrap(),
            SqliteBangumiRepository::open_in_memory().unwrap(),
            SqliteRSSRepository::open_in_memory().unwrap(),
            SqliteTorrentRepository::open_in_memory().unwrap(),
            SqliteDownloadedEpisodeRepository::open_in_memory().unwrap(),
            false,
        )
        .unwrap()
    }

    fn assert_business_status(result: RuntimeResult<RuntimeMessage>, expected: u16) {
        match result.unwrap_err() {
            RuntimeError::Business { status_code, .. } => assert_eq!(status_code, expected),
            error => panic!("expected business error {expected}, got {error}"),
        }
    }

    #[test]
    fn runtime_rename_path_parser_matches_python_prefix_rules() {
        assert_eq!(parse_season_component("S03E04"), Some(3));
        assert_eq!(parse_season_component("Season 2"), Some(2));
        assert_eq!(parse_season_component("season 2"), Some(2));
        assert_eq!(parse_season_component("s03"), None);
        assert_eq!(parse_season_component("S"), None);
    }

    #[test]
    fn runtime_path_and_episode_helpers_cover_normalization_and_replacement() {
        assert_eq!(episode_number_as_f64(EpisodeNumber::Integer(3)), 3.0);
        assert_eq!(episode_number_as_f64(EpisodeNumber::Float(3.5)), 3.5);
        assert_eq!(
            normalized_match_text("Ａbc 中文 カタカナ !"),
            "abc中文カタカナ"
        );
        assert_eq!(
            path_parts("/downloads\\Bangumi//Show/"),
            vec!["downloads", "Bangumi", "Show"]
        );
        assert_eq!(
            path_to_bangumi("/downloads/Bangumi/Show/Season 2", "/downloads/Bangumi"),
            ("Show".to_owned(), 2)
        );
        assert_eq!(file_depth("episode.mkv"), 1);
        assert_eq!(file_depth("folder/episode.mkv"), 2);
        assert_eq!(file_depth("/folder/episode.mkv"), 3);
        assert_eq!(leading_digits("123abc"), "123");
        assert_eq!(leading_digits("abc"), "");

        let mut episodes = HashMap::new();
        let episode = |size| DownloadedEpisode {
            id: None,
            bangumi_id: 1,
            season: 1,
            episode: 2.0,
            name: String::new(),
            torrent_hash: None,
            size,
            completed_at: 0,
        };
        insert_largest_local_episode(&mut episodes, episode(10));
        insert_largest_local_episode(&mut episodes, episode(5));
        assert_eq!(episodes.get(&(1, 2.0_f64.to_bits())).unwrap().size, 10);
        insert_largest_local_episode(&mut episodes, episode(20));
        assert_eq!(episodes.get(&(1, 2.0_f64.to_bits())).unwrap().size, 20);
    }

    #[test]
    fn runtime_http_payload_helpers_match_api_shapes() {
        let token = TokenResponse {
            access_token: "token".to_owned(),
            token_type: "bearer".to_owned(),
        };
        assert_eq!(
            token_payload(&token),
            json!({"access_token":"token", "token_type":"bearer"})
        );
        let updated = UpdateUserResponse {
            access_token: "new".to_owned(),
            token_type: "bearer".to_owned(),
            message: "ok".to_owned(),
        };
        assert_eq!(update_user_payload(&updated)["message"], "ok");
        assert_eq!(login_response_payload(&LoginResponse::Token(token)).0, 200);
        let error = LoginResponse::Error(ApiResponse {
            status_code: 401,
            content: JsonResponseContent {
                msg_en: "failed".to_owned(),
                msg_zh: "失败".to_owned(),
            },
        });
        let (status, body) = login_response_payload(&error);
        assert_eq!(status, 401);
        assert_eq!(body["msg_zh"], "失败");

        let mut cookies = ResponseCookies::default();
        cookies.set_token("token".to_owned());
        cookies.delete_token();
        let headers = response_cookies_header(&cookies);
        assert!(headers[0].starts_with("token=token"));
        assert!(headers[0].contains("HttpOnly"));
        assert!(headers[0].contains("SameSite=Lax"));
        assert!(headers[0].contains("Max-Age=86400"));
        assert!(headers[1].starts_with("token="));
        assert!(headers[1].contains("Max-Age=0"));
        assert!(headers[1].contains("SameSite=Lax"));
        assert!(matches!(cookies.operations[0], CookieOperation::Set(_)));
    }

    #[test]
    fn scheduler_rss_refresh_skips_when_another_refresh_is_in_flight() {
        let runtime = test_runtime_with_fast_downloader_failure();
        let _guard = runtime.rss_refresh.lock().unwrap();
        assert!(runtime.refresh_rss(None).is_ok());
    }

    #[test]
    fn program_status_is_not_blocked_while_stop_joins_workers() {
        let runtime = test_runtime();
        {
            let mut workers = runtime.workers.lock().unwrap();
            workers.state = workers::ProgramState::Running;
            workers.rss_expected = true;
            workers.rss = Some(std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(400));
            }));
        }

        let stopping_runtime = runtime.clone();
        let stopper = std::thread::spawn(move || stopping_runtime.stop_program().unwrap());
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
        loop {
            let stopping = runtime
                .workers
                .lock()
                .map(|workers| workers.state == workers::ProgramState::Stopping)
                .unwrap_or(false);
            if stopping || std::time::Instant::now() >= deadline {
                assert!(stopping, "stop command did not enter Stopping state");
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        let started = std::time::Instant::now();
        assert!(!runtime.program_status());
        assert!(started.elapsed() < std::time::Duration::from_millis(100));
        stopper.join().unwrap();
    }

    #[test]
    fn config_worker_topology_change_is_applied_by_backend() {
        let path = std::env::temp_dir().join(format!(
            "autobangumi-runtime-config-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let initial = Config::default();
        let runtime = test_runtime_with_config_at(initial.clone(), path.clone());
        {
            let mut workers = runtime.workers.lock().unwrap();
            workers.state = workers::ProgramState::Running;
            workers.rss_expected = true;
            workers.rename_expected = true;
        }

        let mut updated = initial;
        updated.rss_parser.enable = false;
        updated.bangumi_manage.enable = false;
        runtime.update_config(updated).unwrap();

        assert!(runtime.program_status());
        let workers = runtime.workers.lock().unwrap();
        assert!(!workers.rss_expected);
        assert!(!workers.rename_expected);
        drop(workers);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn runtime_facades_cover_sqlite_crud_and_auth_paths() {
        let mut first_run_runtime = test_runtime();
        first_run_runtime.database_missing = true;
        assert!(first_run_runtime.startup_program().is_ok());

        let runtime = test_runtime();
        assert!(!runtime.program_status());
        assert_business_status(runtime.stop_program(), 406);
        assert!(runtime.first_run());
        assert!(runtime.config().is_ok());
        assert!(runtime.log_path().is_ok());
        assert_business_status(runtime.update_bangumi(999, BangumiUpdate::default()), 406);
        assert_business_status(runtime.delete_bangumi_with_file(999, false), 406);
        assert_business_status(runtime.set_bangumi_deleted(999, true), 406);
        assert_business_status(runtime.refresh_posters(Some(999)), 406);
        let error_runtime = test_runtime_with_fast_downloader_failure();
        assert!(error_runtime.refresh_rss(None).is_err());
        assert!(error_runtime.refresh_rss_api(None).is_err());
        assert!(error_runtime.eps_complete_cycle().is_ok());
        let unconfigured = Bangumi {
            official_title: "未配置番剧".to_owned(),
            title_raw: "Unconfigured".to_owned(),
            rss_link: "https://example.com/rss".to_owned(),
            ..Bangumi::default()
        };
        assert!(error_runtime.collect_bangumi(unconfigured.clone()).is_err());
        assert!(error_runtime.subscribe_bangumi(unconfigured, None).is_err());

        let added = runtime.add_rss(RSSItem {
            name: Some("测试订阅".to_owned()),
            url: "https://example.com/rss2".to_owned(),
            ..RSSItem::default()
        });
        assert!(added.is_ok());
        assert_business_status(
            runtime.add_rss(RSSItem {
                name: Some("重复".to_owned()),
                url: "https://example.com/rss2".to_owned(),
                ..RSSItem::default()
            }),
            406,
        );
        let rss_id = runtime.all_rss().unwrap()[0].id.unwrap();
        assert!(runtime.set_rss_enabled_one(rss_id, false).unwrap());
        assert!(runtime
            .update_rss(
                rss_id,
                RSSUpdate {
                    name: Some("更新订阅".to_owned()),
                    ..RSSUpdate::default()
                }
            )
            .unwrap());
        assert_eq!(
            runtime.all_rss().unwrap()[0].name.as_deref(),
            Some("更新订阅")
        );
        assert!(runtime.set_rss_enabled(&[rss_id], true).is_ok());

        assert_business_status(runtime.set_rss_enabled(&[], true), 406);
        assert_business_status(runtime.set_rss_enabled(&[999], true), 406);
        assert_business_status(runtime.delete_rss_list(&[]), 406);
        assert_business_status(runtime.delete_rss_list(&[999]), 406);
        assert_business_status(runtime.delete_rss_list(&[rss_id, 999]), 406);
        assert!(runtime.rss.by_id(rss_id).unwrap().is_some());

        let duplicate_rss = runtime.add_rss(RSSItem {
            name: Some("重复批量测试".to_owned()),
            url: "https://example.com/duplicate-batch".to_owned(),
            ..RSSItem::default()
        });
        assert!(duplicate_rss.is_ok());
        let duplicate_rss_id = runtime
            .all_rss()
            .unwrap()
            .iter()
            .find(|rss| rss.url == "https://example.com/duplicate-batch")
            .and_then(|rss| rss.id)
            .unwrap();
        assert!(runtime
            .delete_rss_list(&[duplicate_rss_id, duplicate_rss_id])
            .is_ok());
        assert!(runtime.rss.by_id(duplicate_rss_id).unwrap().is_none());

        let bangumi = Bangumi {
            id: Some(1),
            official_title: "示例番剧".to_owned(),
            title_raw: "Example Anime".to_owned(),
            rss_link: "https://example.com/rss".to_owned(),
            ..Bangumi::default()
        };
        assert!(runtime.bangumi.insert_unique(bangumi.clone()));
        assert!(runtime.bangumi.insert_unique(Bangumi {
            id: Some(2),
            official_title: "第二示例番剧".to_owned(),
            title_raw: "Second Example Anime".to_owned(),
            rss_link: "https://example.com/rss".to_owned(),
            ..Bangumi::default()
        }));
        assert_eq!(runtime.all_bangumi().len(), 2);
        assert_eq!(runtime.bangumi_by_id(1).unwrap().official_title, "示例番剧");
        assert!(runtime.set_bangumi_deleted(1, true).is_ok());
        assert!(runtime.set_bangumi_deleted(1, false).is_ok());
        assert!(runtime
            .set_bangumi_deleted_list_with_file(&[2, 2], true, false)
            .is_ok());
        assert!(runtime.bangumi_by_id(2).unwrap().deleted);

        assert_business_status(
            runtime.set_bangumi_deleted_list_with_file(&[1, 999], true, false),
            406,
        );
        assert!(!runtime.bangumi_by_id(1).unwrap().deleted);

        runtime
            .torrent
            .save(Torrent {
                id: None,
                bangumi_id: Some(1),
                rss_id: Some(rss_id),
                name: "[Group] Example Anime - 01".to_owned(),
                url: "https://example.com/torrent".to_owned(),
                ..Torrent::default()
            })
            .unwrap();
        runtime
            .downloaded_episode
            .downloaded_episode_save(DownloadedEpisode {
                id: None,
                bangumi_id: 1,
                season: 1,
                episode: 1.0,
                name: "Example Anime - 01.mkv".to_owned(),
                torrent_hash: None,
                size: 10,
                completed_at: 1,
            })
            .unwrap();
        assert_eq!(runtime.torrents_by_rss(rss_id).unwrap().len(), 1);
        assert_eq!(runtime.episodes_by_bangumi(1).unwrap().len(), 1);
        assert_eq!(
            runtime.latest_downloaded_episodes().unwrap().get(&1),
            Some(&1.0)
        );
        assert!(runtime.delete_bangumi_with_file(1, false).is_ok());
        assert_eq!(
            runtime.torrent.find_by_id(1).unwrap().unwrap().bangumi_id,
            None
        );
        assert!(runtime.delete_bangumi_with_file(2, false).is_ok());
        assert!(runtime.all_bangumi().is_empty());
        assert!(runtime.episodes_by_bangumi(1).unwrap().is_empty());
        assert!(runtime.delete_rss_list(&[rss_id]).is_ok());
        assert!(runtime.all_rss().unwrap().is_empty());

        let security = SqliteAuthSecurity {
            users: Arc::clone(&runtime.users),
        };
        ACTIVE_USER.write().unwrap().clear();
        assert!(security.auth_user("admin", "adminadmin").unwrap().status);
        assert_eq!(
            ACTIVE_USER.read().unwrap().as_slice(),
            &["admin".to_owned()]
        );
        assert!(security
            .update_user_info(
                &UserUpdate {
                    username: Some("operator".to_owned()),
                    password: None,
                },
                "admin",
            )
            .unwrap());
        security.replace_active_user("admin", "operator").unwrap();
        assert_eq!(
            ACTIVE_USER.read().unwrap().as_slice(),
            &["operator".to_owned()]
        );
        security.remove_active_user("operator").unwrap();
        assert!(ACTIVE_USER.read().unwrap().is_empty());

        let token = RuntimeTokenProvider {
            key: Arc::from("runtime-test-key"),
        }
        .create_access_token("operator", 60)
        .unwrap();
        assert!(!token.is_empty());
    }

    #[test]
    fn adding_second_aggregate_rss_persists_optional_deduplication() {
        let path = std::env::temp_dir().join(format!(
            "autobangumi-runtime-aggregate-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (database, repositories) = AppDatabase::open(&path).unwrap();
        let runtime = AppRuntime::from_repository(
            Settings::from_config(Config::default(), &path),
            repositories.users,
            repositories.bangumi,
            repositories.rss,
            repositories.torrent,
            repositories.downloaded_episode,
            false,
        )
        .unwrap();
        drop(database);

        for (suffix, deduplicate) in [("first", false), ("second", true), ("third", false)] {
            assert!(runtime
                .add_rss(RSSItem {
                    name: Some(format!("aggregate-{suffix}")),
                    url: format!("https://example.com/aggregate/{suffix}"),
                    aggregate: true,
                    aggregate_deduplicate: deduplicate,
                    ..RSSItem::default()
                })
                .is_ok());
        }

        let rows = runtime.all_rss().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(!rows[0].aggregate_deduplicate);
        assert!(rows[1].aggregate_deduplicate);
        assert!(!rows[2].aggregate_deduplicate);

        drop(runtime);
        let reloaded = SqliteRSSRepository::open(&path).unwrap();
        assert!(reloaded
            .all()
            .unwrap()
            .iter()
            .any(|rss| rss.aggregate_deduplicate));
        drop(reloaded);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn bangumi_delete_keeps_database_rows_when_downloader_delete_fails() {
        let runtime = test_runtime_with_fast_downloader_failure();
        assert!(runtime.bangumi.insert_unique(Bangumi {
            id: Some(77),
            official_title: "Downloader failure".to_owned(),
            title_raw: "Downloader failure".to_owned(),
            ..Bangumi::default()
        }));
        runtime
            .torrent
            .save(Torrent {
                id: Some(77),
                bangumi_id: Some(77),
                url: "https://example.com/downloader-failure".to_owned(),
                ..Torrent::default()
            })
            .unwrap();

        assert!(runtime.delete_bangumi_with_file(77, true).is_err());
        assert!(runtime.bangumi_by_id(77).is_some());
        assert_eq!(
            runtime.torrent.find_by_id(77).unwrap().unwrap().bangumi_id,
            Some(77)
        );
    }

    #[test]
    fn file_backed_fallback_delete_detaches_torrent_before_parent_delete() {
        let path = std::env::temp_dir().join(format!(
            "autobangumi-runtime-fallback-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (database, repositories) = AppDatabase::open(&path).unwrap();
        repositories.bangumi.insert_unique(Bangumi {
            id: Some(88),
            official_title: "File fallback".to_owned(),
            title_raw: "File fallback".to_owned(),
            ..Bangumi::default()
        });
        repositories
            .torrent
            .save(Torrent {
                id: Some(88),
                bangumi_id: Some(88),
                url: "https://example.com/file-fallback".to_owned(),
                ..Torrent::default()
            })
            .unwrap();
        drop(database);

        let runtime = AppRuntime::from_repository(
            Settings::from_config(Config::default(), &path),
            repositories.users,
            repositories.bangumi,
            repositories.rss,
            repositories.torrent,
            repositories.downloaded_episode,
            false,
        )
        .unwrap();

        assert!(runtime.delete_bangumi_with_file(88, false).is_ok());
        assert!(runtime.bangumi_by_id(88).is_none());
        assert_eq!(
            runtime.torrent.find_by_id(88).unwrap().unwrap().bangumi_id,
            None
        );

        drop(runtime);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn runtime_rss_repository_queries_candidates_and_updates_refresh_state() {
        let runtime = test_runtime();
        let mut repository = RuntimeRssRepository::new(&runtime);
        assert!(runtime
            .rss
            .insert_unique(RSSItem {
                id: Some(7),
                name: Some("RSS".to_owned()),
                url: "https://example.com/rss".to_owned(),
                ..RSSItem::default()
            })
            .unwrap());
        assert_eq!(repository.rss_search_id(7).unwrap().unwrap().id, Some(7));
        assert_eq!(repository.rss_search_active().unwrap().len(), 1);

        let existing = runtime
            .torrent
            .save(Torrent {
                id: None,
                rss_id: Some(7),
                url: "https://example.com/known".to_owned(),
                ..Torrent::default()
            })
            .unwrap();
        let new_torrents = repository
            .torrent_check_new(vec![
                existing.clone(),
                Torrent {
                    url: "https://example.com/new".to_owned(),
                    ..Torrent::default()
                },
            ])
            .unwrap();
        assert_eq!(new_torrents.len(), 1);
        repository
            .torrent_mark_downloaded(&mut existing.clone())
            .unwrap();
        let mut retry = existing.clone();
        repository.torrent_schedule_retry(&mut retry).unwrap();
        repository
            .torrent_add_all(&[Torrent {
                url: "https://example.com/added".to_owned(),
                ..Torrent::default()
            }])
            .unwrap();

        runtime.bangumi.insert_unique(Bangumi {
            id: Some(1),
            official_title: "示例".to_owned(),
            title_raw: "Example".to_owned(),
            ..Bangumi::default()
        });
        assert!(repository
            .bangumi_match_torrent("[Group] Example - 01 [1080p]")
            .unwrap()
            .is_some());
        assert!(repository
            .bangumi_match_list(
                &[Torrent {
                    name: "[Group] Example - 01 [1080p]".to_owned(),
                    ..Torrent::default()
                }],
                "https://example.com/secondary-rss",
            )
            .unwrap()
            .is_empty());
        assert!(runtime
            .bangumi
            .by_id(1)
            .unwrap()
            .rss_link
            .contains("https://example.com/secondary-rss"));
        repository
            .bangumi_add_all(&[Bangumi {
                id: Some(2),
                official_title: "第二".to_owned(),
                title_raw: "Second".to_owned(),
                ..Bangumi::default()
            }])
            .unwrap();
        repository
            .downloaded_episode_upsert(DownloadedEpisode {
                id: None,
                bangumi_id: 1,
                season: 1,
                episode: 2.0,
                name: "Example - 02".to_owned(),
                torrent_hash: None,
                size: 1,
                completed_at: 1,
            })
            .unwrap();
        assert!(runtime.rss.delete(7).is_ok());
        assert!(repository.rss_search_id(7).unwrap().is_none());
    }

    #[test]
    fn aggregate_rss_dedup_ignores_plain_and_current_source_torrents() {
        let path = std::env::temp_dir().join(format!(
            "autobangumi-runtime-aggregate-filter-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (database, repositories) = AppDatabase::open(&path).unwrap();
        let runtime = AppRuntime::from_repository(
            Settings::from_config(Config::default(), &path),
            repositories.users,
            repositories.bangumi,
            repositories.rss,
            repositories.torrent,
            repositories.downloaded_episode,
            false,
        )
        .unwrap();
        drop(database);
        for (id, aggregate) in [(1, true), (2, true), (3, false)] {
            assert!(runtime
                .rss
                .insert_unique(RSSItem {
                    id: Some(id),
                    url: format!("https://example.com/rss/{id}"),
                    aggregate,
                    ..RSSItem::default()
                })
                .unwrap());
        }

        let save = |rss_id, url: &str| {
            runtime
                .torrent
                .save(Torrent {
                    rss_id: Some(rss_id),
                    url: url.to_owned(),
                    ..Torrent::default()
                })
                .unwrap();
        };
        save(
            1,
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
        );
        save(
            2,
            "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01",
        );
        save(
            3,
            "magnet:?xt=urn:btih:fedcba9876543210fedcba9876543210fedcba98",
        );

        let mut repository = RuntimeRssRepository::new(&runtime);
        let filtered = repository
            .torrent_filter_other_aggregate_duplicates(
                vec![
                    Torrent {
                        name: "duplicate-from-other-aggregate".to_owned(),
                        rss_id: Some(2),
                        url: "magnet:?xt=urn:btih:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH&dn=rewritten"
                            .to_owned(),
                        ..Torrent::default()
                    },
                    Torrent {
                        name: "duplicate-from-plain-rss".to_owned(),
                        rss_id: Some(2),
                        url: "magnet:?xt=urn:btih:fedcba9876543210fedcba9876543210fedcba98"
                            .to_owned(),
                        ..Torrent::default()
                    },
                    Torrent {
                        name: "same-source-history".to_owned(),
                        rss_id: Some(2),
                        url: "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01"
                            .to_owned(),
                        ..Torrent::default()
                    },
                    Torrent {
                        name: "new-item".to_owned(),
                        rss_id: Some(2),
                        url: "magnet:?xt=urn:btih:1234567890abcdef1234567890abcdef12345678"
                            .to_owned(),
                        ..Torrent::default()
                    },
                ],
                2,
            )
            .unwrap();

        assert_eq!(
            filtered
                .iter()
                .map(|torrent| torrent.name.as_str())
                .collect::<Vec<_>>(),
            vec![
                "duplicate-from-plain-rss",
                "same-source-history",
                "new-item"
            ]
        );
        drop(runtime);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn rss_delete_waits_for_refresh_lock() {
        use std::sync::mpsc;
        use std::time::Duration;

        let runtime = test_runtime();
        assert!(runtime
            .rss
            .insert_unique(RSSItem {
                id: Some(42),
                url: "https://example.com/locked-delete".to_owned(),
                ..RSSItem::default()
            })
            .unwrap());

        let guard = runtime.rss_refresh.lock().unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let worker_runtime = runtime.clone();
        std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            done_tx
                .send(worker_runtime.delete_rss(42).unwrap())
                .unwrap();
        });

        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(done_rx.try_recv().is_err());
        drop(guard);
        assert!(done_rx.recv_timeout(Duration::from_secs(1)).unwrap());
    }

    #[test]
    fn bangumi_delete_waits_for_mutation_lock() {
        use std::sync::mpsc;
        use std::time::Duration;

        let runtime = test_runtime();
        assert!(runtime.bangumi.insert_unique(Bangumi {
            id: Some(55),
            official_title: "锁定番剧".to_owned(),
            title_raw: "Locked Anime".to_owned(),
            ..Bangumi::default()
        }));

        let guard = runtime.bangumi_mutation.lock().unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let worker_runtime = runtime.clone();
        std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            done_tx
                .send(worker_runtime.delete_bangumi_with_file(55, false))
                .unwrap();
        });

        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(done_rx.try_recv().is_err());
        drop(guard);
        assert!(done_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .is_ok());
    }
}
