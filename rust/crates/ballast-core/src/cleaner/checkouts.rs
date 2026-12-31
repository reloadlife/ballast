//! Git worktrees inside a folder about to go. A linked worktree marks itself
//! with a `.git` *file*, and must go through Git, or its repository keeps a
//! registration for a checkout that no longer exists.

use std::path::PathBuf;

use crate::paths::{self, join};

/// A checkout inside `path` that its repository still knows.
pub fn linked_worktree(path: &str) -> Option<String> {
    if paths::exists(&join(path, ".git")) { None } else { find(path, true) }
}

/// A checkout, `path` itself included, whose repository record is gone or on
/// a drive that isn't connected: Git can't check it for uncommitted work.
pub fn orphaned_checkout(path: &str) -> Option<String> {
    if marker(path) == Some(false) { Some(paths::name(path).to_owned()) } else { find(path, false) }
}

/// None: no `.git` file here. Otherwise whether what it points to exists.
fn marker(folder: &str) -> Option<bool> {
    let file = join(folder, ".git");
    if !std::fs::symlink_metadata(paths::native(&file)).ok()?.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(paths::native(&file)).unwrap_or_default();
    let Some(target) = text.lines().next().and_then(|l| l.strip_prefix("gitdir:")) else { return Some(true) };
    let target = paths::normalize_separators(target.trim());
    let is_absolute = std::path::Path::new(target.as_ref()).is_absolute();
    Some(paths::exists(&if is_absolute { target.into_owned() } else { join(folder, &target) }))
}

fn find(path: &str, live: bool) -> Option<String> {
    let folders = |path: &str, limit: usize| {
        let mut names = paths::names_in(path);
        names.retain(|n| !n.starts_with('.'));
        names.truncate(limit);
        names
    };
    folders(path, 500).into_iter().find_map(|child| {
        let folder = join(path, &child);
        if marker(&folder) == Some(live) {
            return Some(child);
        }
        let inside = folders(&folder, 50).into_iter().find(|g| marker(&join(&folder, g)) == Some(live));
        inside.map(|grandchild| format!("{child}/{grandchild}"))
    })
}

/// What package managers clone for themselves, below build output: the build
/// gets it again, and nobody works there.
const FETCHED: [&str; 6] = [
    ".build/checkouts",
    ".build/repositories",
    ".build/index-build/checkouts",
    ".build/index-build/repositories",
    ".terraform/modules",
    "_deps",
];

/// Entries a look for repositories reads before it gives up.
pub(crate) const MOST_ENTRIES: usize = 300_000;

/// The first repository, checkout or the like found in `folder`, itself
/// included. Only names are read, up to `left` of them; `fetched` leaves out
/// what package managers cloned. The outer None when that isn't enough to
/// tell.
pub(crate) fn repository_in(folder: &str, fetched: bool, left: &mut usize) -> Option<Option<PathBuf>> {
    let mut folders = vec![paths::native(folder)];
    while let Some(folder) = folders.pop() {
        if fetched && FETCHED.iter().any(|f| folder.ends_with(f)) {
            continue;
        }
        // What makes a folder a repository without a work tree.
        let mut bare = 0;
        for entry in std::fs::read_dir(&folder).ok()? {
            let entry = entry.ok()?;
            *left = left.checked_sub(1)?;
            let name = entry.file_name();
            if [".git", ".hg", ".svn", ".jj"].iter().any(|h| name.eq_ignore_ascii_case(h)) {
                return Some(Some(folder));
            }
            bare += usize::from(["HEAD", "objects", "refs"].iter().any(|part| name == *part));
            // Links aren't followed: what they lead to stays.
            if entry.file_type().ok()?.is_dir() {
                folders.push(entry.path());
            }
        }
        if bare == 3 {
            return Some(Some(folder));
        }
    }
    Some(None)
}
