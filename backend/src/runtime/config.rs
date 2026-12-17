use std::path::PathBuf;
use std::sync::Arc;

use crate::module::checker::check_first_run_config;
use crate::module::conf::{set_runtime_log_level, LogLevel, Settings, LOG_PATH};
use crate::module::models::config::Config;
use crate::module::network::request_url::{
    proxy_config_from_settings, RequestUrl, RequestUrlConfig,
};
use crate::module::parser::analyser::mikan_parser::{FileImageStore, MikanParser};
use crate::module::parser::analyser::tmdb_parser::{FileTmdbImageStore, TmdbParser};
use crate::module::parser::title_parser::TitleParser;
use crate::module::rss::engine::ConfiguredRssSource;

use super::{AppRuntime, RuntimeError, RuntimeResult};

pub(super) fn request_url_from_settings(settings: &Settings) -> RuntimeResult<RequestUrl> {
    let config = RequestUrlConfig {
        proxy: proxy_config_from_settings(&settings.proxy).map_err(RuntimeError::network)?,
        ..RequestUrlConfig::default()
    };
    RequestUrl::new(config).map_err(RuntimeError::network)
}

impl AppRuntime {
    pub fn first_run(&self) -> bool {
        self.settings
            .read()
            .ok()
            .and_then(|settings| check_first_run_config(&settings.clone().into_config()).ok())
            .unwrap_or(false)
    }

    pub(super) fn request_url(&self) -> RuntimeResult<RequestUrl> {
        self.http_client
            .read()
            .map(|client| client.clone())
            .map_err(|_| RuntimeError::Lock("http client"))
    }

    pub(super) fn title_parser(&self) -> RuntimeResult<TitleParser> {
        let (language, default_filter) = self
            .settings
            .read()
            .map(|settings| {
                (
                    settings.rss_parser.language.clone(),
                    settings.rss_parser.filter.join(","),
                )
            })
            .map_err(|_| RuntimeError::Lock("settings"))?;
        let mikan = MikanParser::new(self.request_url()?, FileImageStore);
        let tmdb = TmdbParser::new(self.request_url()?, FileTmdbImageStore);

        let parser = TitleParser::new()
            .with_language(language)
            .with_default_filter(default_filter)
            .with_mikan_service(Arc::new(mikan))
            .with_tmdb_service(Arc::new(tmdb));

        Ok(parser)
    }

    pub(super) fn rss_source(&self) -> RuntimeResult<ConfiguredRssSource> {
        let default_filter = self
            .settings
            .read()
            .map_err(|_| RuntimeError::Lock("settings"))?
            .rss_parser
            .filter
            .join("|");
        Ok(ConfiguredRssSource::new(
            self.request_url()?,
            default_filter,
        ))
    }

    pub fn config(&self) -> RuntimeResult<Config> {
        self.settings
            .read()
            .map(|settings| settings.clone().into_config())
            .map_err(|_| RuntimeError::Lock("settings"))
    }

    pub fn update_config(&self, config: Config) -> RuntimeResult<()> {
        let was_active = self.program_active();
        let mut settings = self
            .settings
            .write()
            .map_err(|_| RuntimeError::Lock("settings"))?;
        let previous_worker_flags = (settings.rss_parser.enable, settings.bangumi_manage.enable);
        let path = settings.path().to_path_buf();
        let group_rules = settings.group_rules().cloned();
        let updated = Settings::from_config(config, path).with_group_rules(group_rules);
        let http_client = request_url_from_settings(&updated)?;
        updated.save().map_err(RuntimeError::config)?;
        let log_level = if updated.log.debug_enable {
            LogLevel::Debug
        } else {
            LogLevel::Info
        };
        let worker_topology_changed =
            previous_worker_flags != (updated.rss_parser.enable, updated.bangumi_manage.enable);
        *self
            .http_client
            .write()
            .map_err(|_| RuntimeError::Lock("http client"))? = http_client;
        *settings = updated;
        drop(settings);
        self.invalidate_download_client()?;
        self.clear_renamed_torrents()?;
        set_runtime_log_level(log_level);
        if was_active && worker_topology_changed {
            self.restart_program()?;
        }
        Ok(())
    }

    pub fn log_path(&self) -> RuntimeResult<PathBuf> {
        self.settings
            .read()
            .map(|_| PathBuf::from(LOG_PATH))
            .map_err(|_| RuntimeError::Lock("settings"))
    }
}
