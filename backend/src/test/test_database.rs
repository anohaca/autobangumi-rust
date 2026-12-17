#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use crate::module::database::torrent::{SqliteTorrentRepository, TorrentDatabase};
    use crate::module::models::torrent::Torrent;

    #[test]
    fn test_torrent_database_round_trip_and_retry_state() {
        let db = TorrentDatabase::new(Arc::new(SqliteTorrentRepository::open_in_memory().unwrap()));
        let mut torrent = Torrent {
            name: "Example - 01".to_owned(),
            url: "https://example.test/01.torrent".to_owned(),
            ..Torrent::default()
        };

        db.add(&mut torrent).expect("torrent should be stored");
        assert_eq!(torrent.id, Some(1));
        assert_eq!(
            db.search(1).expect("search should succeed"),
            Some(torrent.clone())
        );

        db.schedule_retry(&mut torrent, Some(1_000))
            .expect("retry should be scheduled");
        assert_eq!(torrent.retry_count, 1);
        assert_eq!(torrent.retry_after, 1_600);

        db.mark_downloaded(&mut torrent);
        assert!(torrent.downloaded);
        assert_eq!(torrent.retry_count, 0);
        assert_eq!(torrent.retry_after, 0);
    }

    #[test]
    fn test_unknown_torrent_is_new() {
        let incoming = Torrent {
            name: "New - 01".to_owned(),
            url: "https://example.test/new.torrent".to_owned(),
            ..Torrent::default()
        };
        assert_eq!(
            TorrentDatabase::check_new_against(&HashMap::new(), vec![incoming.clone()], 1_000),
            vec![incoming]
        );
    }
}
