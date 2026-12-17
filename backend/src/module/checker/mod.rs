#[allow(clippy::module_inception)]
pub mod checker;

pub use checker::check_first_run_config;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checker_module_is_reexported() {
        assert!(check_first_run_config(&crate::module::models::config::Config::default()).unwrap());
    }
}
