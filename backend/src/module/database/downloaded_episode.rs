use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use rusqlite::{params, Connection};

use super::SqliteConnection;
use crate::module::models::torrent::DownloadedEpisode;

pub use crate::module::utils::BoxError;

#[derive(Clone)]
pub struct DownloadedEpisodeDatabase {
    repository: Arc<SqliteDownloadedEpisodeRepository>,
}

impl DownloadedEpisodeDatabase {
    pub fn new(repository: Arc<SqliteDownloadedEpisodeRepository>) -> Self {
        Self { repository }
    }

    pub fn search_bangumi(
        &self,
        bangumi_id: i64,
    ) -> Result<Vec<DownloadedEpisode>, DownloadedEpisodeDatabaseError> {
        self.repository
            .downloaded_episode_by_bangumi(bangumi_id)
            .map_err(DownloadedEpisodeDatabaseError::repository)
    }

    #[cfg(test)]
    pub fn latest_all(&self) -> Result<HashMap<i64, f64>, DownloadedEpisodeDatabaseError> {
        self.repository
            .latest_downloaded_episodes()
            .map_err(DownloadedEpisodeDatabaseError::repository)
    }

    pub fn upsert(
        &self,
        data: DownloadedEpisode,
    ) -> Result<DownloadedEpisode, DownloadedEpisodeDatabaseError> {
        self.repository
            .downloaded_episode_save(data)
            .map_err(DownloadedEpisodeDatabaseError::repository)
    }

    pub fn upsert_all(
        &self,
        datas: Vec<DownloadedEpisode>,
    ) -> Result<(), DownloadedEpisodeDatabaseError> {
        self.repository
            .downloaded_episode_save_all(datas)
            .map_err(DownloadedEpisodeDatabaseError::repository)?;
        Ok(())
    }

    #[cfg(test)]
    pub fn delete_bangumi(&self, bangumi_id: i64) -> Result<(), DownloadedEpisodeDatabaseError> {
        self.repository
            .downloaded_episode_delete_bangumi(bangumi_id)
            .map_err(DownloadedEpisodeDatabaseError::repository)
    }

    #[cfg(test)]
    pub fn delete_all(&self) -> Result<(), DownloadedEpisodeDatabaseError> {
        self.repository
            .downloaded_episode_delete_all()
            .map_err(DownloadedEpisodeDatabaseError::repository)
    }
}

#[derive(Debug)]
pub enum DownloadedEpisodeDatabaseError {
    Repository(String),
}

impl DownloadedEpisodeDatabaseError {
    fn repository(error: BoxError) -> Self {
        Self::Repository(error.to_string())
    }
}

impl fmt::Display for DownloadedEpisodeDatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Repository(error) => {
                write!(f, "downloaded episode repository error: {error}")
            }
        }
    }
}

impl Error for DownloadedEpisodeDatabaseError {}

#[derive(Debug, Clone)]
pub struct SqliteDownloadedEpisodeRepository {
    connection: SqliteConnection,
}

const DOWNLOADED_EPISODE_COLUMNS: &str =
    "id, bangumi_id, season, episode, name, torrent_hash, size, completed_at";

impl SqliteDownloadedEpisodeRepository {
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
            .map_err(|_| "downloaded episode database lock poisoned".to_owned())?;

