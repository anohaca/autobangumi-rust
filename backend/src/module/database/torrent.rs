use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{debug, warn};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use super::SqliteConnection;
use crate::module::models::torrent::Torrent;

pub const RETRY_DELAYS: [i64; 5] = [600, 1800, 3600, 10800, 21600];

pub use crate::module::utils::BoxError;

#[derive(Clone)]
pub struct TorrentDatabase {
    repository: Arc<SqliteTorrentRepository>,
}

impl TorrentDatabase {
    pub const RETRY_DELAYS: [i64; 5] = RETRY_DELAYS;

    pub fn new(repository: Arc<SqliteTorrentRepository>) -> Self {
        Self { repository }
    }

    #[cfg(test)]
    pub fn add(&self, data: &mut Torrent) -> Result<(), TorrentDatabaseError> {
        let name = data.name.clone();

        let saved = self
            .repository
            .save(data.clone())
            .map_err(TorrentDatabaseError::repository)?;

        *data = saved;

        debug!("Insert {} in database.", name);

        Ok(())
    }

    pub fn add_all(&self, datas: &mut [Torrent]) -> Result<(), TorrentDatabaseError> {
        let saved = self
            .repository
            .save_all(datas.to_vec())
            .map_err(TorrentDatabaseError::repository)?;

        if saved.len() != datas.len() {
            return Err(TorrentDatabaseError::Repository(
                "repository returned a different number of torrents from save_all".to_owned(),
            ));
        }

        for (target, saved) in datas.iter_mut().zip(saved.into_iter()) {
            *target = saved;
        }

        debug!("Insert {} torrents in database.", datas.len());

        Ok(())
    }

    pub fn update(&self, data: &mut Torrent) -> Result<(), TorrentDatabaseError> {
        let name = data.name.clone();

        let saved = self
            .repository
            .save(data.clone())
            .map_err(TorrentDatabaseError::repository)?;

        *data = saved;

        debug!("Update {} in database.", name);

        Ok(())
    }

    #[cfg(test)]
    pub fn update_all(&self, datas: &mut [Torrent]) -> Result<(), TorrentDatabaseError> {
        let saved = self
            .repository
            .save_all(datas.to_vec())
            .map_err(TorrentDatabaseError::repository)?;

        if saved.len() != datas.len() {
            return Err(TorrentDatabaseError::Repository(
                "repository returned a different number of torrents from save_all".to_owned(),
            ));
        }

        for (target, saved) in datas.iter_mut().zip(saved.into_iter()) {
            *target = saved;
        }

        Ok(())
    }

    #[cfg(test)]
    pub fn update_one_user(&self, data: &mut Torrent) -> Result<(), TorrentDatabaseError> {
        let name = data.name.clone();

        let saved = self
            .repository
            .save(data.clone())
            .map_err(TorrentDatabaseError::repository)?;

        *data = saved;

        debug!("Update {} in database.", name);

        Ok(())
    }

    #[cfg(test)]
    pub fn search(&self, id: i64) -> Result<Option<Torrent>, TorrentDatabaseError> {
        self.repository
            .find_by_id(id)
            .map_err(TorrentDatabaseError::repository)
    }

    #[cfg(test)]
    pub fn search_all(&self) -> Result<Vec<Torrent>, TorrentDatabaseError> {
        self.repository
            .find_all()
            .map_err(TorrentDatabaseError::repository)
    }

    #[cfg(test)]
    pub fn search_rss(&self, rss_id: i64) -> Result<Vec<Torrent>, TorrentDatabaseError> {
        self.repository
            .find_by_rss_id(rss_id)
            .map_err(TorrentDatabaseError::repository)
    }

    #[cfg(test)]
    pub fn check_new_at(
        &self,
        torrents_list: Vec<Torrent>,
        now: i64,
    ) -> Result<Vec<Torrent>, TorrentDatabaseError> {
        let old_torrents = self
            .search_all()?
            .into_iter()
            .map(|torrent| (torrent.url.clone(), torrent))
            .collect();

        Ok(Self::check_new_against(&old_torrents, torrents_list, now))
    }

    /// Filters a fetched RSS batch against a caller-owned snapshot.
    ///
    /// RSS refreshes process several feeds in one cycle. The runtime keeps
    /// this snapshot and updates it after each batch, avoiding one full-table
    /// `search_all()` for every feed.
    pub fn check_new_against(
        old_torrents: &HashMap<String, Torrent>,
        torrents_list: Vec<Torrent>,
        now: i64,
    ) -> Vec<Torrent> {
        let mut new_torrents = Vec::new();

        for torrent in torrents_list {
            match old_torrents.get(&torrent.url) {
                None => {
                    new_torrents.push(torrent);
                }

                Some(old)
                    if old.bangumi_id.is_some() && !old.downloaded && old.retry_after <= now =>
                {
                    // Python returns the existing database object rather than
                    // the newly fetched RSS object when a retry is due.
                    new_torrents.push(old.clone());
                }

                Some(_) => {}
            }
        }

        new_torrents
    }

