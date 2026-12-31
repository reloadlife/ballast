//! Questions about an index.

use std::ffi::c_char;
use std::sync::Mutex;

use ballast_core::index::{self, DirRow, FileRow};
use ballast_core::reader::{Folder, Reader};
use ballast_core::suggestions::{self, Context};
use ballast_core::system::System;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::boundary::{Answer, bad_argument, call, give, json as parse, put, text};
use crate::rules::Facts;

/// What can be asked, as `{"ask": "search", "text": "node", "limit": 200}`.
/// Paths are display paths, except where noted.
#[derive(Deserialize)]
#[serde(tag = "ask", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Question {
    /// `{"value"}`: a string or null.
    Meta { key: String },
    /// `{"root", "top", "home", "homeChildren", "lockedByPermissions",
    /// "lockedByPrivacy", "scannedAt"}`, or null for an empty index.
    Overview,
    /// `{"trail", "children", "files"}`: the folders from the root to `id`,
    /// what's in it, and its big files, null until a full scan listed them.
    Folder { id: i64 },
    /// `{"row", "isExact"}` or null: the deepest folder known on an index
    /// path, and whether that's the path itself.
    Locate { path: String },
    /// Folders that couldn't be read.
    Locked { permissions_only: bool },
    /// `[{"path", "row"}]`, biggest first; null until a full scan.
    LargeFiles,
    /// `[{"path", "row"}]`, biggest first.
    Search { text: String, limit: usize },
    /// `[{"path", "row"}]`: every folder of at least `floor` bytes.
    BigFolders { floor: i64 },
    /// `[{"path", "row"}]`: where space concentrates.
    Hotspots { limit: usize, floor: i64 },
    /// `[{"path", "kind", "bytes", "projectNewest"}]`: every build folder.
    Artifacts,
    /// Everything worth listing, without verdicts. `live_tools` also asks
    /// Docker and Ollama.
    Suggestions { stale_months: i64, live_tools: bool, facts: Facts },
}

pub struct BallastReader(Mutex<Reader>);

fn row(row: &DirRow) -> Value {
    json!({
        "id": row.id, "parent": row.parent, "name": row.name, "own": row.own, "ownFiles": row.own_files,
        "total": row.total, "files": row.files, "err": row.err, "newest": row.newest,
    })
}

fn rows(list: &[DirRow]) -> Vec<Value> {
    list.iter().map(row).collect()
}

fn folders<'a>(list: impl IntoIterator<Item = &'a Folder>) -> Value {
    list.into_iter().map(|f| json!({"path": f.path, "row": row(&f.row)})).collect()
}

fn file(file: &FileRow) -> Value {
    json!({"id": file.id, "dir": file.dir, "file": file.file})
}

fn answer(reader: &Reader, question: Question) -> Answer<Value> {
    let db = &reader.db;
    Ok(match question {
        Question::Meta { key } => json!({"value": db.meta(&key)?}),
        Question::Overview => {
            if db.root()?.is_none() {
                return Ok(Value::Null);
            }
            let found = reader.overview()?;
            json!({
                "root": row(&found.root), "top": rows(&found.top), "home": found.home.as_ref().map(row),
                "homeChildren": rows(&found.home_children), "lockedByPermissions": found.locked_by_permissions,
                "lockedByPrivacy": found.locked_by_privacy,
                "scannedAt": db.meta("scannedAt")?.and_then(|t| t.parse::<f64>().ok()),
            })
        }
        Question::Folder { id } => {
            let files = reader.has_large_files().then(|| db.large_files_in(id)).transpose()?;
            json!({
                "trail": rows(&db.chain(id)?), "children": rows(&db.children(id)?),
                "files": files.map(|f| f.iter().map(file).collect::<Vec<_>>()),
            })
        }
        Question::Locate { path } => match db.locate(&path)?.pop() {
            Some(found) => json!({"row": row(&found.row), "isExact": found.path == path}),
            None => Value::Null,
        },
        Question::Locked { permissions_only } => json!(reader.locked(permissions_only)?),
        Question::LargeFiles => match reader.large_files(usize::MAX)? {
            Some(files) => files.iter().map(|f| json!({"path": f.path, "row": file(&f.row)})).collect(),
            None => Value::Null,
        },
        Question::Search { text, limit } => folders(&reader.search(&text, limit)?),
        Question::BigFolders { floor } => folders(reader.folders_from(floor)?.iter()),
        Question::Hotspots { limit, floor } => folders(&reader.hotspots(limit, floor)?),
        Question::Artifacts => reader
            .artifacts()?
            .iter()
            .map(|a| json!({"path": a.path, "kind": a.kind, "bytes": a.bytes, "projectNewest": a.project_newest}))
            .collect(),
        Question::Suggestions { stale_months, live_tools, facts } => {
            let rules = facts.rules();
            let context = Context { reader, home: &rules.home, system: System::CURRENT, live_tools };
            json!(suggestions::all(&context, stale_months, &rules)?)
        }
    })
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_reader_open(
    index: *const c_char,
    is_startup: bool,
    reader: *mut *mut BallastReader,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        call(error, || {
            if reader.is_null() {
                return Err(bad_argument("reader is missing"));
            }
            let opened = Reader::new(index::open_existing(text(index, "index")?)?, is_startup);
            put(reader, Box::into_raw(Box::new(BallastReader(Mutex::new(opened)))));
            Ok(())
        })
    }
}

/// # Safety
/// `reader` is NULL or from `ballast_reader_open`, and isn't used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_reader_close(reader: *mut BallastReader) {
    if !reader.is_null() {
        // SAFETY: made by `Box::into_raw`.
        drop(unsafe { Box::from_raw(reader) });
    }
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_reader_ask(
    reader: *const BallastReader,
    question: *const c_char,
    answered: *mut *mut c_char,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        call(error, || {
            let reader = reader.as_ref().ok_or_else(|| bad_argument("reader is missing"))?;
            if answered.is_null() {
                return Err(bad_argument("answer is missing"));
            }
            let question = parse(question, "question")?;
            // A panic in an earlier question leaves the reader as it was:
            // it only reads.
            let reader = reader.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            put(answered, give(answer(&reader, question)?.to_string()));
            Ok(())
        })
    }
}