        connection
            .execute_batch(
                r#"CREATE TABLE IF NOT EXISTS downloadedepisode (
                    id INTEGER NOT NULL PRIMARY KEY,
                    bangumi_id INTEGER NOT NULL,
                    season INTEGER NOT NULL,
                    episode REAL NOT NULL,
                    name TEXT NOT NULL DEFAULT '',
                    torrent_hash TEXT,
                    size INTEGER NOT NULL DEFAULT 0,
                    completed_at INTEGER NOT NULL DEFAULT 0,
                    CONSTRAINT uq_downloaded_episode UNIQUE (bangumi_id, season, episode)
                )"#,
            )
            .map_err(|error| error.to_string())?;

        let mut statement = connection
            .prepare("PRAGMA table_info(downloadedepisode)")
            .map_err(|error| error.to_string())?;
        let existing = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        drop(statement);

        for (name, definition) in [
            ("bangumi_id", "INTEGER NOT NULL DEFAULT 0"),
            ("season", "INTEGER NOT NULL DEFAULT 1"),
            ("episode", "REAL NOT NULL DEFAULT 0"),
            ("name", "TEXT NOT NULL DEFAULT ''"),
            ("torrent_hash", "TEXT"),
            ("size", "INTEGER NOT NULL DEFAULT 0"),
            ("completed_at", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !existing.iter().any(|column| column == name) {
                connection
                    .execute(
                        &format!("ALTER TABLE downloadedepisode ADD COLUMN {name} {definition}"),
                        [],
                    )
                    .map_err(|error| error.to_string())?;
            }
        }

        connection
            .execute(
                "CREATE UNIQUE INDEX IF NOT EXISTS uq_downloaded_episode ON downloadedepisode (bangumi_id, season, episode)",
                [],
            )
            .map_err(|error| error.to_string())?;
        connection
            .execute(
                "CREATE INDEX IF NOT EXISTS ix_downloadedepisode_bangumi_id ON downloadedepisode (bangumi_id)",
                [],
            )
            .map_err(|error| error.to_string())?;

        Ok(())
    }

    fn row_to_episode(row: &rusqlite::Row<'_>) -> rusqlite::Result<DownloadedEpisode> {
        Ok(DownloadedEpisode {
            id: Some(row.get(0)?),
            bangumi_id: row.get(1)?,
            season: row.get(2)?,
            episode: row.get(3)?,
            name: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
            torrent_hash: row.get(5)?,
            size: row.get::<_, Option<i64>>(6)?.unwrap_or(0),
            completed_at: row.get::<_, Option<i64>>(7)?.unwrap_or(0),
        })
    }

    fn save_with_connection(
        connection: &Connection,
        data: &DownloadedEpisode,
    ) -> Result<DownloadedEpisode, String> {
        let id = data.id.unwrap_or(-1);

        connection
            .execute(
                "INSERT INTO downloadedepisode
                 (id, bangumi_id, season, episode, name, torrent_hash, size, completed_at)
                 VALUES (NULLIF(?1, -1), ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(bangumi_id, season, episode) DO UPDATE SET
                    name = CASE
                        WHEN excluded.name <> '' THEN excluded.name
                        ELSE downloadedepisode.name
                    END,
                    torrent_hash = CASE
                        WHEN COALESCE(excluded.torrent_hash, '') <> '' THEN excluded.torrent_hash
                        ELSE downloadedepisode.torrent_hash
                    END,
                    size = CASE
                        WHEN excluded.size >= downloadedepisode.size THEN excluded.size
                        ELSE downloadedepisode.size
                    END,
                    completed_at = CASE
                        WHEN excluded.completed_at <> 0 THEN excluded.completed_at
                        ELSE downloadedepisode.completed_at
                    END",
                params![
                    id,
                    data.bangumi_id,
                    data.season,
                    data.episode,
                    &data.name,
                    data.torrent_hash.as_deref(),
                    data.size,
                    data.completed_at,
                ],
            )
            .map_err(|error| error.to_string())?;

        connection
            .query_row(
                &format!(
                    "SELECT {DOWNLOADED_EPISODE_COLUMNS}
                     FROM downloadedepisode
                     WHERE bangumi_id = ?1 AND season = ?2 AND episode = ?3"
                ),
                params![data.bangumi_id, data.season, data.episode],
                Self::row_to_episode,
            )
            .map_err(|error| error.to_string())
    }
}

