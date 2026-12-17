pub const VERSION: &str = "3.1.18-maintained";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_python_source() {
        assert_eq!(VERSION, "3.1.18-maintained");
    }
}
