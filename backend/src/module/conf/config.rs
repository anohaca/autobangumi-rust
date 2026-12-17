use crate::module::__version__::VERSION as SOURCE_VERSION;
use crate::module::models::config::Config;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::env;
use std::error::Error;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::r#const::{convert_env_value, EnvConvertError, ENV_TO_ATTR};

pub const CONFIG_ROOT: &str = "config";
pub const DEV_VERSION: &str = "DEV_VERSION";

/// Python imports `module.__version__.VERSION` and falls back to DEV_VERSION.
/// A release build can override the source version with
/// `AUTOBANGUMI_VERSION=<version>`; otherwise use the checked-in version.
pub const VERSION: &str = match option_env!("AUTOBANGUMI_VERSION") {
    Some(version) => version,
    None => SOURCE_VERSION,
};

/// Equivalent logical value of Python `CONFIG_PATH`.
///
/// Initialization is lazy and does not perform configuration-file I/O.
/// Failure to obtain the current directory falls back to a relative path
/// instead of panicking.
pub static CONFIG_PATH: LazyLock<PathBuf> = LazyLock::new(|| {
    let relative = config_path_for_version(VERSION);

    match env::current_dir() {
        Ok(current_dir) => current_dir.join(relative),
        Err(_) => relative,
    }
});

pub fn config_path_for_version(version: &str) -> PathBuf {
    if version == DEV_VERSION {
        PathBuf::from(CONFIG_ROOT).join("config_dev.json")
    } else {
        PathBuf::from(CONFIG_ROOT).join("config.json")
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    config: Config,
    path: PathBuf,

    /// The current migrated `models::config::Config` does not declare
    /// `group_rules`, while the Python Settings class exposed a dynamic
    /// property for it. Preserve a loaded JSON value separately when present.
    group_rules: Option<Value>,
}

impl Settings {
    pub fn from_config(config: Config, path: impl Into<PathBuf>) -> Self {
        Self {
            config,
            path: path.into(),
            group_rules: None,
        }
    }

    pub fn with_group_rules(mut self, group_rules: Option<Value>) -> Self {
        self.group_rules = group_rules;
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn into_config(self) -> Config {
        self.config
    }

    /// Equivalent to the Python `group_rules` property without assuming that
    /// the dynamically-added key exists.
    pub fn group_rules(&self) -> Option<&Value> {
        self.group_rules.as_ref()
    }

    pub fn load() -> Result<Self, SettingsError> {
        Self::load_from_path(CONFIG_PATH.as_path())
    }

    pub fn load_from_path(path: impl AsRef<Path>) -> Result<Self, SettingsError> {
        let path = path.as_ref();

        let file = File::open(path).map_err(SettingsError::Io)?;

        let raw: Value = serde_json::from_reader(file).map_err(SettingsError::Json)?;

        Self::from_json_value(raw, path.to_path_buf())
    }

    /// First-run initialization equivalent to Python `init()`:
    ///
    /// 1. read `.env`
    /// 2. overlay real process environment variables
    /// 3. apply ENV_TO_ATTR conversions
    /// 4. save resulting JSON configuration
    pub fn init() -> Result<Self, SettingsError> {
        Self::init_at(CONFIG_PATH.as_path(), Path::new(".env"))
    }

    pub fn init_at(
        config_path: impl AsRef<Path>,
        dotenv_path: impl AsRef<Path>,
    ) -> Result<Self, SettingsError> {
        let dotenv = load_dotenv_file(dotenv_path.as_ref())?;

        let mut environment = dotenv;

        // python-dotenv defaults to override=False, therefore the existing
        // process environment takes precedence over values read from .env.
        environment.extend(env::vars());

        Self::init_at_with_env(config_path, &environment)
    }

    /// Explicit environment injection makes initialization deterministic and
    /// testable without changing process-global environment variables.
    pub fn init_at_with_env(
        config_path: impl AsRef<Path>,
        environment: &HashMap<String, String>,
    ) -> Result<Self, SettingsError> {
        let config = apply_env_overrides(Config::default(), environment)?;

        let settings = Self::from_config(config, config_path.as_ref());

        settings.save()?;

        Ok(settings)
    }

    /// Equivalent to Python `Settings.__init__`:
    ///
    /// - existing config -> load then save
    /// - missing config -> initialize from `.env` and environment
    pub fn load_or_init() -> Result<Self, SettingsError> {
        Self::load_or_init_at(CONFIG_PATH.as_path(), Path::new(".env"))
    }

    pub fn load_or_init_at(
        config_path: impl AsRef<Path>,
        dotenv_path: impl AsRef<Path>,
    ) -> Result<Self, SettingsError> {
        let config_path = config_path.as_ref();

        if config_path.exists() {
            let settings = Self::load_from_path(config_path)?;

            settings.save()?;

            Ok(settings)
        } else {
            Self::init_at(config_path, dotenv_path)
        }
    }

    pub fn save(&self) -> Result<(), SettingsError> {
        let mut value = serde_json::to_value(&self.config).map_err(SettingsError::Json)?;

        if let Some(group_rules) = &self.group_rules {
            if let Some(object) = value.as_object_mut() {
                object.insert("group_rules".to_owned(), group_rules.clone());
            }
        }

        self.save_value(&value)
    }

    /// Rust equivalent of Python `save(config_dict=...)` for callers that
    /// already have a JSON object to persist.
    pub fn save_value(&self, value: &Value) -> Result<(), SettingsError> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(SettingsError::Io)?;
            }
        }

        let file_name = self
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("config.json");
        let temporary_path = self
            .path
            .with_file_name(format!(".{file_name}.tmp-{}", std::process::id()));

        let result = (|| {
            let mut file = File::create(&temporary_path).map_err(SettingsError::Io)?;

            serde_json::to_writer_pretty(&mut file, value).map_err(SettingsError::Json)?;

            file.write_all(b"\n").map_err(SettingsError::Io)?;
            file.sync_all().map_err(SettingsError::Io)?;
            fs::rename(&temporary_path, &self.path).map_err(SettingsError::Io)
        })();

        if result.is_err() {
            let _ = fs::remove_file(&temporary_path);
        }

        result
    }

    fn from_json_value(raw: Value, path: PathBuf) -> Result<Self, SettingsError> {
        let group_rules = raw.get("group_rules").cloned();

        let config = serde_json::from_value::<Config>(raw).map_err(SettingsError::Json)?;

        Ok(Self {
            config,
            path,
            group_rules,
        })
    }
}

