use crate::module::models::config::Config;

/// Match the original first-run check: a default configuration means that
/// setup has not been completed yet.
pub fn check_first_run_config(config: &Config) -> Result<bool, serde_json::Error> {
    let current = serde_json::to_value(config)?;
    let default = serde_json::to_value(Config::default())?;

    Ok(current == default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_first_run() {
        assert!(check_first_run_config(&Config::default()).unwrap());

        let mut config = Config::default();
        config.program.webui_port = 9999;

        assert!(!check_first_run_config(&config).unwrap());
    }
}
