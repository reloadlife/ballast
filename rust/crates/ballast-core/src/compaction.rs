//! Compacting SQLite databases in place (`VACUUM`). How much one would give
//! back is read from its 100-byte header, so looking never locks a database
//! in use or creates files beside it.

use std::io::Read;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::{Error, Result, format, paths, platform, walker};

/// Free space wanted on top of what VACUUM can need.
const CUSHION: i64 = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub page_size: i64,
    pub page_count: i64,
    pub free_pages: i64,
}

impl Header {
    pub fn reclaimable(&self) -> i64 {
        self.free_pages * self.page_size
    }
}

/// None for anything that isn't a plain SQLite database, encrypted ones
/// included.
pub fn read_header(path: &str) -> Option<Header> {
    let info = std::fs::symlink_metadata(paths::native(path)).ok()?;
    if !info.is_file() || info.len() < 100 {
        return None;
    }
    let mut bytes = [0u8; 100];
    std::fs::File::open(paths::native(path)).ok()?.read_exact(&mut bytes).ok()?;
    if &bytes[..16] != b"SQLite format 3\0" {
        return None;
    }
    let page_size = match u16::from_be_bytes([bytes[16], bytes[17]]) {
        1 => 65_536,
        size => i64::from(size),
    };
    if page_size < 512 || page_size.count_ones() != 1 {
        return None;
    }
    let number = |at: usize| i64::from(u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]));
    let in_file = info.len() as i64 / page_size;
    let page_count = Some(number(28)).filter(|c| *c > 0).unwrap_or(in_file);
    let free_pages = number(36);
    // More free pages than pages: not a header to believe.
    (free_pages <= page_count.max(in_file)).then_some(Header { page_size, page_count, free_pages })
}

/// Allocated size of a database with the files beside it.
pub fn allocated(path: &str) -> i64 {
    ["", "-wal", "-shm"]
        .iter()
        .map(|end| format!("{path}{end}"))
        .filter(|p| paths::exists(p))
        .filter_map(|p| walker::measure(&p))
        .sum()
}

/// Rewrites the database without its free pages. Returns the bytes given
/// back.
pub fn vacuum(path: &str) -> Result<i64> {
    if read_header(path).is_none() {
        return Err(Error::other("This file isn't a standard unencrypted SQLite database."));
    }
    let before = allocated(path);
    // SQLite's own figure: up to twice the database, for the copy and the
    // journal.
    let needed = before * 2 + CUSHION;
    if platform::capacity(paths::parent(path).unwrap_or(path)).is_some_and(|c| c.free < needed) {
        return Err(Error::other(format!(
            "Not enough free disk space to compact this database safely (needs about {} free temporarily).",
            format::bytes(needed)
        )));
    }
    let failed = |e: rusqlite::Error| Error::other(format!("Couldn't compact database: {e}"));
    let db = Connection::open_with_flags(
        paths::native(path),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| Error::other(format!("Couldn't open database: {e}")))?;
    db.busy_timeout(Duration::from_secs(5)).map_err(failed)?;
    // Fails while something else has it open; VACUUM then says so itself.
    let _ = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    db.execute_batch("VACUUM").map_err(failed)?;
    drop(db);
    Ok((before - allocated(path)).max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_back_the_free_pages_and_keeps_the_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = paths::from_native(&dir.path().join("x.db")).unwrap();
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE t(a); INSERT INTO t WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<2000) \
             SELECT randomblob(2000) FROM n; DELETE FROM t WHERE rowid > 10;",
        )
        .unwrap();
        drop(db);
        assert!(read_header(&path).unwrap().reclaimable() > 3_000_000);
        assert!(vacuum(&path).unwrap() > 3_000_000);
        assert_eq!(read_header(&path).unwrap().free_pages, 0);
        let rows: i64 = Connection::open(&path).unwrap().query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 10);
        std::fs::write(&path, vec![b'x'; 200]).unwrap();
        assert!(read_header(&path).is_none() && vacuum(&path).is_err());
    }
}
