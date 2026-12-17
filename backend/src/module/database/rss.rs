use std::io::{self, Write};
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use super::{write_json_array, SqliteConnection, JSON_PAGE_SIZE};
use crate::module::models::rss::{RSSItem, RSSUpdate};

/// SQLite-backed RSS repository.
///
/// The table and column names match the SQLModel table used by the Python
/// implementation so an existing `data.db` can be opened directly.
#[derive(Clone)]
pub struct SqliteRSSRepository {
    connection: SqliteConnection,
}

const RSS_COLUMNS: &str = "id, name, url, aggregate, aggregate_deduplicate, parser, enabled";

impl SqliteRSSRepository {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let repository = Self {
            connection: SqliteConnection::open(path)?,
        };
        repository.ensure_schema()?;
        repository.repair_legacy_rows()?;
        Ok(repository)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let repository = Self {
            connection: SqliteConnection::open_in_memory()?,
        };
        repository.ensure_schema()?;
        repository.repair_legacy_rows()?;
        Ok(repository)
    }

    fn ensure_schema(&self) -> Result<(), String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "rss database lock poisoned".to_owned())?;

        connection
            .execute_batch(
                r#"CREATE TABLE IF NOT EXISTS rssitem (
                    id INTEGER NOT NULL PRIMARY KEY,
                    name TEXT,
                    url TEXT NOT NULL DEFAULT 'https://mikanani.me',
                    aggregate INTEGER NOT NULL DEFAULT 0,
                    aggregate_deduplicate INTEGER NOT NULL DEFAULT 0,
                    parser TEXT NOT NULL DEFAULT 'mikan',
                    enabled INTEGER NOT NULL DEFAULT 1
                )"#,
            )
            .map_err(|error| error.to_string())?;

        let mut statement = connection
            .prepare("PRAGMA table_info(rssitem)")
            .map_err(|error| error.to_string())?;
        let existing = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        drop(statement);

        if !existing
            .iter()
            .any(|column| column == "aggregate_deduplicate")
        {
            connection
                .execute(
                    "ALTER TABLE rssitem ADD COLUMN aggregate_deduplicate INTEGER NOT NULL DEFAULT 0",
                    [],
                )
                .map_err(|error| error.to_string())?;
        }

        Ok(())
    }

    fn repair_legacy_rows(&self) -> Result<(), String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "rss database lock poisoned".to_owned())?;

        let has_zero_id = connection
            .query_row("SELECT 1 FROM rssitem WHERE id = 0 LIMIT 1", [], |row| {
                row.get::<_, i64>(0)
            })
            .optional()
            .map_err(|error| error.to_string())?
            .is_some();

        if !has_zero_id {
            return Ok(());
        }

        let next_id = connection
            .query_row(
                "SELECT COALESCE(MAX(id), 0) + 1 FROM rssitem WHERE id <> 0",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|error| error.to_string())?;

        connection
            .execute(
                "UPDATE rssitem SET id = ?1, enabled = 1 WHERE id = 0",
                params![next_id],
            )
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn row_to_rss(row: &rusqlite::Row<'_>) -> rusqlite::Result<RSSItem> {
        Ok(RSSItem {
            id: Some(row.get(0)?),
            name: row.get(1)?,
            url: row
                .get::<_, Option<String>>(2)?
                .unwrap_or_else(|| "https://mikanani.me".to_owned()),
            aggregate: row.get::<_, i64>(3)? != 0,
            aggregate_deduplicate: row.get::<_, i64>(4)? != 0,
            parser: row
                .get::<_, Option<String>>(5)?
                .unwrap_or_else(|| "mikan".to_owned()),
            enabled: row.get::<_, i64>(6)? != 0,
        })
    }

    fn insert(&self, connection: &Connection, data: &RSSItem) -> Result<i64, String> {
        if let Some(id) = data.id {
            connection
                .execute(
                    &format!(
                        "INSERT INTO rssitem ({RSS_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
                    ),
                    params![
                        id,
                        data.name.as_deref(),
                        &data.url,
                        data.aggregate as i64,
                        (data.aggregate && data.aggregate_deduplicate) as i64,
                        &data.parser,
                        data.enabled as i64,
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(id)
        } else {
            connection
                .execute(
                    "INSERT INTO rssitem
                     (name, url, aggregate, aggregate_deduplicate, parser, enabled)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        data.name.as_deref(),
                        &data.url,
                        data.aggregate as i64,
                        (data.aggregate && data.aggregate_deduplicate) as i64,
                        &data.parser,
                        data.enabled as i64,
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(connection.last_insert_rowid())
        }
    }
}

impl SqliteRSSRepository {
    pub fn insert_unique(&self, data: RSSItem) -> Result<bool, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "rss database lock poisoned".to_owned())?;

        let exists = connection
            .query_row(
                "SELECT 1 FROM rssitem WHERE url = ?1 LIMIT 1",
                params![&data.url],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .is_some();

        if exists {
            return Ok(false);
        }

        self.insert(&connection, &data).map(|_| true)
    }

    pub fn update(&self, id: i64, data: RSSUpdate) -> Result<bool, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "rss database lock poisoned".to_owned())?;

        let current = connection
            .query_row(
                &format!("SELECT {RSS_COLUMNS} FROM rssitem WHERE id = ?1"),
                params![id],
                Self::row_to_rss,
            )
            .optional()
            .map_err(|error| error.to_string())?;

        let Some(current) = current else {
            return Ok(false);
        };

        // `RSSUpdate` uses `Option` fields to mirror the generated Rust model.
        // Applying only present values keeps existing non-null RSS columns
        // intact while still honoring the defaults represented by that model.
        let aggregate = data.aggregate.unwrap_or(current.aggregate);
        let aggregate_deduplicate = if aggregate {
            data.aggregate_deduplicate
                .unwrap_or(current.aggregate_deduplicate)
        } else {
            false
        };
        let updated = RSSItem {
            id: Some(id),
            name: data.name.or(current.name),
            url: data.url.unwrap_or(current.url),
            aggregate,
            aggregate_deduplicate,
            parser: data.parser.unwrap_or(current.parser),
            enabled: data.enabled.unwrap_or(current.enabled),
        };

        connection
            .execute(
                "UPDATE rssitem
                 SET name = ?1, url = ?2, aggregate = ?3,
                     aggregate_deduplicate = ?4, parser = ?5, enabled = ?6
                 WHERE id = ?7",
                params![
                    updated.name.as_deref(),
                    &updated.url,
                    updated.aggregate as i64,
                    updated.aggregate_deduplicate as i64,
                    &updated.parser,
                    updated.enabled as i64,
                    id,
                ],
            )
            .map(|changed| changed > 0)
            .map_err(|error| error.to_string())
    }

    pub fn set_enabled(&self, id: i64, enabled: bool) -> Result<bool, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "rss database lock poisoned".to_owned())?;

        connection
            .execute(
                "UPDATE rssitem SET enabled = ?1 WHERE id = ?2",
                params![enabled as i64, id],
            )
            .map(|changed| changed > 0)
            .map_err(|error| error.to_string())
    }

    pub fn by_id(&self, id: i64) -> Result<Option<RSSItem>, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "rss database lock poisoned".to_owned())?;

        connection
            .query_row(
                &format!("SELECT {RSS_COLUMNS} FROM rssitem WHERE id = ?1"),
                params![id],
                Self::row_to_rss,
            )
            .optional()
            .map_err(|error| error.to_string())
    }

    pub fn all(&self) -> Result<Vec<RSSItem>, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "rss database lock poisoned".to_owned())?;

        let mut statement = connection
            .prepare(&format!("SELECT {RSS_COLUMNS} FROM rssitem ORDER BY id"))
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], Self::row_to_rss)
            .map_err(|error| error.to_string())?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn write_all_json<W: Write>(&self, writer: W) -> io::Result<()> {
        let mut last_id = i64::MIN;
        let query = format!(
            "SELECT {RSS_COLUMNS}
             FROM rssitem WHERE id > ?1 ORDER BY id LIMIT ?2"
        );

        write_json_array(writer, |page: &mut Vec<RSSItem>| {
            let connection = self.connection.lock().map_err(io::Error::other)?;
            let mut statement = connection
                .prepare_cached(&query)
                .map_err(io::Error::other)?;
            let rows = statement
                .query_map(params![last_id, JSON_PAGE_SIZE], Self::row_to_rss)
                .map_err(io::Error::other)?;

            for row in rows {
                let row = row.map_err(io::Error::other)?;
                last_id = row.id.unwrap_or(last_id);
                page.push(row);
            }

            Ok(!page.is_empty())
        })
    }

    pub fn active(&self) -> Result<Vec<RSSItem>, String> {
        self.query_filtered("enabled != 0")
    }

    pub fn aggregate(&self) -> Result<Vec<RSSItem>, String> {
        self.query_filtered("aggregate != 0 AND enabled != 0")
    }

    pub fn delete(&self, id: i64) -> Result<bool, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "rss database lock poisoned".to_owned())?;

        connection
            .execute("DELETE FROM rssitem WHERE id = ?1", params![id])
            .map(|changed| changed > 0)
            .map_err(|error| error.to_string())
    }

    pub fn delete_all(&self) {
        if let Ok(connection) = self.connection.lock() {
            let _ = connection.execute("DELETE FROM rssitem", []);
        }
    }
}

