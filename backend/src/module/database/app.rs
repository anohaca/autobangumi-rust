use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{params, Connection, Transaction};

use super::bangumi::SqliteBangumiRepository;
use super::connection::SqliteConnection;
use super::downloaded_episode::SqliteDownloadedEpisodeRepository;
use super::rss::SqliteRSSRepository;
use super::torrent::SqliteTorrentRepository;
use super::user::SqliteUserRepository;

pub const DATABASE_SCHEMA_VERSION: i64 = 3;

/// Central database coordinator.
///
/// Repositories intentionally keep independent WAL connections so RSS and
/// renamer readers/writers can progress concurrently. This coordinator owns a
/// dedicated connection for schema versioning and operations that must be
/// atomic across repository/table boundaries.
#[derive(Clone)]
pub struct AppDatabase {
    path: Arc<PathBuf>,
    transaction_connection: SqliteConnection,
}

pub struct DatabaseRepositories {
    pub users: SqliteUserRepository,
    pub bangumi: SqliteBangumiRepository,
    pub rss: SqliteRSSRepository,
    pub torrent: SqliteTorrentRepository,
    pub downloaded_episode: SqliteDownloadedEpisodeRepository,
}

impl AppDatabase {
    pub fn open(path: impl AsRef<Path>) -> Result<(Self, DatabaseRepositories), String> {
        let path = path.as_ref().to_path_buf();
        let transaction_connection = SqliteConnection::open(&path)?;

        // Repository constructors remain responsible for their table-level
        // compatibility migrations. Keeping all construction here gives the
        // process one migration entrypoint and one recorded schema version.
        let repositories = DatabaseRepositories {
            users: SqliteUserRepository::open(&path).map_err(|error| error.to_string())?,
            bangumi: SqliteBangumiRepository::open(&path)?,
            rss: SqliteRSSRepository::open(&path)?,
            torrent: SqliteTorrentRepository::open(&path)?,
            downloaded_episode: SqliteDownloadedEpisodeRepository::open(&path)?,
        };

        let database = Self {
            path: Arc::new(path),
            transaction_connection,
        };
        database.ensure_relationship_integrity()?;
        database.record_schema_version()?;

        Ok((database, repositories))
    }

    pub fn path(&self) -> &Path {
        self.path.as_path()
    }

    pub fn schema_version(&self) -> Result<i64, String> {
        self.transaction_connection
            .lock()?
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|error| error.to_string())
    }

    fn record_schema_version(&self) -> Result<(), String> {
        let connection = self.transaction_connection.lock()?;
        let current: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|error| error.to_string())?;
        if current < DATABASE_SCHEMA_VERSION {
            connection
                .pragma_update(None, "user_version", DATABASE_SCHEMA_VERSION)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn ensure_relationship_integrity(&self) -> Result<(), String> {
        let mut connection = self.transaction_connection.lock()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;

        transaction
            .execute(
                "UPDATE torrent
                 SET rss_id = NULL
                 WHERE rss_id IS NOT NULL
                   AND NOT EXISTS (SELECT 1 FROM rssitem WHERE rssitem.id = torrent.rss_id)",
                [],
            )
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "UPDATE torrent
                 SET bangumi_id = NULL
                 WHERE bangumi_id IS NOT NULL
                   AND NOT EXISTS (SELECT 1 FROM bangumi WHERE bangumi.id = torrent.bangumi_id)",
                [],
            )
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "DELETE FROM downloadedepisode
                 WHERE NOT EXISTS (
                     SELECT 1 FROM bangumi WHERE bangumi.id = downloadedepisode.bangumi_id
                 )",
                [],
            )
            .map_err(|error| error.to_string())?;

        let torrent_bangumi_fk = has_foreign_key(&transaction, "torrent", "bangumi_id", "bangumi")?;
        let torrent_rss_fk = has_foreign_key(&transaction, "torrent", "rss_id", "rssitem")?;
        if !torrent_bangumi_fk || !torrent_rss_fk {
            rebuild_torrent_table(&transaction, !torrent_bangumi_fk, !torrent_rss_fk)?;
        }
        if !has_foreign_key(&transaction, "downloadedepisode", "bangumi_id", "bangumi")? {
            rebuild_downloaded_episode_table(&transaction)?;
        }

        transaction.commit().map_err(|error| error.to_string())
    }

    /// Delete one bangumi and its downloaded-episode history atomically.
    pub fn delete_bangumi_and_episodes(&self, id: i64) -> Result<bool, String> {
        let mut connection = self.transaction_connection.lock()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "UPDATE torrent SET bangumi_id = NULL WHERE bangumi_id = ?1",
                params![id],
            )
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "DELETE FROM downloadedepisode WHERE bangumi_id = ?1",
                params![id],
            )
            .map_err(|error| error.to_string())?;
        let deleted = transaction
            .execute("DELETE FROM bangumi WHERE id = ?1", params![id])
            .map_err(|error| error.to_string())?
            > 0;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(deleted)
    }

    /// Detach RSS history and remove one subscription atomically.
    ///
    /// Torrent rows are historical records and may still be needed for
    /// downloaded-episode reconciliation, so deleting an RSS must not delete
    /// them. Clearing the optional foreign-key column first also works with
    /// databases that enforce `torrent.rss_id -> rssitem.id`.
    pub fn delete_rss_and_detach_torrents(&self, id: i64) -> Result<bool, String> {
        let mut connection = self.transaction_connection.lock()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "UPDATE torrent SET rss_id = NULL WHERE rss_id = ?1",
                params![id],
            )
            .map_err(|error| error.to_string())?;
        let deleted = transaction
            .execute("DELETE FROM rssitem WHERE id = ?1", params![id])
            .map_err(|error| error.to_string())?
            > 0;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(deleted)
    }

    /// Reset bangumi rules and episode history in one SQLite transaction.
    pub fn reset_bangumi_and_episodes(&self) -> Result<(), String> {
        let mut connection = self.transaction_connection.lock()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        transaction
            .execute("UPDATE torrent SET bangumi_id = NULL", [])
            .map_err(|error| error.to_string())?;
        transaction
            .execute("DELETE FROM downloadedepisode", [])
            .map_err(|error| error.to_string())?;
        transaction
            .execute("DELETE FROM bangumi", [])
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(())
    }
}