impl Deref for Settings {
    type Target = Config;

    fn deref(&self) -> &Self::Target {
        &self.config
    }
}

impl DerefMut for Settings {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.config
    }
}

/// Applies environment bindings to the current Config schema.
pub fn apply_env_overrides(
    config: Config,
    environment: &HashMap<String, String>,
) -> Result<Config, SettingsError> {
    let mut value = serde_json::to_value(config).map_err(SettingsError::Json)?;

    let root = value
        .as_object_mut()
        .ok_or(SettingsError::InvalidConfigRoot)?;

    for binding in ENV_TO_ATTR {
        let Some(raw) = environment.get(binding.env) else {
            continue;
        };

        let converted = convert_env_value(binding, raw).map_err(SettingsError::Env)?;

        let section = root
            .entry(binding.section.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));

        let section = section
            .as_object_mut()
            .ok_or_else(|| SettingsError::InvalidSection(binding.section.to_owned()))?;

        section.insert(binding.attr.to_owned(), converted);
    }

    serde_json::from_value(value).map_err(SettingsError::Json)
}

/// Minimal safe `.env` reader used only for Settings first-run initialization.
///
/// Supported forms include:
///
/// - KEY=value
/// - KEY="value"
/// - KEY='value'
/// - export KEY=value
/// - comments and empty lines
///
/// This intentionally avoids mutating the process environment.
pub fn load_dotenv_file(path: &Path) -> Result<HashMap<String, String>, SettingsError> {
    if !path.exists() {
        return Ok(HashMap::new());
    }

    let content = fs::read_to_string(path).map_err(SettingsError::Io)?;

    let mut values = HashMap::new();

    for (line_number, raw_line) in content.lines().enumerate() {
        let mut line = raw_line.trim();

        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim_start();
        }

        let Some((key, raw_value)) = line.split_once('=') else {
            return Err(SettingsError::InvalidDotenvLine {
                line: line_number + 1,
                content: raw_line.to_owned(),
            });
        };

        let key = key.trim();

        if key.is_empty() {
            return Err(SettingsError::InvalidDotenvLine {
                line: line_number + 1,
                content: raw_line.to_owned(),
            });
        }

        let value = parse_dotenv_value(raw_value.trim());

        values.insert(key.to_owned(), value);
    }

    Ok(values)
}

