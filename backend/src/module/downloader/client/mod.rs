pub mod qb_downloader;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_downloader_client_modules_are_available() {
        assert_eq!(qb_downloader::QB_RETRY_ATTEMPTS, 5);
    }
}