fn has_foreign_key(
    connection: &Connection,
    table: &str,
    from_column: &str,
    target_table: &str,
) -> Result<bool, String> {
    let mut statement = connection
        .prepare(&format!("PRAGMA foreign_key_list({table})"))
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(2)?, row.get::<_, String>(3)?))
        })
        .map_err(|error| error.to_string())?;

    for row in rows {
        let (target, from) = row.map_err(|error| error.to_string())?;
        if target == target_table && from == from_column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn rebuild_torrent_table(
    transaction: &Transaction<'_>,
    add_bangumi_fk: bool,
    add_rss_fk: bool,
) -> Result<(), String> {
    let mut constraints = Vec::new();
    if add_bangumi_fk {
        constraints.push("FOREIGN KEY(bangumi_id) REFERENCES bangumi(id)");
    }
    if add_rss_fk {
        constraints.push("FOREIGN KEY(rss_id) REFERENCES rssitem(id)");
    }
    rebuild_table_with_foreign_keys(transaction, "torrent", &constraints)
}

fn rebuild_downloaded_episode_table(transaction: &Transaction<'_>) -> Result<(), String> {
    rebuild_table_with_foreign_keys(
        transaction,
        "downloadedepisode",
        &["FOREIGN KEY(bangumi_id) REFERENCES bangumi(id)"],
    )
}

#[derive(Debug)]
struct SchemaObject {
    kind: String,
    name: String,
    sql: String,
}

fn rebuild_table_with_foreign_keys(
    transaction: &Transaction<'_>,
    table: &str,
    constraints: &[&str],
) -> Result<(), String> {
    let table_sql: String = transaction
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![table],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    let columns = table_columns(transaction, table)?;
    let schema_objects = table_schema_objects(transaction, table)?;
    let legacy_table = format!("{table}_legacy");
    let quoted_table = quote_identifier(table);
    let quoted_legacy_table = quote_identifier(&legacy_table);

    let open = table_sql
        .find('(')
        .ok_or_else(|| format!("invalid SQLite schema for {table}: missing '('"))?;
    let close = table_sql
        .rfind(')')
        .ok_or_else(|| format!("invalid SQLite schema for {table}: missing ')'"))?;
    let body = &table_sql[open + 1..close];
    let suffix = &table_sql[close + 1..];
    let separator = if body.trim_end().ends_with(',') {
        " "
    } else {
        ", "
    };
    let create_sql = format!(
        "CREATE TABLE {quoted_table} ({body}{separator}{}){suffix};",
        constraints.join(", ")
    );
    let quoted_columns = columns
        .iter()
        .map(|column| quote_identifier(column))
        .collect::<Vec<_>>()
        .join(", ");

    for object in &schema_objects {
        transaction
            .execute(
                &format!(
                    "DROP {} IF EXISTS {}",
                    object.kind.to_ascii_uppercase(),
                    quote_identifier(&object.name)
                ),
                [],
            )
            .map_err(|error| error.to_string())?;
    }
    transaction
        .execute(
            &format!("ALTER TABLE {quoted_table} RENAME TO {quoted_legacy_table}"),
            [],
        )
        .map_err(|error| error.to_string())?;
    transaction
        .execute_batch(&create_sql)
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            &format!(
                "INSERT INTO {quoted_table} ({quoted_columns})
                 SELECT {quoted_columns} FROM {quoted_legacy_table}"
            ),
            [],
        )
        .map_err(|error| error.to_string())?;
    transaction
        .execute(&format!("DROP TABLE {quoted_legacy_table}"), [])
        .map_err(|error| error.to_string())?;

    for object in schema_objects {
        transaction
            .execute_batch(&object.sql)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn table_columns(connection: &Connection, table: &str) -> Result<Vec<String>, String> {
    let mut statement = connection
        .prepare(&format!("PRAGMA table_xinfo({})", quote_identifier(table)))
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, i64>(6)?))
        })
        .map_err(|error| error.to_string())?;
    rows.filter_map(|row| match row {
        Ok((name, hidden)) if hidden == 0 => Some(Ok(name)),
        Ok(_) => None,
        Err(error) => Some(Err(error.to_string())),
    })
    .collect()
}