impl SqliteDownloadedEpisodeRepository {
    pub fn downloaded_episode_all(&self) -> Result<Vec<DownloadedEpisode>, BoxError> {
        let connection = self.connection.lock().map_err(sqlite_episode_error)?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {DOWNLOADED_EPISODE_COLUMNS}
                 FROM downloadedepisode ORDER BY bangumi_id, season, episode"
            ))
            .map_err(sqlite_episode_error)?;
        let rows = statement
            .query_map([], Self::row_to_episode)
            .map_err(sqlite_episode_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_episode_error);
        rows
    }

    pub fn downloaded_episode_by_bangumi(
        &self,
        bangumi_id: i64,
    ) -> Result<Vec<DownloadedEpisode>, BoxError> {
        let connection = self.connection.lock().map_err(sqlite_episode_error)?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {DOWNLOADED_EPISODE_COLUMNS}
                 FROM downloadedepisode
                 WHERE bangumi_id = ?1
                 ORDER BY season, episode"
            ))
            .map_err(sqlite_episode_error)?;
        let rows = statement
            .query_map(params![bangumi_id], Self::row_to_episode)
            .map_err(sqlite_episode_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_episode_error);
        rows
    }

    pub fn latest_downloaded_episodes(&self) -> Result<HashMap<i64, f64>, BoxError> {
        let connection = self.connection.lock().map_err(sqlite_episode_error)?;
        let mut statement = connection
            .prepare(
                "SELECT bangumi_id, MAX(episode)
                 FROM downloadedepisode
                 GROUP BY bangumi_id",
            )
            .map_err(sqlite_episode_error)?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?)))
            .map_err(sqlite_episode_error)?;

        rows.collect::<rusqlite::Result<HashMap<_, _>>>()
            .map_err(sqlite_episode_error)
    }

    pub fn downloaded_episode_save(
        &self,
        data: DownloadedEpisode,
    ) -> Result<DownloadedEpisode, BoxError> {
        let connection = self.connection.lock().map_err(sqlite_episode_error)?;
        Self::save_with_connection(&connection, &data).map_err(sqlite_episode_error)
    }

    pub fn downloaded_episode_save_all(
        &self,
        datas: Vec<DownloadedEpisode>,
    ) -> Result<Vec<DownloadedEpisode>, BoxError> {
        let mut connection = self.connection.lock().map_err(sqlite_episode_error)?;
        let transaction = connection.transaction().map_err(sqlite_episode_error)?;
        let mut saved = Vec::with_capacity(datas.len());

        for data in datas {
            saved.push(
                Self::save_with_connection(&transaction, &data).map_err(sqlite_episode_error)?,
            );
        }

        transaction.commit().map_err(sqlite_episode_error)?;
        Ok(saved)
    }

    pub fn downloaded_episode_delete_bangumi(&self, bangumi_id: i64) -> Result<(), BoxError> {
        let connection = self.connection.lock().map_err(sqlite_episode_error)?;
        connection
            .execute(
                "DELETE FROM downloadedepisode WHERE bangumi_id = ?1",
                params![bangumi_id],
            )
            .map(|_| ())
            .map_err(sqlite_episode_error)
    }

    pub fn downloaded_episode_delete_all(&self) -> Result<(), BoxError> {
        let connection = self.connection.lock().map_err(sqlite_episode_error)?;
        connection
            .execute("DELETE FROM downloadedepisode", [])
            .map(|_| ())
            .map_err(sqlite_episode_error)
    }
}

#[derive(Debug, Clone)]
struct SqliteDownloadedEpisodeRepositoryError(String);

impl fmt::Display for SqliteDownloadedEpisodeRepositoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for SqliteDownloadedEpisodeRepositoryError {}

