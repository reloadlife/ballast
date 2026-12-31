//! The on-disk folder index: one row per folder, with totals that already
//! include everything below, plus one row per large file. Schema and pragmas
//! are the Swift app's (`IndexDB.swift`); either can open the other's.

use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params, params_from_iter};

use crate::files::WalkFile;
use crate::walker::WalkNode;
use crate::{Error, Result, paths};

/// Bumped whenever the table layout changes; older indexes get rebuilt,
/// except those in `COMPATIBLE_SCHEMAS`.
pub const SCHEMA_VERSION: &str = "3";
/// Version 2 has no large-files table; opening it for writing adds one.
pub const COMPATIBLE_SCHEMAS: [&str; 2] = ["2", SCHEMA_VERSION];
/// Set by a full scan to the threshold its large-file list used.
pub const LARGE_FILES_KEY: &str = "largeFiles";

/// The write-ahead log is cut back to this after a checkpoint.
const WAL_SIZE_LIMIT: i64 = 16 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DirRow {
    pub id: i64,
    pub parent: Option<i64>,
    pub name: String,
    pub own: i64,
    pub own_files: i64,
    pub total: i64,
    pub files: i64,
    pub err: i32,
    /// Unix seconds of the newest modification anywhere inside.
    pub newest: i64,
}

/// A row and the index path it was reached by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub row: DirRow,
    pub path: String,
}

/// A large file's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub id: i64,
    pub dir: i64,
    pub file: WalkFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Never takes a write lock, never checkpoints.
    Read,
    /// An index opened to update it: brings older layouts up to date.
    Write,
    /// Fresh file for a full scan: no journal, indexes added at the end.
    Build,
    /// Any other database kept beside the index: WAL, its owner's tables.
    Store,
}

pub struct IndexDb {
    conn: Connection,
}

const FILES_TABLE: &str = "CREATE TABLE IF NOT EXISTS files(
    id INTEGER PRIMARY KEY, dir INTEGER NOT NULL, name TEXT NOT NULL,
    bytes INTEGER NOT NULL, size INTEGER NOT NULL, modified INTEGER NOT NULL, inode INTEGER NOT NULL);";
const FILES_INDEXES: &str = "CREATE INDEX IF NOT EXISTS files_dir ON files(dir);
    CREATE INDEX IF NOT EXISTS files_bytes ON files(bytes);";
/// Lookups by exact folder name (.git, node_modules…).
const NAME_INDEX: &str = "CREATE INDEX IF NOT EXISTS dirs_name ON dirs(name);";

const COLUMNS: &str = "id, parent, name, own, own_files, total, files, err, newest";
const FILE_COLUMNS: &str = "id, dir, name, bytes, size, modified, inode";

fn dir_row(row: &Row) -> rusqlite::Result<DirRow> {
    Ok(DirRow {
        id: row.get(0)?,
        parent: row.get(1)?,
        name: row.get(2)?,
        own: row.get(3)?,
        own_files: row.get(4)?,
        total: row.get(5)?,
        files: row.get(6)?,
        err: row.get(7)?,
        newest: row.get(8)?,
    })
}

fn file_row(row: &Row) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        id: row.get(0)?,
        dir: row.get(1)?,
        file: WalkFile {
            name: row.get(2)?,
            bytes: row.get(3)?,
            size: row.get(4)?,
            modified: row.get(5)?,
            inode: row.get::<_, i64>(6)? as u64,
        },
    })
}

impl IndexDb {
    pub fn open(path: &str, mode: Mode) -> Result<Self> {
        let flags = match mode {
            Mode::Read => OpenFlags::SQLITE_OPEN_READ_ONLY,
            _ => OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        };
        let conn = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        conn.set_prepared_statement_cache_capacity(64);
        let db = Self { conn };
        // Sorts stay in memory: cleaning the temporary folder must never
        // pull a file out from under a query.
        match mode {
            Mode::Build => {
                db.exec(
                    "PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=MEMORY;
                    CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                    CREATE TABLE dirs(
                        id INTEGER PRIMARY KEY, parent INTEGER, name TEXT NOT NULL,
                        own INTEGER NOT NULL, own_files INTEGER NOT NULL,
                        total INTEGER NOT NULL, files INTEGER NOT NULL, err INTEGER NOT NULL,
                        newest INTEGER NOT NULL);",
                )?;
                db.exec(FILES_TABLE)?;
            }
            Mode::Write => {
                db.wal()?;
                db.exec(FILES_TABLE)?;
                db.exec(FILES_INDEXES)?;
                if db.table_exists("dirs")? {
                    db.exec(NAME_INDEX)?;
                }
            }
            Mode::Store => db.wal()?,
            Mode::Read => db.exec("PRAGMA query_only=1; PRAGMA temp_store=MEMORY;")?,
        }
        Ok(db)
    }