fn table_schema_objects(connection: &Connection, table: &str) -> Result<Vec<SchemaObject>, String> {
    let mut statement = connection
        .prepare(
            "SELECT type, name, sql FROM sqlite_master
             WHERE tbl_name = ?1 AND type IN ('index', 'trigger') AND sql IS NOT NULL
             ORDER BY type, name",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![table], |row| {
            Ok(SchemaObject {
                kind: row.get(0)?,
                name: row.get(1)?,
                sql: row.get(2)?,
            })
        })
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

fn quote_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::module::database::downloaded_episode::DownloadedEpisodeDatabase;

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "autobangumi-app-db-{}-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn cleanup(path: &Path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn coordinator_records_schema_version() {
        let path = temp_path();
        let (database, _repositories) = AppDatabase::open(&path).unwrap();
        assert_eq!(database.schema_version().unwrap(), DATABASE_SCHEMA_VERSION);
        drop(database);
        cleanup(&path);
    }

    #[test]
    fn cross_table_delete_is_atomic() {
        let path = temp_path();
        let (database, repositories) = AppDatabase::open(&path).unwrap();
        repositories
            .bangumi
            .insert_unique(crate::module::models::bangumi::Bangumi {
                id: Some(1),
                official_title: "Test".to_owned(),
                title_raw: "Test".to_owned(),
                ..Default::default()
            });
        repositories
            .torrent
            .save(crate::module::models::torrent::Torrent {
                bangumi_id: Some(1),
                url: "https://example.com/delete-bangumi-torrent".to_owned(),
                ..Default::default()
            })
            .unwrap();
        repositories
            .downloaded_episode
            .downloaded_episode_save(crate::module::models::torrent::DownloadedEpisode {
                id: None,
                bangumi_id: 1,
                season: 1,
                episode: 1.0,
                name: "Test - 01".to_owned(),
                torrent_hash: None,
                size: 1,
                completed_at: 1,
            })
            .unwrap();

        assert!(database.delete_bangumi_and_episodes(1).unwrap());
        assert!(repositories.bangumi.by_id(1).is_none());
        assert_eq!(
            repositories
                .torrent
                .find_by_id(1)
                .unwrap()
                .unwrap()
                .bangumi_id,
            None
        );
        assert!(
            DownloadedEpisodeDatabase::new(Arc::new(repositories.downloaded_episode.clone()))
                .search_bangumi(1)
                .unwrap()
                .is_empty()
        );

        drop(database);
        drop(repositories);
        cleanup(&path);
    }

    #[test]
    fn reset_bangumi_detaches_torrents_before_removing_rules() {
        let path = temp_path();
        let (database, repositories) = AppDatabase::open(&path).unwrap();
        repositories
            .bangumi
            .insert_unique(crate::module::models::bangumi::Bangumi {
                id: Some(1),
                official_title: "Reset".to_owned(),
                title_raw: "Reset".to_owned(),
                ..Default::default()
            });
        repositories
            .torrent
            .save(crate::module::models::torrent::Torrent {
                bangumi_id: Some(1),
                url: "https://example.com/reset-bangumi-torrent".to_owned(),
                ..Default::default()
            })
            .unwrap();

        database.reset_bangumi_and_episodes().unwrap();

        assert!(repositories.bangumi.by_id(1).is_none());
        assert_eq!(
            repositories
                .torrent
                .find_by_id(1)
                .unwrap()
                .unwrap()
                .bangumi_id,
            None
        );

        drop(database);
        drop(repositories);
        cleanup(&path);
    }

    #[test]
    fn rss_delete_detaches_torrents_before_removing_subscription() {
        let path = temp_path();
        let (database, repositories) = AppDatabase::open(&path).unwrap();
        repositories
            .rss
            .insert_unique(crate::module::models::rss::RSSItem {
                id: Some(1),
                url: "https://example.com/rss".to_owned(),
                ..Default::default()
            })
            .unwrap();
        repositories
            .torrent
            .save(crate::module::models::torrent::Torrent {
                rss_id: Some(1),
                url: "https://example.com/torrent".to_owned(),
                ..Default::default()
            })
            .unwrap();

        assert!(database.delete_rss_and_detach_torrents(1).unwrap());
        assert!(repositories.rss.by_id(1).unwrap().is_none());
        assert!(repositories.torrent.find_by_rss_id(1).unwrap().is_empty());

        drop(database);
        drop(repositories);
        cleanup(&path);
    }

    #[test]
    fn coordinator_repairs_orphans_and_enforces_relationships() {
        let path = temp_path();
        {
            let (database, repositories) = AppDatabase::open(&path).unwrap();
            repositories
                .bangumi
                .insert_unique(crate::module::models::bangumi::Bangumi {
                    id: Some(1),
                    official_title: "Existing".to_owned(),
                    title_raw: "Existing".to_owned(),
                    ..Default::default()
                });
            repositories
                .rss
                .insert_unique(crate::module::models::rss::RSSItem {
                    id: Some(1),
                    url: "https://example.com/existing-rss".to_owned(),
                    ..Default::default()
                })
                .unwrap();
            drop(database);
            drop(repositories);
        }

        {
            let connection = rusqlite::Connection::open(&path).unwrap();
            connection
                .execute_batch(
                    "PRAGMA foreign_keys = OFF;
                     INSERT INTO torrent
                       (id, bangumi_id, rss_id, name, url, homepage, downloaded, retry_count, retry_after)
                     VALUES
                       (999, 999, 999, 'orphan', 'https://example.com/orphan', NULL, 0, 0, 0);
                     INSERT INTO downloadedepisode
                       (id, bangumi_id, season, episode, name, torrent_hash, size, completed_at)
                     VALUES
                       (999, 999, 1, 1, 'orphan', NULL, 0, 0);",
                )
                .unwrap();
        }

        let (database, repositories) = AppDatabase::open(&path).unwrap();
        let connection = database.transaction_connection.lock().unwrap();
        let foreign_keys: i64 = connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        let torrent_foreign_keys: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM pragma_foreign_key_list('torrent')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let episode_foreign_keys: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM pragma_foreign_key_list('downloadedepisode')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let orphan_torrents: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM torrent WHERE id = 999 AND (bangumi_id IS NOT NULL OR rss_id IS NOT NULL)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let orphan_episodes: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM downloadedepisode WHERE id = 999",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let torrent_url_index: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_torrent_url'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let torrent_rss_index: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_torrent_rss_id'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let episode_bangumi_index: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'ix_downloadedepisode_bangumi_id'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let foreign_key_violations: i64 = connection
            .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })
            .unwrap();

        assert_eq!(foreign_keys, 1);
        assert_eq!(torrent_foreign_keys, 2);
        assert_eq!(episode_foreign_keys, 1);
        assert_eq!(orphan_torrents, 0);
        assert_eq!(orphan_episodes, 0);
        assert_eq!(torrent_url_index, 1);
        assert_eq!(torrent_rss_index, 1);
        assert_eq!(episode_bangumi_index, 1);
        assert_eq!(foreign_key_violations, 0);
        drop(connection);
        drop(database);
        drop(repositories);
        cleanup(&path);
    }

    #[test]
    fn legacy_relationship_upgrade_preserves_extensions_and_is_idempotent() {
        let path = temp_path();
        {
            let connection = rusqlite::Connection::open(&path).unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE bangumi (
                         id INTEGER PRIMARY KEY,
                         official_title TEXT NOT NULL DEFAULT '',
                         title_raw TEXT NOT NULL DEFAULT '',
                         season INTEGER NOT NULL DEFAULT 1,
                         eps_collect INTEGER NOT NULL DEFAULT 0,
                         \"offset\" INTEGER NOT NULL DEFAULT 0,
                         filter TEXT NOT NULL DEFAULT '',
                         rss_link TEXT NOT NULL DEFAULT '',
                         deleted INTEGER NOT NULL DEFAULT 0
                     );
                     CREATE TABLE rssitem (
                         id INTEGER PRIMARY KEY,
                         name TEXT,
                         url TEXT NOT NULL,
                         aggregate INTEGER NOT NULL DEFAULT 0,
                         parser TEXT NOT NULL DEFAULT 'mikan',
                         enabled INTEGER NOT NULL DEFAULT 1
                     );
                     CREATE TABLE torrent (
                         id INTEGER PRIMARY KEY,
                         bangumi_id INTEGER,
                         rss_id INTEGER,
                         name TEXT NOT NULL,
                         url TEXT NOT NULL,
                         homepage TEXT,
                         downloaded INTEGER NOT NULL DEFAULT 0,
                         retry_count INTEGER DEFAULT 0,
                         retry_after INTEGER DEFAULT 0,
                         legacy_note TEXT
                     );
                     CREATE UNIQUE INDEX idx_torrent_url ON torrent(url);
                     CREATE INDEX custom_torrent_name ON torrent(name);
                     CREATE TRIGGER custom_torrent_trigger
                     AFTER UPDATE OF name ON torrent
                     BEGIN
                         UPDATE torrent SET legacy_note = 'triggered' WHERE id = NEW.id;
                     END;
                     CREATE TABLE downloadedepisode (
                         id INTEGER PRIMARY KEY,
                         bangumi_id INTEGER NOT NULL,
                         season INTEGER NOT NULL,
                         episode REAL NOT NULL,
                         name TEXT NOT NULL,
                         torrent_hash TEXT,
                         size INTEGER NOT NULL,
                         completed_at INTEGER NOT NULL,
                         legacy_note TEXT
                     );
                     CREATE UNIQUE INDEX uq_downloaded_episode
                         ON downloadedepisode(bangumi_id, season, episode);
                     CREATE INDEX custom_episode_name ON downloadedepisode(name);
                     INSERT INTO bangumi (id, official_title, title_raw) VALUES (1, 'Existing', 'Existing');
                     INSERT INTO rssitem (id, url) VALUES (1, 'https://example.com/existing-rss');
                     INSERT INTO torrent
                         (id, bangumi_id, rss_id, name, url, legacy_note)
                     VALUES
                         (1, 1, 1, 'valid', 'https://example.com/valid', 'preserve');
                     INSERT INTO torrent
                         (id, bangumi_id, rss_id, name, url, legacy_note)
                     VALUES
                         (2, 999, 999, 'orphan', 'https://example.com/orphan', 'repair');
                     INSERT INTO downloadedepisode
                         (id, bangumi_id, season, episode, name, size, completed_at, legacy_note)
                     VALUES
                         (1, 1, 1, 1, 'valid', 1, 1, 'preserve');
                     INSERT INTO downloadedepisode
                         (id, bangumi_id, season, episode, name, size, completed_at, legacy_note)
                     VALUES
                         (2, 999, 1, 1, 'orphan', 1, 1, 'repair');",
                )
                .unwrap();
        }

        let (database, repositories) = AppDatabase::open(&path).unwrap();
        let connection = database.transaction_connection.lock().unwrap();
        let torrent_note: String = connection
            .query_row("SELECT legacy_note FROM torrent WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        let episode_note: String = connection
            .query_row(
                "SELECT legacy_note FROM downloadedepisode WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let custom_indexes: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'index' AND name IN ('custom_torrent_name', 'custom_episode_name')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let custom_triggers: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'trigger' AND name = 'custom_torrent_trigger'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let orphan_torrents: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM torrent
                 WHERE id = 2 AND (bangumi_id IS NOT NULL OR rss_id IS NOT NULL)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let orphan_episodes: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM downloadedepisode WHERE id = 2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(torrent_note, "preserve");
        assert_eq!(episode_note, "preserve");
        assert_eq!(custom_indexes, 2);
        assert_eq!(custom_triggers, 1);
        assert_eq!(orphan_torrents, 0);
        assert_eq!(orphan_episodes, 0);
        drop(connection);
        drop(database);
        drop(repositories);

        let (database, repositories) = AppDatabase::open(&path).unwrap();
        let connection = database.transaction_connection.lock().unwrap();
        let custom_indexes_after_reopen: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'index' AND name IN ('custom_torrent_name', 'custom_episode_name')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let custom_triggers_after_reopen: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'trigger' AND name = 'custom_torrent_trigger'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(custom_indexes_after_reopen, 2);
        assert_eq!(custom_triggers_after_reopen, 1);
        drop(connection);
        drop(database);
        drop(repositories);
        cleanup(&path);
    }
}