    pub fn schedule_retry(
        &self,
        data: &mut Torrent,
        now: Option<i64>,
    ) -> Result<(), TorrentDatabaseError> {
        data.retry_count = data.retry_count.saturating_add(1);

        let retry_index = data
            .retry_count
            .saturating_sub(1)
            .min((Self::RETRY_DELAYS.len() - 1) as i64) as usize;

        let delay = Self::RETRY_DELAYS[retry_index];

        // Python uses `now or time.time()`, so an explicit zero is treated as
        // false and falls back to the current wall clock.
        let base = match now {
            Some(value) if value != 0 => value,

            _ => unix_timestamp(),
        };

        data.retry_after = base.saturating_add(delay);

        self.update(data)?;

        warn!(
            "[Torrent] Retry {} in {} minutes (attempt {}).",
            data.name,
            delay / 60,
            data.retry_count,
        );

        Ok(())
    }

    pub fn mark_downloaded(&self, data: &mut Torrent) {
        // The Python method mutates the object only. It does not commit here;
        // callers persist it later via add/add_all/update.
        data.downloaded = true;
        data.retry_count = 0;
        data.retry_after = 0;
    }
}

fn unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[derive(Debug)]
pub enum TorrentDatabaseError {
    Repository(String),
}

impl TorrentDatabaseError {
    fn repository(error: BoxError) -> Self {
        Self::Repository(error.to_string())
    }
}

impl fmt::Display for TorrentDatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Repository(error) => {
                write!(f, "torrent repository error: {error}")
            }
        }
    }
}

impl Error for TorrentDatabaseError {}

#[derive(Debug, Clone)]
pub struct SqliteTorrentRepository {
    connection: SqliteConnection,
}

const TORRENT_COLUMNS: &str =
    "id, bangumi_id, rss_id, name, url, homepage, downloaded, retry_count, retry_after";
const TORRENT_COLUMNS_QUALIFIED: &str =
    "torrent.id, torrent.bangumi_id, torrent.rss_id, torrent.name, torrent.url, torrent.homepage, torrent.downloaded, torrent.retry_count, torrent.retry_after";

