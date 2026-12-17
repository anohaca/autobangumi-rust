#[cfg(test)]
mod tests {
    use std::sync::RwLock;

    use crate::module::security::api::{
        get_current_user_with_at, get_current_user_with_policy_at, SecurityApiError,
    };

    #[test]
    fn test_private_lan_address_requires_token_by_default() {
        let users = RwLock::new(Vec::new());
        let error = get_current_user_with_at(
            Some("192.168.1.20"),
            None,
            None,
            "unused-key",
            &users,
            1_700_000_000,
        )
        .expect_err("private LAN address without token must be rejected by default");
        assert!(matches!(error, SecurityApiError::Unauthorized(_)));
    }

    #[test]
    fn test_loopback_address_requires_token_by_default() {
        let users = RwLock::new(Vec::new());
        let error = get_current_user_with_at(
            Some("127.0.0.1"),
            None,
            None,
            "unused-key",
            &users,
            1_700_000_000,
        )
        .expect_err("loopback address without token must be rejected by default");
        assert!(matches!(error, SecurityApiError::Unauthorized(_)));
    }

    #[test]
    fn test_explicit_legacy_policy_allows_private_lan_without_token() {
        let users = RwLock::new(Vec::new());
        let result = get_current_user_with_policy_at(
            Some("192.168.1.20"),
            None,
            None,
            "unused-key",
            &users,
            1_700_000_000,
            true,
        )
        .expect("explicit compatibility policy should allow private LAN address");
        assert_eq!(result, "local");
    }

    #[test]
    fn test_public_address_still_requires_token() {
        let users = RwLock::new(Vec::new());
        let error = get_current_user_with_at(
            Some("8.8.8.8"),
            None,
            None,
            "unused-key",
            &users,
            1_700_000_000,
        )
        .expect_err("public address without token must be rejected");
        assert!(matches!(error, SecurityApiError::Unauthorized(_)));
    }
}
