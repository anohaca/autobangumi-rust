use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use log::warn;
use rusqlite::Connection;
use serde::ser::{SerializeSeq, Serializer as SerdeSerializer};
use serde::Serialize;
use serde_json::Serializer;

pub(crate) const JSON_PAGE_SIZE: i64 = 512;

/// Thread-safe SQLite connection owned by one repository.
///
/// Clones of the same repository share this connection. Different repositories
/// open independent SQLite connections to the same database file, so WAL mode
/// is useful for allowing readers and writers from the RSS/Renamer workers to
/// make progress concurrently.
#[derive(Debug, Clone)]
pub struct SqliteConnection {
    inner: Arc<Mutex<Connection>>,
}

impl SqliteConnection {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "failed to create database directory {}: {error}",
                    parent.display()
                )
            })?;
        }

        let connection = Connection::open(path).map_err(|error| error.to_string())?;
        configure_connection(&connection, true)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(connection)),
        })
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let connection = Connection::open_in_memory().map_err(|error| error.to_string())?;
        configure_connection(&connection, false)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(connection)),
        })
    }

    pub fn lock(&self) -> Result<MutexGuard<'_, Connection>, String> {
        self.inner
            .lock()
            .map_err(|_| "database lock poisoned".to_owned())
    }
}

fn configure_connection(connection: &Connection, file_backed: bool) -> Result<(), String> {
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|error| error.to_string())?;

    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(|error| error.to_string())?;

    if file_backed {
        // Each repository owns its own SQLite connection. WAL prevents a
        // long-running reader from blocking an unrelated writer and vice
        // versa. Some unusual/network filesystems cannot provide WAL's shared
        // memory semantics; keep startup compatible by falling back to the
        // filesystem's supported journal mode instead of refusing to start.
        let wal_enabled = match connection.query_row("PRAGMA journal_mode = WAL", [], |row| {
            row.get::<_, String>(0)
        }) {
            Ok(mode) if mode.eq_ignore_ascii_case("wal") => true,
            Ok(mode) => {
                warn!("SQLite WAL mode unavailable; using journal mode {mode}");
                false
            }
            Err(error) => {
                warn!("Unable to enable SQLite WAL mode: {error}");
                false
            }
        };

        if wal_enabled {
            connection
                .pragma_update(None, "synchronous", "NORMAL")
                .map_err(|error| error.to_string())?;
        }
    }

    Ok(())
}

/// Serialize a database-backed JSON array page by page.
///
/// The callback owns the database lock only while loading one page, so a slow
/// HTTP client does not hold SQLite hostage for the entire response.
pub(crate) fn write_json_array<W, T, F>(writer: W, mut next_page: F) -> io::Result<()>
where
    W: std::io::Write,
    T: Serialize,
    F: FnMut(&mut Vec<T>) -> io::Result<bool>,
{
    let mut serializer = Serializer::new(writer);
    let mut sequence = serializer.serialize_seq(None).map_err(io::Error::other)?;
    let mut page = Vec::with_capacity(JSON_PAGE_SIZE as usize);

    loop {
        page.clear();
        if !next_page(&mut page)? {
            break;
        }

        for item in &page {
            sequence.serialize_element(item).map_err(io::Error::other)?;
        }
    }

    sequence.end().map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_connections_use_wal_and_normal_synchronous() {
        let path = std::env::temp_dir().join(format!(
            "autobangumi-sqlite-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let database = SqliteConnection::open(&path).unwrap();
        let connection = database.lock().unwrap();

        let journal_mode: String = connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        let synchronous: i64 = connection
            .query_row("PRAGMA synchronous", [], |row| row.get(0))
            .unwrap();
        let foreign_keys: i64 = connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();

        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");
        assert_eq!(synchronous, 1);
        assert_eq!(foreign_keys, 1);

        drop(connection);
        drop(database);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn in_memory_connection_keeps_memory_journal_mode() {
        let database = SqliteConnection::open_in_memory().unwrap();
        let connection = database.lock().unwrap();
        let journal_mode: String = connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        let foreign_keys: i64 = connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();

        assert_eq!(journal_mode.to_ascii_lowercase(), "memory");
        assert_eq!(foreign_keys, 1);
    }
}