impl SqliteTorrentRepository {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let repository = Self {
            connection: SqliteConnection::open(path)?,
        };
        repository.ensure_schema()?;
        Ok(repository)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let repository = Self {
            connection: SqliteConnection::open_in_memory()?,
        };
        repository.ensure_schema()?;
        Ok(repository)
    }

    fn ensure_schema(&self) -> Result<(), String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "torrent database lock poisoned".to_owned())?;

        connection
            .execute_batch(
                r#"CREATE TABLE IF NOT EXISTS torrent (
                    id INTEGER NOT NULL PRIMARY KEY,
                    bangumi_id INTEGER,
                    rss_id INTEGER,
                    name TEXT NOT NULL DEFAULT '',
                    url TEXT NOT NULL DEFAULT 'https://example.com/torrent',
                    homepage TEXT,
                    downloaded INTEGER NOT NULL DEFAULT 0,
                    retry_count INTEGER NOT NULL DEFAULT 0,
                    retry_after INTEGER NOT NULL DEFAULT 0
                )"#,
            )
            .map_err(|error| error.to_string())?;

        let mut statement = connection
            .prepare("PRAGMA table_info(torrent)")
            .map_err(|error| error.to_string())?;
        let existing = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        drop(statement);

        for (name, definition) in [
            ("bangumi_id", "INTEGER"),
            ("rss_id", "INTEGER"),
            ("homepage", "TEXT"),
            ("downloaded", "INTEGER NOT NULL DEFAULT 0"),
            ("retry_count", "INTEGER NOT NULL DEFAULT 0"),
            ("retry_after", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !existing.iter().any(|column| column == name) {
                connection
                    .execute(
                        &format!("ALTER TABLE torrent ADD COLUMN {name} {definition}"),
                        [],
                    )
                    .map_err(|error| error.to_string())?;
            }
        }

        connection
            .execute(
                "CREATE INDEX IF NOT EXISTS idx_torrent_rss_id ON torrent(rss_id)",
                [],
            )
            .map_err(|error| error.to_string())?;
        // URL is the stable identity used by RSS de-duplication. Older
        // databases may contain duplicates from overlapping refreshes; keep
        // the newest row before enforcing uniqueness for future writes.
        connection
            .execute(
                "DELETE FROM torrent
                 WHERE id NOT IN (SELECT MAX(id) FROM torrent GROUP BY url)",
                [],
            )
            .map_err(|error| error.to_string())?;
        connection
            .execute("DROP INDEX IF EXISTS idx_torrent_url", [])
            .map_err(|error| error.to_string())?;
        connection
            .execute(
                "CREATE UNIQUE INDEX IF NOT EXISTS idx_torrent_url ON torrent(url)",
                [],
            )
            .map_err(|error| error.to_string())?;

        Ok(())
    }

    fn row_to_torrent(row: &rusqlite::Row<'_>) -> rusqlite::Result<Torrent> {
        Ok(Torrent {
            id: Some(row.get(0)?),
            bangumi_id: row.get(1)?,
            rss_id: row.get(2)?,
            name: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
            url: row
                .get::<_, Option<String>>(4)?
                .unwrap_or_else(|| "https://example.com/torrent".to_owned()),
            homepage: row.get(5)?,
            downloaded: row.get::<_, i64>(6)? != 0,
            retry_count: row.get::<_, Option<i64>>(7)?.unwrap_or(0),
            retry_after: row.get::<_, Option<i64>>(8)?.unwrap_or(0),
        })
    }

    fn save_with_connection(connection: &Connection, mut data: Torrent) -> Result<Torrent, String> {
        if let Some(id) = data.id {
            let changed = connection
                .execute(
                    "UPDATE torrent SET
                        bangumi_id = ?1, rss_id = ?2, name = ?3, url = ?4,
                        homepage = ?5, downloaded = ?6, retry_count = ?7,
                        retry_after = ?8
                     WHERE id = ?9",
                    params![
                        data.bangumi_id,
                        data.rss_id,
                        &data.name,
                        &data.url,
                        data.homepage.as_deref(),
                        data.downloaded as i64,
                        data.retry_count,
                        data.retry_after,
                        id,
                    ],
                )
                .map_err(|error| error.to_string())?;

            if changed == 0 {
                connection
                    .execute(
                        "INSERT INTO torrent
                         (id, bangumi_id, rss_id, name, url, homepage, downloaded, retry_count, retry_after)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            id,
                            data.bangumi_id,
                            data.rss_id,
                            &data.name,
                            &data.url,
                            data.homepage.as_deref(),
                            data.downloaded as i64,
                            data.retry_count,
                            data.retry_after,
                        ],
                    )
                    .map_err(|error| error.to_string())?;
            }

            return Ok(data);
        }

        data.id = Some(
            connection
                .query_row(
                    "INSERT INTO torrent
                     (bangumi_id, rss_id, name, url, homepage, downloaded, retry_count, retry_after)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(url) DO UPDATE SET
                        bangumi_id = COALESCE(excluded.bangumi_id, torrent.bangumi_id),
                        rss_id = COALESCE(excluded.rss_id, torrent.rss_id),
                        name = CASE WHEN excluded.name = '' THEN torrent.name ELSE excluded.name END,
                        homepage = COALESCE(excluded.homepage, torrent.homepage),
                        downloaded = MAX(torrent.downloaded, excluded.downloaded),
                        retry_count = CASE
                            WHEN excluded.downloaded != 0 THEN 0
                            ELSE MAX(torrent.retry_count, excluded.retry_count)
                        END,
                        retry_after = CASE
                            WHEN excluded.downloaded != 0 THEN 0
                            ELSE MAX(torrent.retry_after, excluded.retry_after)
                        END
                     RETURNING id",
                    params![
                        data.bangumi_id,
                        data.rss_id,
                        &data.name,
                        &data.url,
                        data.homepage.as_deref(),
                        data.downloaded as i64,
                        data.retry_count,
                        data.retry_after,
                    ],
                    |row| row.get(0),
                )
                .map_err(|error| error.to_string())?,
        );
        Ok(data)
    }
}

impl SqliteTorrentRepository {
    pub fn detach_bangumi(&self, bangumi_id: i64) -> Result<(), BoxError> {
        let connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        connection
            .execute(
                "UPDATE torrent SET bangumi_id = NULL WHERE bangumi_id = ?1",
                params![bangumi_id],
            )
            .map(|_| ())
            .map_err(sqlite_torrent_error)
    }

