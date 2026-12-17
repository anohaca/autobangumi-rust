use chrono::Local;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use ::log::{Level, LevelFilter, Log, Metadata, Record};

use super::config::Settings;

pub const LOG_PATH: &str = "data/log.txt";

pub const LOGGING_FORMAT: &str = "[%(asctime)s] %(levelname)-8s  %(message)s";

pub const TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

struct RuntimeLogger {
    level: AtomicU8,
    file: Mutex<BufferedLogFile>,
}

struct BufferedLogFile {
    writer: BufWriter<File>,
    last_flush: Instant,
}

impl BufferedLogFile {
    const FLUSH_INTERVAL: Duration = Duration::from_millis(100);

    fn new(file: File) -> Self {
        Self {
            writer: BufWriter::new(file),
            last_flush: Instant::now(),
        }
    }

    fn write_record(&mut self, line: &[u8], force_flush: bool) {
        let _ = self.writer.write_all(line);
        if force_flush || self.last_flush.elapsed() >= Self::FLUSH_INTERVAL {
            let _ = self.writer.flush();
            self.last_flush = Instant::now();
        }
    }
}

static RUNTIME_LOGGER: OnceLock<RuntimeLogger> = OnceLock::new();

impl RuntimeLogger {
    fn level_rank(level: LevelFilter) -> u8 {
        match level {
            LevelFilter::Off => 0,
            LevelFilter::Error => 1,
            LevelFilter::Warn => 2,
            LevelFilter::Info => 3,
            LevelFilter::Debug => 4,
            LevelFilter::Trace => 5,
        }
    }

    fn level_from_rank(rank: u8) -> LevelFilter {
        match rank {
            1 => LevelFilter::Error,
            2 => LevelFilter::Warn,
            3 => LevelFilter::Info,
            4 => LevelFilter::Debug,
            5 => LevelFilter::Trace,
            _ => LevelFilter::Off,
        }
    }

    fn set_level(&self, level: LevelFilter) {
        self.level.store(Self::level_rank(level), Ordering::Relaxed);
    }

    fn level_name(level: Level) -> &'static str {
        match level {
            // Python logging calls this level WARNING. Keep that spelling so
            // the existing WebUI parser and the original log format both
            // continue to recognize warning records.
            Level::Warn => "WARNING:",
            Level::Error => "ERROR",
            Level::Info => "INFO:",
            Level::Debug => "DEBUG:",
            Level::Trace => "TRACE",
        }
    }

    fn format_record(record: &Record<'_>) -> String {
        format!(
            "[{}] {:<8}  {}\n",
            Local::now().format(TIME_FORMAT),
            Self::level_name(record.level()),
            record.args()
        )
    }
}

