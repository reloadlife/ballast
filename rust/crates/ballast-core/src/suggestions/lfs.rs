//! Git LFS keeps every version of every big file a repository checked out.

use super::{Context, found};
use crate::catalog::{Category, CleanAction, Found, quoted};
use crate::index::DirRow;
use crate::lfs;
use crate::paths::join;

const FLOOR: i64 = 50 << 20;

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, FLOOR, lfs::is_installed)
}

pub(super) fn find(context: &Context, floor: i64, can_verify: impl Fn() -> bool) -> Vec<Found> {
    let db = &context.reader.db;
    let row = |row: &DirRow| {
        let git = db.row(row.parent?).ok()?.filter(|r| r.name == ".git")?;
        let repository = db.row(git.parent?).ok()??;
        let objects = db.child(row.id, "objects").ok()?.filter(|r| r.err == 0 && r.total >= floor)?;
        let folder = context.reader.path_of(&repository).ok()?;
        // A repository can be someone else's: its settings mustn't choose
        // what runs.
        if !lfs::is_harmless(&folder) {
            return None;
        }
        let command = format!("git -C {} {}", quoted(&folder, context.system)?, lfs::PRUNE);
        let name = format!("Git LFS cache ({})", repository.name);
        let path = join(&folder, ".git/lfs/objects");
        Some(found(name, path, Category::Developer, CleanAction::Command(command), &objects))
    };
    let rows = db.rows_named(["lfs"]).unwrap_or_default();
    // Git LFS is only asked what it can do when there's something to do.
    let mut big = rows.iter().filter(|r| r.err == 0 && r.total >= floor).peekable();
    if big.peek().is_none() || !can_verify() {
        return Vec::new();
    }
    big.filter_map(row).collect()
}