impl SqliteRSSRepository {
    fn query_filtered(&self, predicate: &str) -> Result<Vec<RSSItem>, String> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| "rss database lock poisoned".to_owned())?;

        let mut statement = connection
            .prepare(&format!(
                "SELECT {RSS_COLUMNS} FROM rssitem WHERE {predicate} ORDER BY id"
            ))
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], Self::row_to_rss)
            .map_err(|error| error.to_string())?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_repository_round_trips_rss_rows() {
        let repository = SqliteRSSRepository::open_in_memory().unwrap();
        let data = RSSItem {
            name: Some("示例订阅".to_owned()),
            url: "https://example.com/rss".to_owned(),
            aggregate: true,
            aggregate_deduplicate: true,
            parser: "custom".to_owned(),
            ..RSSItem::default()
        };

        assert!(repository.insert_unique(data.clone()).unwrap());
        assert!(!repository.insert_unique(data).unwrap());

        let rows = repository.all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name.as_deref(), Some("示例订阅"));
        assert_eq!(rows[0].url, "https://example.com/rss");
        assert!(rows[0].aggregate);
        assert!(rows[0].aggregate_deduplicate);
        assert_eq!(rows[0].parser, "custom");
        assert!(rows[0].enabled);

        for id in 2..=130 {
            assert!(repository
                .insert_unique(RSSItem {
                    id: Some(id),
                    url: format!("https://example.com/rss/{id}"),
                    ..RSSItem::default()
                })
                .unwrap());
        }

        let mut json = Vec::new();
        repository.write_all_json(&mut json).unwrap();
        let serialized: Vec<RSSItem> = serde_json::from_slice(&json).unwrap();
        assert_eq!(serialized, repository.all().unwrap());
    }

    #[test]
    fn sqlite_repository_filters_active_and_aggregate_rows() {
        let repository = SqliteRSSRepository::open_in_memory().unwrap();
        assert!(repository
            .insert_unique(RSSItem {
                url: "https://example.com/active".to_owned(),
                aggregate: true,
                ..RSSItem::default()
            })
            .unwrap());
        assert!(repository
            .insert_unique(RSSItem {
                url: "https://example.com/disabled".to_owned(),
                aggregate: true,
                enabled: false,
                ..RSSItem::default()
            })
            .unwrap());
        assert!(repository
            .insert_unique(RSSItem {
                url: "https://example.com/plain".to_owned(),
                ..RSSItem::default()
            })
            .unwrap());

        assert_eq!(repository.all().unwrap().len(), 3);
        assert_eq!(repository.active().unwrap().len(), 2);
        assert_eq!(repository.aggregate().unwrap().len(), 1);
        assert_eq!(
            repository.aggregate().unwrap()[0].url,
            "https://example.com/active"
        );
    }

    #[test]
    fn repairs_legacy_zero_id_rss_rows() {
        let repository = SqliteRSSRepository::open_in_memory().unwrap();
        assert!(repository
            .insert_unique(RSSItem {
                id: Some(0),
                url: "https://example.com/legacy".to_owned(),
                enabled: false,
                ..RSSItem::default()
            })
            .unwrap());

        repository.repair_legacy_rows().unwrap();

        let repaired = repository.all().unwrap();
        assert_eq!(repaired.len(), 1);
        assert_eq!(repaired[0].id, Some(1));
        assert!(repaired[0].enabled);
    }

    #[test]
    fn sqlite_repository_updates_and_deletes_rows() {
        let repository = SqliteRSSRepository::open_in_memory().unwrap();
        assert!(repository
            .insert_unique(RSSItem {
                id: Some(42),
                url: "https://example.com/old".to_owned(),
                ..RSSItem::default()
            })
            .unwrap());

        assert!(repository
            .update(
                42,
                RSSUpdate {
                    name: Some("更新后的订阅".to_owned()),
                    url: Some("https://example.com/new".to_owned()),
                    aggregate: Some(true),
                    aggregate_deduplicate: Some(true),
                    parser: Some("mikan".to_owned()),
                    enabled: Some(false),
                },
            )
            .unwrap());

        let updated = repository.by_id(42).unwrap().unwrap();
        assert_eq!(updated.name.as_deref(), Some("更新后的订阅"));
        assert_eq!(updated.url, "https://example.com/new");
        assert!(updated.aggregate);
        assert!(updated.aggregate_deduplicate);
        assert!(!updated.enabled);

        assert!(repository
            .update(
                42,
                RSSUpdate {
                    aggregate: Some(false),
                    aggregate_deduplicate: Some(true),
                    ..RSSUpdate::default()
                },
            )
            .unwrap());
        assert!(!repository.by_id(42).unwrap().unwrap().aggregate_deduplicate);

        assert!(repository.delete(42).unwrap());
        assert!(repository.by_id(42).unwrap().is_none());
        assert!(!repository.update(42, RSSUpdate::default()).unwrap());
    }

    #[test]
    fn sqlite_repository_partial_update_keeps_omitted_fields() {
        let repository = SqliteRSSRepository::open_in_memory().unwrap();
        assert!(repository
            .insert_unique(RSSItem {
                id: Some(7),
                name: Some("原名称".to_owned()),
                url: "https://example.com/original".to_owned(),
                aggregate: true,
                aggregate_deduplicate: true,
                parser: "custom".to_owned(),
                enabled: false,
            })
            .unwrap());

        assert!(repository
            .update(
                7,
                RSSUpdate {
                    url: Some("https://example.com/updated".to_owned()),
                    ..RSSUpdate::default()
                },
            )
            .unwrap());

        let updated = repository.by_id(7).unwrap().unwrap();
        assert_eq!(updated.name.as_deref(), Some("原名称"));
        assert_eq!(updated.url, "https://example.com/updated");
        assert!(updated.aggregate);
        assert!(updated.aggregate_deduplicate);
        assert_eq!(updated.parser, "custom");
        assert!(!updated.enabled);
    }

    #[test]
    fn sqlite_repository_and_database_cover_all_rss_operations() {
        let repository = SqliteRSSRepository::open_in_memory().unwrap();
        assert!(repository
            .insert_unique(RSSItem {
                id: Some(1),
                name: Some("聚合".to_owned()),
                url: "https://example.com/aggregate".to_owned(),
                aggregate: true,
                ..RSSItem::default()
            })
            .unwrap());
        assert!(!repository
            .insert_unique(RSSItem {
                id: Some(2),
                url: "https://example.com/aggregate".to_owned(),
                ..RSSItem::default()
            })
            .unwrap());
        assert!(repository
            .insert_unique(RSSItem {
                id: Some(2),
                url: "https://example.com/plain".to_owned(),
                ..RSSItem::default()
            })
            .unwrap());
        assert!(repository
            .insert_unique(RSSItem {
                id: Some(3),
                url: "https://example.com/disabled".to_owned(),
                enabled: false,
                ..RSSItem::default()
            })
            .unwrap());
        assert_eq!(repository.all().unwrap().len(), 3);
        assert_eq!(repository.active().unwrap().len(), 2);
        assert_eq!(repository.aggregate().unwrap().len(), 1);

        assert!(repository
            .update(
                1,
                RSSUpdate {
                    name: Some("更新".to_owned()),
                    ..RSSUpdate::default()
                }
            )
            .unwrap());
        assert!(repository.set_enabled(2, false).unwrap());
        assert!(repository.set_enabled(2, true).unwrap());
        assert_eq!(
            repository.by_id(1).unwrap().unwrap().name.as_deref(),
            Some("更新")
        );
        assert!(repository.by_id(99).unwrap().is_none());
        assert!(repository.delete(2).unwrap());
        repository.delete_all();
        assert!(repository.all().unwrap().is_empty());
    }

    #[test]
    fn sqlite_repository_supports_enable_disable_and_delete_all() {
        let repository = SqliteRSSRepository::open_in_memory().unwrap();
        assert!(repository
            .insert_unique(RSSItem {
                id: Some(9),
                url: "https://example.com/one".to_owned(),
                ..RSSItem::default()
            })
            .unwrap());
        assert!(repository.set_enabled(9, false).unwrap());
        assert!(repository.active().unwrap().is_empty());
        assert!(repository.set_enabled(9, true).unwrap());
        assert_eq!(repository.active().unwrap().len(), 1);
        assert!(!repository.set_enabled(99, false).unwrap());
        assert!(repository.delete(9).unwrap());
        assert!(!repository.delete(99).unwrap());
        repository.delete_all();
        assert!(repository.all().unwrap().is_empty());
    }

    #[test]
    fn sqlite_repository_surfaces_read_errors() {
        let repository = SqliteRSSRepository::open_in_memory().unwrap();
        repository
            .connection
            .lock()
            .unwrap()
            .execute_batch("DROP TABLE rssitem")
            .unwrap();

        assert!(repository.by_id(1).is_err());
        assert!(repository.all().is_err());
        assert!(repository.active().is_err());
        assert!(repository.aggregate().is_err());
        assert!(repository
            .insert_unique(RSSItem {
                url: "https://example.com/broken".to_owned(),
                ..RSSItem::default()
            })
            .is_err());
        assert!(repository.update(1, RSSUpdate::default()).is_err());
        assert!(repository.set_enabled(1, true).is_err());
    }

    #[test]
    fn legacy_rss_schema_defaults_cross_aggregate_deduplication_to_disabled() {
        let path = std::env::temp_dir().join(format!(
            "autobangumi-rss-schema-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE rssitem (
                         id INTEGER PRIMARY KEY,
                         name TEXT,
                         url TEXT NOT NULL,
                         aggregate INTEGER NOT NULL DEFAULT 0,
                         parser TEXT NOT NULL DEFAULT 'mikan',
                         enabled INTEGER NOT NULL DEFAULT 1
                     );
                     INSERT INTO rssitem (id, name, url, aggregate)
                     VALUES (1, 'legacy', 'https://example.com/legacy', 1);",
                )
                .unwrap();
        }

        let repository = SqliteRSSRepository::open(&path).unwrap();
        let row = repository.by_id(1).unwrap().unwrap();
        assert!(!row.aggregate_deduplicate);
        drop(repository);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
