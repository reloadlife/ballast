//! Git worktrees inside a folder about to go. A linked worktree marks itself
//! with a `.git` *file*, and must go through Git, or its repository keeps a
//! registration for a checkout that no longer exists.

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
