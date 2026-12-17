pub mod client;
pub mod download_client;
pub mod path;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloader_modules_are_exported() {
        assert_eq!(client::qb_downloader::DEFAULT_AUTH_RETRY, 3);
    }
}