    pub fn detach_all_bangumi(&self) -> Result<(), BoxError> {
        let connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        connection
            .execute("UPDATE torrent SET bangumi_id = NULL", [])
            .map(|_| ())
            .map_err(sqlite_torrent_error)
    }

    pub fn detach_rss(&self, rss_id: i64) -> Result<(), BoxError> {
        let connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        connection
            .execute(
                "UPDATE torrent SET rss_id = NULL WHERE rss_id = ?1",
                params![rss_id],
            )
            .map(|_| ())
            .map_err(sqlite_torrent_error)
    }

    pub fn save(&self, data: Torrent) -> Result<Torrent, BoxError> {
        let connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        Self::save_with_connection(&connection, data).map_err(sqlite_torrent_error)
    }

    pub fn save_all(&self, datas: Vec<Torrent>) -> Result<Vec<Torrent>, BoxError> {
        let mut connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        let transaction = connection.transaction().map_err(sqlite_torrent_error)?;
        let mut saved = Vec::with_capacity(datas.len());

        for data in datas {
            saved.push(
                Self::save_with_connection(&transaction, data).map_err(sqlite_torrent_error)?,
            );
        }

        transaction.commit().map_err(sqlite_torrent_error)?;
        Ok(saved)
    }

    pub fn find_by_id(&self, id: i64) -> Result<Option<Torrent>, BoxError> {
        let connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        connection
            .query_row(
                &format!("SELECT {TORRENT_COLUMNS} FROM torrent WHERE id = ?1"),
                params![id],
                Self::row_to_torrent,
            )
            .optional()
            .map_err(sqlite_torrent_error)
    }

    pub fn find_all(&self) -> Result<Vec<Torrent>, BoxError> {
        let connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {TORRENT_COLUMNS} FROM torrent ORDER BY id"
            ))
            .map_err(sqlite_torrent_error)?;
        let rows = statement
            .query_map([], Self::row_to_torrent)
            .map_err(sqlite_torrent_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_torrent_error);
        rows
    }

    pub fn find_by_rss_id(&self, rss_id: i64) -> Result<Vec<Torrent>, BoxError> {
        let connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {TORRENT_COLUMNS} FROM torrent WHERE rss_id = ?1 ORDER BY id"
            ))
            .map_err(sqlite_torrent_error)?;
        let rows = statement
            .query_map(params![rss_id], Self::row_to_torrent)
            .map_err(sqlite_torrent_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_torrent_error);
        rows
    }

    /// Finds historical torrents belonging to other aggregate RSS sources.
    /// Ordinary RSS rows and the current source are intentionally excluded.
    pub fn find_from_other_aggregate_rss(&self, rss_id: i64) -> Result<Vec<Torrent>, BoxError> {
        let connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {TORRENT_COLUMNS_QUALIFIED}
                 FROM torrent
                 INNER JOIN rssitem ON rssitem.id = torrent.rss_id
                 WHERE rssitem.aggregate != 0 AND torrent.rss_id != ?1
                 ORDER BY torrent.id"
            ))
            .map_err(sqlite_torrent_error)?;
        let rows = statement
            .query_map(params![rss_id], Self::row_to_torrent)
            .map_err(sqlite_torrent_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_torrent_error);
        rows
    }

    pub fn find_by_urls(&self, urls: &[String]) -> Result<Vec<Torrent>, BoxError> {
        if urls.is_empty() {
            return Ok(Vec::new());
        }

        let connection = self.connection.lock().map_err(sqlite_torrent_error)?;
        let mut matched = Vec::new();

        // Stay comfortably below SQLite's common bound-parameter limit.
        for chunk in urls.chunks(400) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let query = format!(
                "SELECT {TORRENT_COLUMNS} FROM torrent WHERE url IN ({placeholders}) ORDER BY id"
            );
            let mut statement = connection.prepare(&query).map_err(sqlite_torrent_error)?;
            let rows = statement
                .query_map(params_from_iter(chunk.iter()), Self::row_to_torrent)
                .map_err(sqlite_torrent_error)?;
            matched.extend(
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(sqlite_torrent_error)?,
            );
        }

        Ok(matched)
    }
}

#[derive(Debug, Clone)]
struct SqliteTorrentRepositoryError(String);

impl fmt::Display for SqliteTorrentRepositoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for SqliteTorrentRepositoryError {}

