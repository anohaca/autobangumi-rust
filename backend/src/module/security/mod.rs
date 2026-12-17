pub mod api;

pub mod jwt;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_submodules_are_available() {
        assert_eq!(api::UNAUTHORIZED_DETAIL, "Unauthorized");
    }
}