    fn wal(&self) -> Result<()> {
        self.exec(&format!(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY; \
             PRAGMA journal_size_limit={WAL_SIZE_LIMIT};"
        ))
    }

    /// For tables beside the index's own.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn exec(&self, sql: &str) -> Result<()> {
        Ok(self.conn.execute_batch(sql)?)
    }

    pub fn close(self) -> Result<()> {
        self.conn.close().map_err(|(_, e)| e.into())
    }

    pub fn table_exists(&self, name: &str) -> Result<bool> {
        Ok(self.conn.table_exists(None, name)?)
    }

    pub fn create_indexes(&self) -> Result<()> {
        self.exec(
            "CREATE INDEX dirs_parent ON dirs(parent, name);
            CREATE INDEX dirs_total ON dirs(total);
            CREATE INDEX dirs_err ON dirs(err) WHERE err != 0;",
        )?;
        self.exec(NAME_INDEX)?;
        self.exec(FILES_INDEXES)
    }

    pub fn transaction<T>(&self, body: impl FnOnce() -> Result<T>) -> Result<T> {
        self.exec("BEGIN IMMEDIATE")?;
        match body().and_then(|value| self.exec("COMMIT").map(|()| value)) {
            Ok(value) => Ok(value),
            Err(error) => {
                let _ = self.exec("ROLLBACK");
                Err(error)
            }
        }
    }

    fn run(&self, sql: &str, values: impl rusqlite::Params) -> Result<()> {
        self.conn.prepare_cached(sql)?.execute(values)?;
        Ok(())
    }

    fn rows(&self, sql: &str, values: impl rusqlite::Params) -> Result<Vec<DirRow>> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map(values, dir_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn row_where(&self, condition: &str, values: impl rusqlite::Params) -> Result<Option<DirRow>> {
        let mut statement = self.conn.prepare_cached(&format!("SELECT {COLUMNS} FROM dirs WHERE {condition}"))?;
        Ok(statement.query_row(values, dir_row).optional()?)
    }

    // MARK: Folders

    /// Writes a folder and its large files. `fresh` skips clearing the
    /// folder's old file rows: a full scan's new index has none.
    pub fn upsert(&self, id: i64, parent: Option<i64>, name: &str, node: &WalkNode, fresh: bool) -> Result<()> {
        self.run(
            &format!("INSERT OR REPLACE INTO dirs({COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"),
            params![id, parent, name, node.own, node.own_files, node.total, node.files, node.err, node.newest],
        )?;
        if fresh { self.insert_files(id, &node.large) } else { self.replace_files(id, &node.large) }
    }

    pub fn row(&self, id: i64) -> Result<Option<DirRow>> {
        self.row_where("id = ?", [id])
    }
    pub fn root(&self) -> Result<Option<DirRow>> {
        self.row_where("parent IS NULL LIMIT 1", [])
    }
    pub fn child(&self, parent: i64, name: &str) -> Result<Option<DirRow>> {
        self.row_where("parent = ? AND name = ?", params![parent, name])
    }

    /// Biggest first.
    pub fn children(&self, id: i64) -> Result<Vec<DirRow>> {
        self.rows(&format!("SELECT {COLUMNS} FROM dirs WHERE parent = ? ORDER BY total DESC"), [id])
    }

    /// Every folder at least `bytes` big. Totals only grow toward the root,
    /// so the result always holds each row's full chain of parents.
    pub fn rows_at_least(&self, bytes: i64) -> Result<Vec<DirRow>> {
        self.rows(&format!("SELECT {COLUMNS} FROM dirs WHERE total >= ?"), [bytes])
    }

    /// Every folder with one of these exact names.
    pub fn rows_named<S: AsRef<str>>(&self, names: impl IntoIterator<Item = S>) -> Result<Vec<DirRow>> {
        let mut names: Vec<String> = names.into_iter().map(|n| n.as_ref().to_owned()).collect();
        if names.is_empty() {
            return Ok(Vec::new());
        }
        names.sort();
        let marks = vec!["?"; names.len()].join(", ");
        self.rows(&format!("SELECT {COLUMNS} FROM dirs WHERE name IN ({marks})"), params_from_iter(names))
    }

    /// Folders whose name contains `text`, biggest first. `+total` keeps
    /// SQLite off the size index, which would read the whole table in random
    /// order when matches are rare.
    pub fn search(&self, text: &str, limit: usize) -> Result<Vec<DirRow>> {
        let Some(pattern) = search_pattern(text) else { return Ok(Vec::new()) };
        self.rows(
            &format!(
                "SELECT {COLUMNS} FROM dirs WHERE parent IS NOT NULL AND name LIKE ? ESCAPE '\\' \
                 ORDER BY +total DESC LIMIT ?"
            ),
            params![pattern, i64::try_from(limit).unwrap_or(i64::MAX)],
        )
    }

    pub fn unreadable(&self) -> Result<Vec<DirRow>> {
        self.rows(&format!("SELECT {COLUMNS} FROM dirs WHERE err != 0"), [])
    }

    pub fn max_id(&self) -> Result<i64> {
        Ok(self.conn.prepare_cached("SELECT COALESCE(MAX(id), 0) FROM dirs")?.query_row([], |r| r.get(0))?)
    }

    pub fn set_sizes(&self, id: i64, own: i64, own_files: i64, total: i64, files: i64, newest: i64) -> Result<()> {
        self.run(
            "UPDATE dirs SET own = ?, own_files = ?, total = ?, files = ?, newest = ?, err = 0 WHERE id = ?",
            [own, own_files, total, files, newest, id],
        )
    }

    pub fn set_name(&self, id: i64, name: &str) -> Result<()> {
        self.run("UPDATE dirs SET name = ? WHERE id = ?", params![name, id])
    }

    pub fn set_error(&self, id: i64, err: i32) -> Result<()> {
        self.run("UPDATE dirs SET err = ? WHERE id = ?", params![err, id])
    }

    pub fn delete_descendants(&self, id: i64) -> Result<()> {
        // The files first: they're found through the folders.
        for table in ["files WHERE dir", "dirs WHERE id"] {
            self.run(
                &format!(
                    "WITH RECURSIVE sub(id) AS (
                        SELECT id FROM dirs WHERE parent = ?
                        UNION ALL SELECT d.id FROM dirs d JOIN sub ON d.parent = sub.id)
                    DELETE FROM {table} IN (SELECT id FROM sub)"
                ),
                [id],
            )?;
        }
        Ok(())
    }

    pub fn delete_subtree(&self, id: i64) -> Result<()> {
        self.delete_descendants(id)?;
        self.run("DELETE FROM files WHERE dir = ?", [id])?;
        self.run("DELETE FROM dirs WHERE id = ?", [id])
    }

    /// Adds a size change to `start` and every folder above it, and raises
    /// their newest-modification time to at least `newest`. Folders that
    /// stay as they are aren't written.
    pub fn propagate(&self, start: Option<i64>, bytes: i64, files: i64, newest: i64) -> Result<()> {
        let Some(start) = start else { return Ok(()) };
        self.run(
            "WITH RECURSIVE up(id) AS (
                SELECT ?1 UNION ALL SELECT d.parent FROM dirs d JOIN up ON d.id = up.id WHERE d.parent IS NOT NULL)
            UPDATE dirs SET total = total + ?2, files = files + ?3, newest = MAX(newest, ?4)
            WHERE id IN (SELECT id FROM up) AND (?2 != 0 OR ?3 != 0 OR newest < ?4)",
            [start, bytes, files, newest],
        )
    }

    // MARK: Large files

    fn insert_files(&self, dir: i64, files: &[WalkFile]) -> Result<()> {
        for f in files {
            self.run(
                "INSERT INTO files(dir, name, bytes, size, modified, inode) VALUES (?, ?, ?, ?, ?, ?)",
                params![dir, f.name, f.bytes, f.size, f.modified, f.inode as i64],
            )?;
        }
        Ok(())
    }

    pub fn replace_files(&self, dir: i64, files: &[WalkFile]) -> Result<()> {
        self.run("DELETE FROM files WHERE dir = ?", [dir])?;
        self.insert_files(dir, files)
    }

    fn file_rows(&self, sql: &str, values: impl rusqlite::Params) -> Result<Vec<FileRow>> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map(values, file_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Largest first. Fails on an index without the table.
    pub fn large_files(&self, limit: usize) -> Result<Vec<FileRow>> {
        self.file_rows(
            &format!("SELECT {FILE_COLUMNS} FROM files ORDER BY bytes DESC LIMIT ?"),
            [i64::try_from(limit).unwrap_or(i64::MAX)],
        )
    }

    pub fn large_files_in(&self, dir: i64) -> Result<Vec<FileRow>> {
        self.file_rows(&format!("SELECT {FILE_COLUMNS} FROM files WHERE dir = ? ORDER BY bytes DESC"), [dir])
    }

    // MARK: Paths

    /// Rows from the root down to `id`.
    pub fn chain(&self, id: i64) -> Result<Vec<DirRow>> {
        let mut chain = Vec::new();
        let mut current = Some(id);
        while let Some(row) = current.map(|id| self.row(id)).transpose()?.flatten() {
            current = row.parent;
            chain.push(row);
        }
        chain.reverse();
        Ok(chain)
    }

    pub fn path(&self, id: i64) -> Result<String> {
        let chain = self.chain(id)?;
        let mut names = chain.iter().map(|r| r.name.as_str());
        let root = names.next().unwrap_or_default().to_owned();
        Ok(names.fold(root, |path, name| paths::join(&path, name)))
    }

    /// Follows `path` down from the root as far as the index knows it. The
    /// last element is the deepest indexed folder on that path.
    pub fn locate(&self, path: &str) -> Result<Vec<Located>> {
        let Some(root) = self.root()? else { return Ok(Vec::new()) };
        let base = root.name.clone();
        let inside = paths::is_inside(path, &base);
        let mut found = vec![Located { path: base.clone(), row: root }];
        if inside {
            for part in path[base.len()..].split('/').filter(|p| !p.is_empty()) {
                let last = found.last().expect("starts with the root");
                let Some(row) = self.child(last.row.id, part)? else { break };
                let path = paths::join(&last.path, part);
                found.push(Located { row, path });
            }
        }
        Ok(found)
    }

    /// The folder at exactly `path`, if it's indexed.
    pub fn find(&self, path: &str) -> Result<Option<DirRow>> {
        Ok(self.locate(path)?.pop().filter(|l| l.path == path).map(|l| l.row))
    }

    // MARK: Meta

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        let mut statement = self.conn.prepare_cached("SELECT value FROM meta WHERE key = ?")?;
        Ok(statement.query_row([key], |r| r.get(0)).optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.run("INSERT OR REPLACE INTO meta(key, value) VALUES (?, ?)", [key, value])
    }
}

