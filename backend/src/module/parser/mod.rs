pub mod title_parser;

pub mod analyser;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_parser_is_exported() {
        let parser = title_parser::TitleParser::new();
        assert!(!parser.has_tmdb_service());
        assert!(!parser.has_mikan_service());
    }
}
