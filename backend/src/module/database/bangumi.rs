use std::collections::HashMap;
use std::io::{self, Write};
use std::path::Path;

use log::debug;
use rusqlite::{params, Connection, OptionalExtension, Params};

use super::{write_json_array, SqliteConnection, JSON_PAGE_SIZE};
use crate::module::models::bangumi::{Bangumi, BangumiUpdate};
use crate::module::models::torrent::Torrent;
use crate::module::parser::analyser::raw_parser::raw_parser as parse_episode;

/// Immutable lookup snapshot used during one RSS refresh.
///
/// Matching used to reload all rows and linearly scan every title for every
/// torrent. Keeping the ordered rows preserves the legacy substring fallback,
/// while the language maps make the common exact-title path O(1).
#[derive(Debug, Clone, Default)]
pub struct BangumiMatchIndex {
    bangumis: Vec<Bangumi>,
    title_zh: HashMap<String, usize>,
    title_en: HashMap<String, usize>,
    title_jp: HashMap<String, usize>,
}

impl BangumiMatchIndex {
    pub fn new(bangumis: Vec<Bangumi>) -> Self {
        let mut index = Self {
            bangumis,
            ..Self::default()
        };

        for (position, bangumi) in index.bangumis.iter().enumerate() {
            if bangumi.deleted {
                continue;
            }

            for (value, map) in [
                (bangumi.title_zh.as_deref(), &mut index.title_zh),
                (bangumi.title_en.as_deref(), &mut index.title_en),
                (bangumi.title_jp.as_deref(), &mut index.title_jp),
            ] {
                if let Some(value) = value.filter(|value| !value.is_empty()) {
                    // `all()` is ordered by id. Keep the first match to
                    // preserve the old linear-search precedence.
                    map.entry(value.to_owned()).or_insert(position);
                }
            }
        }

        index
    }

    pub fn match_torrent(&self, torrent_name: &str) -> Option<Bangumi> {
        if let Ok(episode) = parse_episode(torrent_name) {
            for (value, map, label) in [
                (episode.title_zh.as_deref(), &self.title_zh, "中文"),
                (episode.title_en.as_deref(), &self.title_en, "英文"),
                (episode.title_jp.as_deref(), &self.title_jp, "日文"),
            ] {
                let Some(value) = value.filter(|value| !value.is_empty()) else {
                    continue;
                };
                let Some(&position) = map.get(value) else {
                    continue;
                };
                let matched = self.bangumis[position].clone();
                debug!(
                    "[Matcher] {}标题 {} -> {}",
                    label, value, matched.official_title
                );
                return Some(matched);
            }
        }

        let matched = self
            .bangumis
            .iter()
            .find(|bangumi| !bangumi.deleted && torrent_name.contains(&bangumi.title_raw));

        if let Some(matched) = matched {
            debug!(
                "[Matcher] 旧原标题 {} -> {}",
                matched.title_raw, matched.official_title
            );
        }

        matched.cloned()
    }
}

/// SQLite-backed Bangumi repository.
///
/// The table and column names match the SQLModel table used by the Python
/// implementation. Schema setup also adds columns introduced by later Python
/// versions when an older database is opened.
#[derive(Clone)]
pub struct SqliteBangumiRepository {
    connection: SqliteConnection,
}

const BANGUMI_COLUMNS: &str = "id, official_title, year, title_raw, title_zh, title_en, title_jp, season, season_raw, group_name, dpi, source, subtitle, eps_collect, offset, filter, rss_link, poster_link, poster_source_link, added, rule_name, save_path, deleted";
const BANGUMI_INSERT_COLUMNS: &str = "official_title, year, title_raw, title_zh, title_en, title_jp, season, season_raw, group_name, dpi, source, subtitle, eps_collect, offset, filter, rss_link, poster_link, poster_source_link, added, rule_name, save_path, deleted";

impl SqliteBangumiRepository {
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
            .map_err(|_| "bangumi database lock poisoned".to_owned())?;

