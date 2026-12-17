pub mod analyser;

pub mod engine;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_defaults_are_exposed() {
        assert_eq!(analyser::PARTIAL_PARSE_FILTER, r"\d+-\d+");
    }
}
