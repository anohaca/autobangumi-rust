pub mod config;

pub mod r#const;

pub mod log;

pub use config::{Settings, VERSION};

pub use log::{set_runtime_log_level, setup_logger_with_settings, LogLevel, LOG_PATH};

pub const TMDB_API: &str = "32b19d6a05b512190a056fa4e747cbbc";
pub const POSTERS_PATH: &str = "data/posters";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_constants_match_python() {
        assert_eq!(POSTERS_PATH, "data/posters");
        assert_eq!(LOG_PATH, "data/log.txt");
    }
}