fn parse_dotenv_value(value: &str) -> String {
    if value.len() >= 2 {
        let bytes = value.as_bytes();

        let quoted = (bytes[0] == b'"' && bytes[value.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[value.len() - 1] == b'\'');

        if quoted {
            return value[1..value.len() - 1].to_owned();
        }
    }

    match value.find(" #") {
        Some(index) => value[..index].trim_end().to_owned(),
        None => value.to_owned(),
    }
}

#[derive(Debug)]
pub enum SettingsError {
    Io(io::Error),
    Json(serde_json::Error),
    Env(EnvConvertError),
    InvalidConfigRoot,
    InvalidSection(String),
    InvalidDotenvLine { line: usize, content: String },
    GlobalInitializationFailed,
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => {
                write!(f, "settings I/O error: {error}")
            }
            Self::Json(error) => {
                write!(f, "settings JSON error: {error}")
            }
            Self::Env(error) => {
                write!(f, "environment conversion error: {error}")
            }
            Self::InvalidConfigRoot => f.write_str("configuration root must be a JSON object"),
            Self::InvalidSection(section) => {
                write!(
                    f,
                    "configuration section {section:?} \
                     must be a JSON object"
                )
            }
            Self::InvalidDotenvLine { line, content } => {
                write!(f, "invalid .env line {line}: {content:?}")
            }
            Self::GlobalInitializationFailed => {
                f.write_str("global settings initialization failed")
            }
        }
    }
}

impl Error for SettingsError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::Env(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        env::temp_dir().join(format!(
            "autobangumi-config-{name}-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn version_selects_expected_config_filename() {
        assert_eq!(
            config_path_for_version(DEV_VERSION),
            PathBuf::from("config/config_dev.json")
        );

        assert_eq!(
            config_path_for_version("3.0.0"),
            PathBuf::from("config/config.json")
        );
    }

    #[test]
    fn default_version_comes_from_checked_in_module_version() {
        assert_eq!(VERSION, SOURCE_VERSION);
        assert_eq!(VERSION, "3.1.18-maintained");
    }

    #[test]
    fn environment_overrides_bool_and_integer_values() {
        let mut environment = HashMap::new();

        environment.insert("AB_WEBUI_PORT".to_owned(), "9000".to_owned());

        environment.insert("AB_DOWNLOADER_API_KEY_ENABLE".to_owned(), "TRUE".to_owned());

        environment.insert("AB_INTERVAL_TIME".to_owned(), "1200".to_owned());

        environment.insert("AB_RENAME_FREQ".to_owned(), "30".to_owned());

        let config = apply_env_overrides(Config::default(), &environment).unwrap();

        assert_eq!(config.program.webui_port, 9000);

        assert_eq!(config.program.rss_time, 1200);

        assert_eq!(config.program.rename_time, 30);

        assert!(config.downloader.api_key_enable);
    }

    #[test]
    fn first_init_reads_dotenv_and_saves_json() {
        let root = temp_dir("dotenv");

        fs::create_dir_all(&root).unwrap();

        let dotenv = root.join(".env");

        let config_path = root.join("config.json");

        fs::write(
            &dotenv,
            "AB_WEBUI_PORT=8123\n\
             AB_DEBUG_MODE=true\n\
             AB_DOWNLOAD_PATH='/media/Bangumi'\n",
        )
        .unwrap();

        let dotenv_values = load_dotenv_file(&dotenv).unwrap();

        let settings = Settings::init_at_with_env(&config_path, &dotenv_values).unwrap();

        assert_eq!(settings.program.webui_port, 8123);

        assert!(settings.log.debug_enable);

        assert_eq!(settings.downloader.path, "/media/Bangumi");

        assert!(config_path.exists());

        let loaded = Settings::load_from_path(&config_path).unwrap();

        assert_eq!(loaded.program.webui_port, 8123);

        assert!(loaded.log.debug_enable);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_default_config_remains_compatible() {
        let root = temp_dir("default");

        let config_path = root.join("config.json");

        let environment = HashMap::new();

        let settings = Settings::init_at_with_env(&config_path, &environment).unwrap();

        assert_eq!(settings.program.rss_time, 900);

        assert_eq!(settings.program.rename_time, 60);

        assert_eq!(settings.program.webui_port, 7892);

        assert_eq!(settings.downloader.r#type, "qbittorrent");

        fs::remove_dir_all(root).unwrap();
    }
}