        connection
            .execute_batch(
                r#"CREATE TABLE IF NOT EXISTS bangumi (
                    id INTEGER NOT NULL PRIMARY KEY,
                    official_title TEXT NOT NULL DEFAULT 'official_title',
                    year TEXT,
                    title_raw TEXT NOT NULL DEFAULT 'title_raw',
                    title_zh TEXT,
                    title_en TEXT,
                    title_jp TEXT,
                    season INTEGER NOT NULL DEFAULT 1,
                    season_raw TEXT,
                    group_name TEXT,
                    dpi TEXT,
                    source TEXT,
                    subtitle TEXT,
                    eps_collect INTEGER NOT NULL DEFAULT 0,
                    offset INTEGER NOT NULL DEFAULT 0,
                    filter TEXT NOT NULL DEFAULT '720,\d+-\d+',
                    rss_link TEXT NOT NULL DEFAULT '',
                    poster_link TEXT,
                    poster_source_link TEXT,
                    added INTEGER NOT NULL DEFAULT 0,
                    rule_name TEXT,
                    save_path TEXT,
                    deleted INTEGER NOT NULL DEFAULT 0
                )"#,
            )
            .map_err(|error| error.to_string())?;

        let mut statement = connection
            .prepare("PRAGMA table_info(bangumi)")
            .map_err(|error| error.to_string())?;
        let existing = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        drop(statement);

        let mut added_title_columns = false;
        for (name, definition) in [
            ("poster_source_link", "TEXT"),
            ("title_zh", "TEXT"),
            ("title_en", "TEXT"),
            ("title_jp", "TEXT"),
            ("deleted", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !existing.iter().any(|column| column == name) {
                connection
                    .execute(
                        &format!("ALTER TABLE bangumi ADD COLUMN {name} {definition}"),
                        [],
                    )
                    .map_err(|error| error.to_string())?;
                if matches!(name, "title_zh" | "title_en" | "title_jp") {
                    added_title_columns = true;
                }
            }
        }

        // `Database.ensure_schema()` in the Python implementation backfills
        // the language title columns when opening a pre-3.1 database. The
        // application opens each SQLite repository separately, so the generic
        // Database migration helper is not on this production path.
        if added_title_columns {
            let has_torrent_table = connection
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'torrent' LIMIT 1",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .optional()
                .map_err(|error| error.to_string())?
                .is_some();

            if has_torrent_table {
                let rows = {
                    let mut statement = connection
                        .prepare(
                            "SELECT b.id, b.title_raw, t.name
                             FROM bangumi b JOIN torrent t ON t.bangumi_id = b.id",
                        )
                        .map_err(|error| error.to_string())?;
                    let rows = statement
                        .query_map([], |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                            ))
                        })
                        .map_err(|error| error.to_string())?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|error| error.to_string())?;
                    rows
                };

                let mut counters: HashMap<i64, HashMap<&'static str, HashMap<String, usize>>> =
                    HashMap::new();
                for (bangumi_id, title_raw, torrent_name) in rows {
                    let Ok(episode) = parse_episode(&torrent_name) else {
                        continue;
                    };
                    let title_matches_raw = [
                        episode.title_zh.as_deref(),
                        episode.title_en.as_deref(),
                        episode.title_jp.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|title| title == title_raw);
                    if !title_matches_raw {
                        continue;
                    }

                    let fields = counters.entry(bangumi_id).or_default();
                    for (field, value) in [
                        ("title_zh", episode.title_zh),
                        ("title_en", episode.title_en),
                        ("title_jp", episode.title_jp),
                    ] {
                        if let Some(value) = value.filter(|value| !value.is_empty()) {
                            *fields.entry(field).or_default().entry(value).or_default() += 1;
                        }
                    }
                }

                for (bangumi_id, fields) in counters {
                    let most_common = |field: &str| {
                        fields.get(field).and_then(|values| {
                            values
                                .iter()
                                .max_by_key(|(_, count)| *count)
                                .map(|(value, _)| value.as_str())
                        })
                    };
                    connection
                        .execute(
                            "UPDATE bangumi SET title_zh = ?1, title_en = ?2, title_jp = ?3 WHERE id = ?4",
                            rusqlite::params![
                                most_common("title_zh"),
                                most_common("title_en"),
                                most_common("title_jp"),
                                bangumi_id,
                            ],
                        )
                        .map_err(|error| error.to_string())?;
                }
            }
        }

        connection
            .execute(
                "CREATE INDEX IF NOT EXISTS idx_bangumi_title_raw ON bangumi(title_raw)",
                [],
            )
            .map_err(|error| error.to_string())?;

        Ok(())
    }

    fn row_to_bangumi(row: &rusqlite::Row<'_>) -> rusqlite::Result<Bangumi> {
        Ok(Bangumi {
            id: Some(row.get(0)?),
            official_title: row
                .get::<_, Option<String>>(1)?
                .unwrap_or_else(|| "official_title".to_owned()),
            year: row.get(2)?,
            title_raw: row
                .get::<_, Option<String>>(3)?
                .unwrap_or_else(|| "title_raw".to_owned()),
            title_zh: row.get(4)?,
            title_en: row.get(5)?,
            title_jp: row.get(6)?,
            season: row.get::<_, Option<i64>>(7)?.unwrap_or(1),
            season_raw: row.get(8)?,
            group_name: row.get(9)?,
            dpi: row.get(10)?,
            source: row.get(11)?,
            subtitle: row.get(12)?,
            eps_collect: row.get::<_, i64>(13)? != 0,
            offset: row.get::<_, Option<i64>>(14)?.unwrap_or(0),
            filter: row
                .get::<_, Option<String>>(15)?
                .unwrap_or_else(|| r"720,\d+-\d+".to_owned()),
            rss_link: row.get::<_, Option<String>>(16)?.unwrap_or_default(),
            poster_link: row.get(17)?,
            poster_source_link: row.get(18)?,
            added: row.get::<_, i64>(19)? != 0,
            rule_name: row.get(20)?,
            save_path: row.get(21)?,
            deleted: row.get::<_, i64>(22)? != 0,
        })
    }

    fn insert(&self, connection: &Connection, data: &Bangumi) -> Result<i64, String> {
        if let Some(id) = data.id {
            connection
                .execute(
                    &format!(
                        "INSERT INTO bangumi ({BANGUMI_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)"
                    ),
                    params![
                        id,
                        &data.official_title,
                        data.year.as_deref(),
                        &data.title_raw,
                        data.title_zh.as_deref(),
                        data.title_en.as_deref(),
                        data.title_jp.as_deref(),
                        data.season,
                        data.season_raw.as_deref(),
                        data.group_name.as_deref(),
                        data.dpi.as_deref(),
                        data.source.as_deref(),
                        data.subtitle.as_deref(),
                        data.eps_collect as i64,
                        data.offset,
                        &data.filter,
                        &data.rss_link,
                        data.poster_link.as_deref(),
                        data.poster_source_link.as_deref(),
                        data.added as i64,
                        data.rule_name.as_deref(),
                        data.save_path.as_deref(),
                        data.deleted as i64,
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(id)
        } else {
            connection
                .execute(
                    &format!(
                        "INSERT INTO bangumi ({BANGUMI_INSERT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)"
                    ),
                    params![
                        &data.official_title,
                        data.year.as_deref(),
                        &data.title_raw,
                        data.title_zh.as_deref(),
                        data.title_en.as_deref(),
                        data.title_jp.as_deref(),
                        data.season,
                        data.season_raw.as_deref(),
                        data.group_name.as_deref(),
                        data.dpi.as_deref(),
                        data.source.as_deref(),
                        data.subtitle.as_deref(),
                        data.eps_collect as i64,
                        data.offset,
                        &data.filter,
                        &data.rss_link,
                        data.poster_link.as_deref(),
                        data.poster_source_link.as_deref(),
                        data.added as i64,
                        data.rule_name.as_deref(),
                        data.save_path.as_deref(),
                        data.deleted as i64,
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(connection.last_insert_rowid())
        }
    }

    fn replace_with_connection(connection: &Connection, data: &Bangumi) -> Result<bool, String> {
        let Some(id) = data.id else {
            return Ok(false);
        };

        connection
            .execute(
                "UPDATE bangumi SET
                    official_title = ?1, year = ?2, title_raw = ?3,
                    title_zh = ?4, title_en = ?5, title_jp = ?6,
                    season = ?7, season_raw = ?8, group_name = ?9,
                    dpi = ?10, source = ?11, subtitle = ?12,
                    eps_collect = ?13, offset = ?14, filter = ?15,
                    rss_link = ?16, poster_link = ?17,
                    poster_source_link = ?18, added = ?19,
                    rule_name = ?20, save_path = ?21, deleted = ?22
                 WHERE id = ?23",
                params![
                    &data.official_title,
                    data.year.as_deref(),
                    &data.title_raw,
                    data.title_zh.as_deref(),
                    data.title_en.as_deref(),
                    data.title_jp.as_deref(),
                    data.season,
                    data.season_raw.as_deref(),
                    data.group_name.as_deref(),
                    data.dpi.as_deref(),
                    data.source.as_deref(),
                    data.subtitle.as_deref(),
                    data.eps_collect as i64,
                    data.offset,
                    &data.filter,
                    &data.rss_link,
                    data.poster_link.as_deref(),
                    data.poster_source_link.as_deref(),
                    data.added as i64,
                    data.rule_name.as_deref(),
                    data.save_path.as_deref(),
                    data.deleted as i64,
                    id,
                ],
            )
            .map(|changed| changed > 0)
            .map_err(|error| error.to_string())
    }
}

impl SqliteBangumiRepository {
    pub fn insert_unique(&self, data: Bangumi) -> bool {
        let Ok(connection) = self.connection.lock() else {
            return false;
        };

        let exists = connection
            .query_row(
                "SELECT 1 FROM bangumi WHERE title_raw = ?1 LIMIT 1",
                params![&data.title_raw],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
            .is_some();

        !exists && self.insert(&connection, &data).is_ok()
    }

    pub fn insert_all(&self, datas: Vec<Bangumi>) -> Result<(), String> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| "bangumi database lock poisoned".to_owned())?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;

        for data in datas {
            self.insert(&transaction, &data)?;
        }

        transaction.commit().map_err(|error| error.to_string())
    }

    pub fn replace(&self, data: Bangumi) -> bool {
        let Ok(connection) = self.connection.lock() else {
            return false;
        };

        Self::replace_with_connection(&connection, &data).unwrap_or(false)
    }

    pub fn patch(&self, id: i64, data: BangumiUpdate) -> bool {
        self.replace(Bangumi {
            id: Some(id),
            official_title: data.official_title,
            year: data.year,
            title_raw: data.title_raw,
            title_zh: data.title_zh,
            title_en: data.title_en,
            title_jp: data.title_jp,
            season: data.season,
            season_raw: data.season_raw,
            group_name: data.group_name,
            dpi: data.dpi,
            source: data.source,
            subtitle: data.subtitle,
            eps_collect: data.eps_collect,
            offset: data.offset,
            filter: data.filter,
            rss_link: data.rss_link,
            poster_link: data.poster_link,
            poster_source_link: data.poster_source_link,
            added: data.added,
            rule_name: data.rule_name,
            save_path: data.save_path,
            deleted: data.deleted,
        })
    }

    pub fn replace_all(&self, datas: Vec<Bangumi>) -> Result<(), String> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| "bangumi database lock poisoned".to_owned())?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;

        for data in datas {
            if Self::replace_with_connection(&transaction, &data)? {
                continue;
            }

            let exists = transaction
                .query_row(
                    "SELECT 1 FROM bangumi WHERE title_raw = ?1 LIMIT 1",
                    params![&data.title_raw],
                    |row| row.get::<_, i64>(0),
                )
                .optional()
                .map_err(|error| error.to_string())?
                .is_some();

            if !exists {
                self.insert(&transaction, &data)?;
            }
        }

        transaction.commit().map_err(|error| error.to_string())
    }

    pub fn set_rss(&self, title_raw: &str, rss_set: &str) -> bool {
        let Ok(connection) = self.connection.lock() else {
            return false;
        };

        connection
            .execute(
                "UPDATE bangumi SET rss_link = ?1, added = 0 WHERE title_raw = ?2",
                params![rss_set, title_raw],
            )
            .map(|changed| changed > 0)
            .unwrap_or(false)
    }

    pub fn set_poster(&self, title_raw: &str, poster_link: &str) -> bool {
        let Ok(connection) = self.connection.lock() else {
            return false;
        };

        connection
            .execute(
                "UPDATE bangumi SET poster_link = ?1 WHERE title_raw = ?2",
                params![poster_link, title_raw],
            )
            .map(|changed| changed > 0)
            .unwrap_or(false)
    }

    pub fn set_poster_links(
        &self,
        title_raw: &str,
        poster_link: Option<&str>,
        poster_source_link: Option<&str>,
    ) -> bool {
        let Ok(connection) = self.connection.lock() else {
            return false;
        };

        connection
            .execute(
                "UPDATE bangumi
                 SET poster_link = ?1, poster_source_link = ?2
                 WHERE title_raw = ?3",
                params![poster_link, poster_source_link, title_raw],
            )
            .map(|changed| changed > 0)
            .unwrap_or(false)
    }

    pub fn delete(&self, id: i64) -> bool {
        let Ok(connection) = self.connection.lock() else {
            return false;
        };

        connection
            .execute("DELETE FROM bangumi WHERE id = ?1", params![id])
            .map(|changed| changed > 0)
            .unwrap_or(false)
    }

    pub fn delete_all(&self) {
        if let Ok(connection) = self.connection.lock() {
            let _ = connection.execute("DELETE FROM bangumi", []);
        }
    }

    pub fn all(&self) -> Vec<Bangumi> {
        self.query_list(
            &format!("SELECT {BANGUMI_COLUMNS} FROM bangumi ORDER BY id"),
            [],
        )
    }

    fn query_list<P: Params>(&self, query: &str, params: P) -> Vec<Bangumi> {
        let Ok(connection) = self.connection.lock() else {
            return Vec::new();
        };

        let mut statement = match connection.prepare(query) {
            Ok(statement) => statement,
            Err(_) => return Vec::new(),
        };
        let rows = match statement.query_map(params, Self::row_to_bangumi) {
            Ok(rows) => rows,
            Err(_) => return Vec::new(),
        };

        rows.filter_map(Result::ok).collect()
    }

    pub fn write_all_json<W: Write>(&self, writer: W) -> io::Result<()> {
        let mut last_id = i64::MIN;
        let query = format!(
            "SELECT {BANGUMI_COLUMNS}
             FROM bangumi WHERE id > ?1 ORDER BY id LIMIT ?2"
        );

        write_json_array(writer, |page: &mut Vec<Bangumi>| {
            let connection = self.connection.lock().map_err(io::Error::other)?;
            let mut statement = connection
                .prepare_cached(&query)
                .map_err(io::Error::other)?;
            let rows = statement
                .query_map(params![last_id, JSON_PAGE_SIZE], Self::row_to_bangumi)
                .map_err(io::Error::other)?;

            for row in rows {
                let row = row.map_err(io::Error::other)?;
                last_id = row.id.unwrap_or(last_id);
                page.push(row);
            }

            Ok(!page.is_empty())
        })
    }

    pub fn by_id(&self, id: i64) -> Option<Bangumi> {
        let Ok(connection) = self.connection.lock() else {
            return None;
        };

        connection
            .query_row(
                &format!("SELECT {BANGUMI_COLUMNS} FROM bangumi WHERE id = ?1"),
                params![id],
                Self::row_to_bangumi,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn disable(&self, id: i64) -> Option<Bangumi> {
        if let Ok(connection) = self.connection.lock() {
            let _ = connection.execute("UPDATE bangumi SET deleted = 1 WHERE id = ?1", params![id]);
        }

        self.by_id(id)
    }

    pub fn match_poster(&self, bangumi_name: &str) -> String {
        let Ok(connection) = self.connection.lock() else {
            return String::new();
        };

        connection
            .query_row(
                "SELECT poster_link FROM bangumi
                 WHERE official_title <> '' AND instr(?1, official_title) > 0
                 ORDER BY id LIMIT 1",
                params![bangumi_name],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten()
            .unwrap_or_default()
    }

    pub fn match_poster_source(&self, bangumi_name: &str) -> String {
        let (poster, source) = self.match_posters(bangumi_name);
        source.or(poster).unwrap_or_default()
    }

    pub fn match_posters(&self, bangumi_name: &str) -> (Option<String>, Option<String>) {
        let Ok(connection) = self.connection.lock() else {
            return (None, None);
        };

        connection
            .query_row(
                "SELECT poster_source_link, poster_link FROM bangumi
                 WHERE (official_title <> '' AND instr(?1, official_title) > 0)
                    OR (title_raw <> '' AND instr(?1, title_raw) > 0)
                    OR (COALESCE(title_zh, '') <> '' AND instr(?1, title_zh) > 0)
                    OR (COALESCE(title_en, '') <> '' AND instr(?1, title_en) > 0)
                    OR (COALESCE(title_jp, '') <> '' AND instr(?1, title_jp) > 0)
                 ORDER BY id LIMIT 1",
                params![bangumi_name],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                    ))
                },
            )
            .optional()
            .ok()
            .flatten()
            .map(|(source, poster)| (poster, source))
            .unwrap_or((None, None))
    }

    pub fn match_list(&self, torrent_list: Vec<Torrent>, rss_link: &str) -> Vec<Torrent> {
        let match_index = BangumiMatchIndex::new(self.all());
        self.match_list_with_index(&match_index, torrent_list, rss_link)
    }

    pub fn match_list_with_index(
        &self,
        match_index: &BangumiMatchIndex,
        mut torrent_list: Vec<Torrent>,
        rss_link: &str,
    ) -> Vec<Torrent> {
        torrent_list.retain(|torrent| {
            if let Some(match_data) = match_index.match_torrent(&torrent.name) {
                if !match_data.rss_link.contains(rss_link) {
                    let rss_set = format!("{},{}", match_data.rss_link, rss_link);
                    self.set_rss(&match_data.title_raw, &rss_set);
                }
                false
            } else {
                true
            }
        });
        torrent_list
    }

    pub fn match_torrent(&self, torrent_name: &str) -> Option<Bangumi> {
        BangumiMatchIndex::new(self.all()).match_torrent(torrent_name)
    }

    pub fn not_complete(&self) -> Vec<Bangumi> {
        self.query_list(
            &format!(
                "SELECT {BANGUMI_COLUMNS} FROM bangumi
             WHERE eps_collect = 0 AND deleted = 0 ORDER BY id"
            ),
            [],
        )
    }

    pub fn missing_metadata(&self) -> Vec<Bangumi> {
        self.query_list(
            &format!(
                "SELECT {BANGUMI_COLUMNS} FROM bangumi
                 WHERE poster_link IS NULL OR poster_link = '' OR year IS NULL
                 ORDER BY id"
            ),
            [],
        )
    }

    pub fn not_added(&self) -> Vec<Bangumi> {
        self.query_list(
            &format!(
                "SELECT {BANGUMI_COLUMNS} FROM bangumi
             WHERE added = 0 OR rule_name IS NULL OR save_path IS NULL ORDER BY id"
            ),
            [],
        )
    }

    pub fn search_rss(&self, rss_link: &str) -> Vec<Bangumi> {
        self.query_list(
            &format!(
                "SELECT {BANGUMI_COLUMNS} FROM bangumi
             WHERE instr(?1, rss_link) > 0 ORDER BY id"
            ),
            params![rss_link],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_repository_round_trips_bangumi_rows() {
        let repository = SqliteBangumiRepository::open_in_memory().unwrap();
        let data = Bangumi {
            official_title: "示例番剧".to_owned(),
            title_raw: "Example Anime".to_owned(),
            title_zh: Some("示例".to_owned()),
            rss_link: "https://example.com/rss".to_owned(),
            ..Bangumi::default()
        };

        assert!(repository.insert_unique(data.clone()));
        assert!(!repository.insert_unique(data));

        let rows = repository.all();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].official_title, "示例番剧");
        assert_eq!(rows[0].title_zh.as_deref(), Some("示例"));
        assert_eq!(rows[0].rss_link, "https://example.com/rss");

        let id = rows[0].id.unwrap();
        assert_eq!(repository.by_id(id).unwrap().title_raw, "Example Anime");

        for id in 2..=130 {
            assert!(repository.insert_unique(Bangumi {
                id: Some(id),
                official_title: format!("番剧 {id}"),
                title_raw: format!("Anime {id}"),
                ..Bangumi::default()
            }));
        }

        let mut json = Vec::new();
        repository.write_all_json(&mut json).unwrap();
        let serialized: Vec<Bangumi> = serde_json::from_slice(&json).unwrap();
        assert_eq!(serialized, repository.all());
    }

    #[test]
    fn sqlite_repository_preserves_disabled_state() {
        let repository = SqliteBangumiRepository::open_in_memory().unwrap();
        assert!(repository.insert_unique(Bangumi::default()));

        let id = repository.all()[0].id.unwrap();
        let disabled = repository.disable(id).unwrap();

        assert!(disabled.deleted);
        assert!(repository.by_id(id).unwrap().deleted);
    }

    #[test]
    fn sqlite_repository_and_database_cover_matching_and_lifecycle() {
        let item = Bangumi {
            id: Some(1),
            official_title: "示例番剧".to_owned(),
            year: Some("2024".to_owned()),
            title_raw: "Example Anime".to_owned(),
            title_zh: Some("示例".to_owned()),
            rss_link: "old-rss".to_owned(),
            poster_link: Some("poster".to_owned()),
            poster_source_link: Some("source".to_owned()),
            rule_name: Some("rule".to_owned()),
            save_path: Some("/tmp/anime".to_owned()),
            added: true,
            ..Bangumi::default()
        };
        let repository = SqliteBangumiRepository::open_in_memory().unwrap();
        assert!(repository.insert_unique(item.clone()));

        assert!(!repository.insert_unique(item.clone()));
        assert!(repository.insert_unique(Bangumi {
            id: Some(2),
            official_title: "未完成".to_owned(),
            title_raw: "Incomplete".to_owned(),
            ..Bangumi::default()
        }));
        assert!(repository.insert_unique(Bangumi {
            id: Some(3),
            official_title: "未配置".to_owned(),
            title_raw: "Unconfigured".to_owned(),
            ..Bangumi::default()
        }));

        assert_eq!(repository.by_id(1).unwrap().official_title, "示例番剧");
        assert!(repository.by_id(99).is_none());
        assert_eq!(repository.match_poster("prefix 示例番剧 suffix"), "poster");
        assert_eq!(
            repository.match_poster_source("prefix 示例番剧 suffix"),
            "source"
        );
        assert_eq!(
            repository.match_posters("prefix 示例番剧 suffix"),
            (Some("poster".to_owned()), Some("source".to_owned()))
        );
        assert!(repository
            .match_torrent("[Group] Example Anime - 01 [1080p]")
            .is_some());
        assert_eq!(repository.missing_metadata().len(), 2);

        let unmatched = repository.match_list(
            vec![
                Torrent {
                    name: "[Group] Example Anime - 02 [1080p]".to_owned(),
                    ..Torrent::default()
                },
                Torrent {
                    name: "unrelated".to_owned(),
                    ..Torrent::default()
                },
            ],
            "new-rss",
        );
        assert_eq!(unmatched.len(), 1);
        assert_eq!(repository.search_rss("old-rss,new-rss").len(), 3);

        repository.set_rss("Example Anime", "rss-2");
        repository.set_poster("Example Anime", "poster-2");
        assert!(repository.set_poster_links("Example Anime", Some("poster-3"), None));
        assert!(!repository.set_poster_links("missing", None, None));
        assert!(repository.patch(
            2,
            BangumiUpdate {
                official_title: "更新".to_owned(),
                title_raw: "Updated".to_owned(),
                rss_link: "updated-rss".to_owned(),
                ..BangumiUpdate::default()
            },
        ));
        assert!(!repository.patch(99, BangumiUpdate::default()));
        assert!(repository.replace(Bangumi {
            id: Some(2),
            official_title: "替换".to_owned(),
            title_raw: "Replacement".to_owned(),
            ..Bangumi::default()
        }));
        assert!(!repository.replace(Bangumi {
            id: Some(99),
            ..Bangumi::default()
        }));

        assert!(!repository.not_complete().is_empty());
        assert!(!repository.not_added().is_empty());
        repository.disable(1);
        assert!(repository.by_id(1).unwrap().deleted);
        repository.delete(2);
        repository
            .replace_all(vec![Bangumi {
                id: Some(3),
                official_title: "批量".to_owned(),
                title_raw: "Batch".to_owned(),
                ..Bangumi::default()
            }])
            .unwrap();
        repository.delete_all();
        assert!(repository.all().is_empty());
    }

    #[test]
    fn sqlite_repository_supports_patch_and_extended_fields() {
        let repository = SqliteBangumiRepository::open_in_memory().unwrap();
        assert!(repository.insert_unique(Bangumi {
            id: Some(7),
            official_title: "SQLite".to_owned(),
            title_raw: "SQLite Raw".to_owned(),
            ..Bangumi::default()
        }));
        assert!(repository.patch(
            7,
            BangumiUpdate {
                official_title: "SQLite Updated".to_owned(),
                title_raw: "SQLite Raw Updated".to_owned(),
                rss_link: "rss".to_owned(),
                ..BangumiUpdate::default()
            },
        ));
        assert_eq!(
            repository.by_id(7).unwrap().official_title,
            "SQLite Updated"
        );
        repository.set_rss("SQLite Raw Updated", "rss-2");
        repository.set_poster("SQLite Raw Updated", "poster");
        assert!(repository.set_poster_links("SQLite Raw Updated", None, Some("source")));
        assert_eq!(
            repository.match_poster_source("prefix SQLite Updated"),
            "source"
        );
        repository.disable(7);
        assert!(repository.by_id(7).unwrap().deleted);
        repository.delete(7);
        assert!(repository.all().is_empty());
    }

    #[test]
    fn poster_source_matches_original_and_localized_title_aliases() {
        let repository = SqliteBangumiRepository::open_in_memory().unwrap();
        assert!(repository.insert_unique(Bangumi {
            id: Some(1),
            official_title: "黄泉的使者".to_owned(),
            title_raw: "Yomi no Tsugai".to_owned(),
            title_zh: Some("黃泉使者".to_owned()),
            title_en: Some("Yomi no Tsugai".to_owned()),
            poster_source_link: Some("https://image.tmdb.org/poster.jpg".to_owned()),
            ..Bangumi::default()
        }));

        assert_eq!(
            repository.match_poster_source("黃泉使者 S01E19"),
            "https://image.tmdb.org/poster.jpg"
        );
        assert_eq!(
            repository.match_poster_source("Yomi no Tsugai S01E19"),
            "https://image.tmdb.org/poster.jpg"
        );
    }
}