fn sqlite_torrent_error(error: impl fmt::Display) -> BoxError {
    Box::new(SqliteTorrentRepositoryError(error.to_string()))
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;

    fn torrent(url: &str, rss_id: Option<i64>) -> Torrent {
        Torrent {
            name: url.to_owned(),
            url: url.to_owned(),
            rss_id,
            ..Torrent::default()
        }
    }

    #[test]
    fn sqlite_repository_round_trips_and_updates_torrents() {
        let repository = SqliteTorrentRepository::open_in_memory().unwrap();
        let saved = repository
            .save(Torrent {
                name: "示例种子".to_owned(),
                url: "https://example.com/item".to_owned(),
                rss_id: Some(7),
                ..Torrent::default()
            })
            .unwrap();

        assert_eq!(saved.id, Some(1));
        assert_eq!(repository.find_by_rss_id(7).unwrap().len(), 1);

        let updated = repository
            .save(Torrent {
                id: saved.id,
                name: "已下载种子".to_owned(),
                url: saved.url,
                rss_id: saved.rss_id,
                downloaded: true,
                retry_count: 2,
                retry_after: 123,
                ..Torrent::default()
            })
            .unwrap();

        assert!(updated.downloaded);
        assert_eq!(
            repository.find_by_id(1).unwrap().unwrap().name,
            "已下载种子"
        );
        assert_eq!(repository.find_all().unwrap().len(), 1);
        assert_eq!(
            repository
                .find_by_urls(&[
                    "https://example.com/item".to_owned(),
                    "https://example.com/missing".to_owned(),
                ])
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn sqlite_database_covers_batch_search_retry_and_download_state() {
        let repository = SqliteTorrentRepository::open_in_memory().unwrap();
        let database = TorrentDatabase::new(Arc::new(repository.clone()));
        let mut first = torrent("https://example.com/1", Some(7));
        database.add(&mut first).unwrap();
        assert_eq!(first.id, Some(1));

        let mut batch = [
            torrent("https://example.com/2", Some(7)),
            torrent("https://example.com/3", None),
        ];
        database.add_all(&mut batch).unwrap();
        assert_eq!(database.search_all().unwrap().len(), 3);
        assert_eq!(database.search_rss(7).unwrap().len(), 2);
        assert_eq!(database.search(999).unwrap(), None);

        let mut fetched = vec![
            torrent("https://example.com/1", Some(7)),
            torrent("https://example.com/new", Some(8)),
        ];
        let new = database.check_new_at(fetched.clone(), 100).unwrap();
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].url, "https://example.com/new");
        fetched[0].downloaded = true;
        let mut snapshot = HashMap::new();
        let mut existing = first.clone();
        existing.bangumi_id = Some(1);
        existing.downloaded = true;
        snapshot.insert("https://example.com/1".to_owned(), existing);
        let filtered = TorrentDatabase::check_new_against(&snapshot, fetched, 100);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].url, "https://example.com/new");

        database.schedule_retry(&mut first, Some(1000)).unwrap();
        assert_eq!(first.retry_count, 1);
        assert_eq!(first.retry_after, 1600);
        database.mark_downloaded(&mut first);
        assert!(first.downloaded);
        assert_eq!(first.retry_count, 0);
        database.update_one_user(&mut first).unwrap();
        database.update_all(&mut batch).unwrap();
        assert_eq!(repository.find_all().unwrap().len(), 3);
    }

    #[test]
    fn sqlite_repository_upserts_duplicate_urls_instead_of_duplicating_rows() {
        let repository = SqliteTorrentRepository::open_in_memory().unwrap();
        let database = TorrentDatabase::new(Arc::new(repository.clone()));
        let mut first = torrent("https://example.com/same", Some(1));
        database.add(&mut first).unwrap();

        let mut second = torrent("https://example.com/same", Some(2));
        second.downloaded = true;
        database.add(&mut second).unwrap();

        let rows = repository.find_all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, first.id);
        assert!(rows[0].downloaded);
        assert_eq!(rows[0].rss_id, Some(2));
    }

    #[test]
    fn sqlite_database_supports_batch_save_and_existing_id_insert() {
        let repository = SqliteTorrentRepository::open_in_memory().unwrap();
        let database = TorrentDatabase::new(Arc::new(repository.clone()));
        let mut rows = [torrent("https://example.com/a", None), {
            let mut row = torrent("https://example.com/b", None);
            row.id = Some(4);
            row
        }];
        database.add_all(&mut rows).unwrap();
        assert_eq!(rows[0].id, Some(1));
        assert_eq!(rows[1].id, Some(4));
        rows[0].name = "updated".to_owned();
        database.update_all(&mut rows).unwrap();
        assert_eq!(database.search_all().unwrap().len(), 2);
        assert_eq!(database.search(1).unwrap().unwrap().name, "updated");
        assert_eq!(repository.find_by_rss_id(123).unwrap().len(), 0);
    }
}