impl Log for RuntimeLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        let level = Self::level_from_rank(self.level.load(Ordering::Relaxed));
        metadata.level().to_level_filter() <= level
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }

        let line = Self::format_record(record);

        if let Ok(mut file) = self.file.lock() {
            // The WebUI reads this same file while the process is running.
            // Flushing only warnings/errors leaves normal startup and worker
            // INFO records invisible until a later warning happens.
            file.write_record(line.as_bytes(), true);
        }

        eprint!("{line}");
    }

    fn flush(&self) {
        if let Ok(mut file) = self.file.lock() {
            let _ = file.writer.flush();
            file.last_flush = Instant::now();
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    #[default]
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LoggingSetup {
    pub level: LogLevel,
    pub format: String,
    pub datefmt: String,
    pub encoding: String,
    pub file_path: PathBuf,
    pub file_handler: bool,
    pub stream_handler: bool,
}

/// Prepares the Python-equivalent log path/reset behavior and returns an
/// explicit representation of the logging configuration.
///
/// Python's `logging.basicConfig` mutates global interpreter logging state.
/// The Rust implementation installs a process-global `log` backend when the
/// application entry point calls `setup_logger_with_settings`.
///
/// Observable filesystem behavior is preserved:
///
/// - creates the log directory
/// - reset=true removes an existing log file
/// - creates the log file as FileHandler would
pub fn setup_logger_with_settings(
    level: LogLevel,
    reset: bool,
    settings: &Settings,
) -> io::Result<LoggingSetup> {
    let setup = setup_logger_at(LOG_PATH, level, reset, settings.log.debug_enable)?;
    install_logger(&setup.file_path, setup.level)?;
    Ok(setup)
}

fn install_logger(path: &Path, level: LogLevel) -> io::Result<()> {
    let level_filter = match level {
        LogLevel::Debug => LevelFilter::Debug,
        LogLevel::Info => LevelFilter::Info,
        LogLevel::Warning => LevelFilter::Warn,
        LogLevel::Error => LevelFilter::Error,
    };

    if RUNTIME_LOGGER.get().is_none() {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        if RUNTIME_LOGGER
            .set(RuntimeLogger {
                level: AtomicU8::new(RuntimeLogger::level_rank(level_filter)),
                file: Mutex::new(BufferedLogFile::new(file)),
            })
            .is_ok()
        {
            if let Some(logger) = RUNTIME_LOGGER.get() {
                ::log::set_logger(logger).map_err(|error| io::Error::other(error.to_string()))?;
            }
        }
    } else if let Some(logger) = RUNTIME_LOGGER.get() {
        // The configuration page can toggle debug logging without restarting
        // the process. Keep the already-installed logger in sync with that
        // setting instead of only changing log's global filter.
        logger.set_level(level_filter);
    }

    ::log::set_max_level(level_filter);
    Ok(())
}

/// Updates the process logger after the persisted configuration changes.
/// The file handler remains open so records continue to reach the same file.
pub fn set_runtime_log_level(level: LogLevel) {
    let level_filter = match level {
        LogLevel::Debug => LevelFilter::Debug,
        LogLevel::Info => LevelFilter::Info,
        LogLevel::Warning => LevelFilter::Warn,
        LogLevel::Error => LevelFilter::Error,
    };

    if let Some(logger) = RUNTIME_LOGGER.get() {
        logger.set_level(level_filter);
    }

    ::log::set_max_level(level_filter);
}

pub fn setup_logger_at(
    path: impl AsRef<Path>,
    level: LogLevel,
    reset: bool,
    debug_enable: bool,
) -> io::Result<LoggingSetup> {
    let path = path.as_ref();

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    if reset && path.exists() {
        fs::remove_file(path)?;
    }

    // Python FileHandler creates the file while logging is configured.
    // Keep this helper focused on filesystem setup; the application-level
    // setup functions install the file-and-stream logger below.
    OpenOptions::new().create(true).append(true).open(path)?;

    Ok(LoggingSetup {
        level: if debug_enable { LogLevel::Debug } else { level },
        format: LOGGING_FORMAT.to_owned(),
        datefmt: TIME_FORMAT.to_owned(),
        encoding: "utf-8".to_owned(),
        file_path: path.to_path_buf(),
        file_handler: true,
        stream_handler: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEMP_LOG_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_log_path() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = TEMP_LOG_COUNTER.fetch_add(1, Ordering::Relaxed);

        env::temp_dir()
            .join(format!(
                "autobangumi-log-{}-{nonce}-{counter}",
                std::process::id()
            ))
            .join("log.txt")
    }

    #[test]
    fn debug_setting_overrides_requested_level() {
        let path = temp_log_path();

        let setup = setup_logger_at(&path, LogLevel::Warning, false, true).unwrap();

        assert_eq!(setup.level, LogLevel::Debug);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn reset_removes_existing_log_contents() {
        let path = temp_log_path();

        fs::create_dir_all(path.parent().unwrap()).unwrap();

        fs::write(&path, "old log data").unwrap();

        setup_logger_at(&path, LogLevel::Info, true, false).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "");

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn logging_format_matches_python() {
        let path = temp_log_path();

        let setup = setup_logger_at(&path, LogLevel::Info, false, false).unwrap();

        assert_eq!(setup.format, "[%(asctime)s] %(levelname)-8s  %(message)s");

        assert_eq!(setup.datefmt, "%Y-%m-%d %H:%M:%S");

        assert!(setup.file_handler);
        assert!(setup.stream_handler);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn runtime_logger_writes_records_to_file() {
        let path = temp_log_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        let logger = RuntimeLogger {
            level: AtomicU8::new(RuntimeLogger::level_rank(LevelFilter::Info)),
            file: Mutex::new(BufferedLogFile::new(file)),
        };
        let message = "log file works";
        let arguments = format_args!("{message}");
        let record = Record::builder()
            .args(arguments)
            .level(::log::Level::Info)
            .target("test")
            .build();

        logger.log(&record);
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("INFO"));
        assert!(content.contains(message));

        drop(logger);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn level_names_match_python_logging_format() {
        let cases = [
            (::log::Level::Debug, "DEBUG:"),
            (::log::Level::Info, "INFO:"),
            (::log::Level::Warn, "WARNING:"),
            (::log::Level::Error, "ERROR"),
            (::log::Level::Trace, "TRACE"),
        ];

        for (level, expected) in cases {
            let arguments = format_args!("message");
            let record = Record::builder()
                .args(arguments)
                .level(level)
                .target("test")
                .build();

            assert!(RuntimeLogger::format_record(&record).contains(expected));
        }
    }

    #[test]
    fn runtime_logger_filters_debug_flushes_warnings_and_flushes_explicitly() {
        let path = temp_log_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        let logger = RuntimeLogger {
            level: AtomicU8::new(RuntimeLogger::level_rank(LevelFilter::Info)),
            file: Mutex::new(BufferedLogFile::new(file)),
        };

        let debug_arguments = format_args!("debug is filtered");
        let debug_record = Record::builder()
            .args(debug_arguments)
            .level(::log::Level::Debug)
            .target("test")
            .build();
        assert!(!logger.enabled(debug_record.metadata()));
        logger.log(&debug_record);

        let warning_arguments = format_args!("warning is flushed");
        let warning_record = Record::builder()
            .args(warning_arguments)
            .level(::log::Level::Warn)
            .target("test")
            .build();
        logger.log(&warning_record);
        logger.flush();
        drop(logger);

        let content = fs::read_to_string(&path).unwrap();
        assert!(!content.contains("debug is filtered"));
        assert!(content.contains("WARNING:"));
        assert!(content.contains("warning is flushed"));

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn runtime_logger_level_can_be_updated_after_installation() {
        let path = temp_log_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        let logger = RuntimeLogger {
            level: AtomicU8::new(RuntimeLogger::level_rank(LevelFilter::Info)),
            file: Mutex::new(BufferedLogFile::new(file)),
        };

        let arguments = format_args!("debug after reload");
        let record = Record::builder()
            .args(arguments)
            .level(::log::Level::Debug)
            .target("test")
            .build();
        assert!(!logger.enabled(record.metadata()));

        logger.set_level(LevelFilter::Debug);
        assert!(logger.enabled(record.metadata()));

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn setup_logger_at_supports_relative_paths_and_reports_invalid_parent() {
        let relative = PathBuf::from(format!(
            "autobangumi-log-relative-{}-{}.txt",
            std::process::id(),
            TEMP_LOG_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let setup = setup_logger_at(&relative, LogLevel::Error, false, false).unwrap();
        assert_eq!(setup.file_path, relative);
        fs::remove_file(&relative).unwrap();

        let invalid = env::temp_dir()
            .join(format!(
                "autobangumi-log-file-parent-{}-{}",
                std::process::id(),
                TEMP_LOG_COUNTER.fetch_add(1, Ordering::Relaxed)
            ))
            .join("log.txt");
        fs::write(invalid.parent().unwrap(), "not a directory").unwrap();
        assert!(setup_logger_at(&invalid, LogLevel::Info, false, false).is_err());
        fs::remove_file(invalid.parent().unwrap()).unwrap();
    }

    #[test]
    fn install_logger_registers_once_and_updates_max_level() {
        let path = temp_log_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        install_logger(&path, LogLevel::Debug).unwrap();
        install_logger(&path, LogLevel::Info).unwrap();
        install_logger(&path, LogLevel::Warning).unwrap();
        install_logger(&path, LogLevel::Error).unwrap();
        assert_eq!(::log::max_level(), LevelFilter::Error);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