/// A `LIKE` pattern for "contains", where `%` and `_` in what someone typed
/// are literal. None for an empty query.
pub fn search_pattern(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut pattern = String::from("%");
    for c in text.chars() {
        if matches!(c, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    Some(pattern)
}

/// Opens an index to read it; the error says what to do when there's none.
pub fn open_existing(path: &str) -> Result<IndexDb> {
    if !std::path::Path::new(path).exists() {
        return Err(Error::other("The disk hasn't been scanned yet. Run `ballast scan` first."));
    }
    IndexDb::open(path, Mode::Read)
}

/// Paths of many rows. They share ancestors, so each is looked up once.
pub struct Ancestors<'a> {
    db: &'a IndexDb,
    rows: rustc_hash::FxHashMap<i64, DirRow>,
    paths: rustc_hash::FxHashMap<i64, String>,
}

impl<'a> Ancestors<'a> {
    pub fn new(db: &'a IndexDb) -> Self {
        Self { db, rows: Default::default(), paths: Default::default() }
    }

    pub fn row(&mut self, id: i64) -> Result<DirRow> {
        if let Some(row) = self.rows.get(&id) {
            return Ok(row.clone());
        }
        let row = self.db.row(id)?.ok_or_else(|| Error::other(format!("the index has no folder {id}")))?;
        self.rows.insert(id, row.clone());
        Ok(row)
    }

    /// The row's index path. Only folders above it are remembered.
    pub fn path(&mut self, row: &DirRow) -> Result<String> {
        let Some(parent) = row.parent else { return Ok(row.name.clone()) };
        if !self.paths.contains_key(&parent) {
            let above = self.row(parent)?;
            let path = self.path(&above)?;
            self.paths.insert(parent, path);
        }
        Ok(paths::join(&self.paths[&parent], &row.name))
    }
}