fn sqlite_episode_error(error: impl fmt::Display) -> BoxError {
    Box::new(SqliteDownloadedEpisodeRepositoryError(error.to_string()))
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;

    fn episode(bangumi_id: i64, season: i64, number: f64) -> DownloadedEpisode {
        DownloadedEpisode {
            id: None,
            bangumi_id,
            season,
            episode: number,
            name: format!("S{season}E{number}"),
            torrent_hash: Some(format!("hash-{bangumi_id}-{number}")),
            size: 100,
            completed_at: 10,
        }
    }

    #[test]
    fn sqlite_repository_upserts_by_bangumi_season_episode() {
        let repository = SqliteDownloadedEpisodeRepository::open_in_memory().unwrap();
        let first = repository
            .downloaded_episode_save(DownloadedEpisode {
                id: None,
                bangumi_id: 3,
                season: 1,
                episode: 2.0,
                name: "Episode 2".to_owned(),
                torrent_hash: Some("old-hash".to_owned()),
                size: 100,
                completed_at: 10,
            })
            .unwrap();
        let second = repository
            .downloaded_episode_save(DownloadedEpisode {
                id: None,
                bangumi_id: 3,
                season: 1,
                episode: 2.0,
                name: "Episode 2 (better)".to_owned(),
                torrent_hash: Some("new-hash".to_owned()),
                size: 200,
                completed_at: 20,
            })
            .unwrap();

        assert_eq!(first.id, second.id);
        assert_eq!(repository.downloaded_episode_all().unwrap().len(), 1);
        assert_eq!(second.name, "Episode 2 (better)");
        assert_eq!(second.size, 200);

        repository.downloaded_episode_delete_bangumi(3).unwrap();
        assert!(repository.downloaded_episode_all().unwrap().is_empty());
    }

    #[test]
    fn sqlite_database_and_wrapper_merge_sort_and_delete_rows() {
        let repository = SqliteDownloadedEpisodeRepository::open_in_memory().unwrap();
        repository
            .downloaded_episode_save_all(vec![
                episode(1, 2, 1.0),
                episode(1, 1, 3.0),
                episode(2, 1, 4.0),
            ])
            .unwrap();
        let database = DownloadedEpisodeDatabase::new(Arc::new(repository.clone()));

        let sorted = database.search_bangumi(1).unwrap();
        assert_eq!(
            sorted.iter().map(|row| row.episode).collect::<Vec<_>>(),
            vec![3.0, 1.0]
        );
        assert_eq!(database.latest_all().unwrap().get(&1), Some(&3.0));
        assert_eq!(database.latest_all().unwrap().get(&2), Some(&4.0));

        let merged = database
            .upsert(DownloadedEpisode {
                name: "更新".to_owned(),
                torrent_hash: Some("new-hash".to_owned()),
                size: 50,
                completed_at: 20,
                ..episode(1, 2, 1.0)
            })
            .unwrap();
        assert_eq!(merged.name, "更新");
        assert_eq!(merged.size, 100);
        assert_eq!(merged.completed_at, 20);

        let preserved = database
            .upsert(DownloadedEpisode {
                name: String::new(),
                torrent_hash: Some(String::new()),
                size: 10,
                completed_at: 0,
                ..episode(1, 2, 1.0)
            })
            .unwrap();
        assert_eq!(preserved.name, "更新");
        assert_eq!(preserved.torrent_hash.as_deref(), Some("new-hash"));
        assert_eq!(preserved.size, 100);
        assert_eq!(preserved.completed_at, 20);

        database
            .upsert_all(vec![episode(1, 2, 2.0), episode(3, 1, 1.0)])
            .unwrap();
        assert_eq!(repository.downloaded_episode_all().unwrap().len(), 5);
        database.delete_bangumi(1).unwrap();
        assert!(repository
            .downloaded_episode_all()
            .unwrap()
            .iter()
            .all(|row| row.bangumi_id != 1));
        database.delete_all().unwrap();
        assert!(repository.downloaded_episode_all().unwrap().is_empty());
    }

    #[test]
    fn sqlite_database_supports_batch_upsert_and_filtering() {
        let repository = SqliteDownloadedEpisodeRepository::open_in_memory().unwrap();
        let database = DownloadedEpisodeDatabase::new(Arc::new(repository.clone()));
        database
            .upsert_all(vec![
                episode(8, 1, 2.0),
                episode(8, 1, 1.0),
                episode(9, 1, 1.0),
            ])
            .unwrap();

        assert_eq!(database.search_bangumi(8).unwrap().len(), 2);
        assert_eq!(database.latest_all().unwrap().get(&8), Some(&2.0));
        assert_eq!(
            repository.downloaded_episode_by_bangumi(99).unwrap().len(),
            0
        );

        let updated = database
            .upsert(DownloadedEpisode {
                size: 300,
                ..episode(8, 1, 1.0)
            })
            .unwrap();
        assert_eq!(updated.size, 300);
        database.delete_bangumi(8).unwrap();
        assert_eq!(repository.downloaded_episode_all().unwrap().len(), 1);
        database.delete_all().unwrap();
        assert!(repository.downloaded_episode_all().unwrap().is_empty());
    }
}
