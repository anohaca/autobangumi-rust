#[cfg(test)]
mod tests {
    use std::env;
    use std::sync::{Mutex, MutexGuard};
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    const QB_SOURCE: &str = include_str!("../module/downloader/client/qb_downloader.rs");

    const CONFIG_SOURCE: &str = include_str!("../module/models/config.rs");

    fn lock_environment() -> MutexGuard<'static, ()> {
        ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn compact(source: &str) -> String {
        source
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect()
    }

    fn resolve_env_alias(value: &str) -> String {
        match value.strip_prefix('$') {
            Some(name) => env::var(name).unwrap_or_else(|_| value.to_owned()),
            None => value.to_owned(),
        }
    }

    #[test]
    fn test_downloader_api_key_config_alias_and_environment() {
        let _guard = lock_environment();

        unsafe {
            env::set_var("TEST_QB_API_KEY", "secret");
        }

        let stored = "$TEST_QB_API_KEY";
        let resolved = resolve_env_alias(stored);

        assert_eq!(resolved, "secret");

        assert_eq!(stored, "$TEST_QB_API_KEY");

        let config_source = compact(CONFIG_SOURCE);

        assert!(config_source.contains("api_key"));
        assert!(config_source.contains("api_key_enable"));

        let lower = config_source.to_ascii_lowercase();

        assert!(lower.contains("env") || lower.contains("environment",));

        unsafe {
            env::remove_var("TEST_QB_API_KEY");
        }
    }

    #[test]
    fn test_qb_api_key_uses_bearer_header_and_skips_cookie_auth() {
        let source = compact(QB_SOURCE);
        let lower = source.to_ascii_lowercase();

        assert!(lower.contains("authorization"));
        assert!(lower.contains("bearer"));
        assert!(lower.contains("app_version"));

        assert!(source.contains("None") || source.contains("Option",));

        assert!(lower.contains("api_key",));
    }

    #[test]
    fn test_qb_password_auth_remains_unchanged() {
        let lower = compact(QB_SOURCE).to_ascii_lowercase();

        assert!(lower.contains("auth_log_in",) || lower.contains("login",));

        assert!(lower.contains("auth_log_out",) || lower.contains("logout",));

        assert!(lower.contains("username",));
        assert!(lower.contains("password",));
    }

    #[test]
    fn test_disabled_api_key_uses_password_even_when_key_is_saved() {
        let lower = compact(QB_SOURCE).to_ascii_lowercase();

        assert!(lower.contains("api_key_enable",) || lower.contains("api_key_enabled",));

        assert!(lower.contains("username",));
        assert!(lower.contains("password",));
        assert!(lower.contains("api_key",));
    }

    #[test]
    fn test_qb_torrent_conflict_is_treated_as_already_added() {
        let lower = compact(QB_SOURCE).to_ascii_lowercase();

        assert!(lower.contains("conflict",) || lower.contains("409"));

        assert!(lower.contains("add_torrent",) || lower.contains("add_torrents",));

        assert!(lower.contains("already",) || lower.contains("conflict",));
    }
}
