pub mod mikan_parser;

pub mod raw_parser;

pub mod tmdb_parser;

pub mod torrent_parser;

pub use raw_parser::raw_parser;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyser_constants_are_available() {
        assert_eq!(tmdb_parser::TMDB_URL, "https://api.themoviedb.org");
    }
}
