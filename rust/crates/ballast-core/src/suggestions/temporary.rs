//! Leftovers in the temporary folders: known developer files, Cursor's
//! sandbox cache, one row for each Claude Code session, and anything big.
//! Never the folders themselves, which every program shares. On Windows the
//! catalog empties the temporary folder as a whole.

use super::{Context, found};
use crate::catalog::{Category, CleanAction, Found};
use crate::paths::{self, is_inside, join};
use crate::system::System;
use crate::temporary::{self, CURSOR_SANDBOX_CACHE, claude_folder, is_owned_by_user};

/// Known leftovers and Cursor's cache.
const FLOOR: i64 = 10 << 20;
/// Anything this big is worth a look, known or not.
const LARGE: i64 = 500 << 20;
const CLAUDE_SESSION: i64 = 100 << 20;

pub(super) struct Places<'a> {
    /// Where macOS keeps this account's "T", "C" and "X" folders.
    pub user: Option<&'a str>,
    /// Folders every account can write to.
    pub shared: &'a [&'a str],
    /// $TMPDIR.
    pub temporary: &'a str,
}

pub(super) fn source(context: &Context) -> Vec<Found> {
    let temporary = temporary::user_directory();
    let user = Some(temporary::user_root(&temporary))
        .filter(|root| context.system == System::Mac && is_inside(root, "/private/var/folders"));
    find(context, &Places { user, shared: temporary::shared_roots(context.system), temporary: &temporary }, LARGE)
}

pub(super) fn find(context: &Context, places: &Places, large: i64) -> Vec<Found> {
    if context.system == System::Windows {
        return Vec::new();
    }
    let reader = context.reader;
    let row = |name: String, path: String, row: &_| found(name, path, Category::Developer, CleanAction::Remove, row);
    let mut all = Vec::new();
    let cursor = join(places.temporary, CURSOR_SANDBOX_CACHE);
    let is_folder = |path: &str| std::fs::symlink_metadata(paths::native(path)).is_ok_and(|m| m.is_dir());
    if let Some(cache) = reader.readable(&cursor).filter(|r| r.total >= FLOOR)
        && is_folder(&cursor)
        && is_owned_by_user(&cursor)
    {
        all.push(found("Cursor sandbox cache", cursor.clone(), Category::Caches, CleanAction::Remove, &cache));
    }
    let is_listed = |path: &str| path == cursor;

    for area in ["T", "C", "X"] {
        let Some(root) = places.user.map(|user| join(user, area)) else { break };
        for item in reader.subfolders(&root).iter().filter(|r| r.total >= FLOOR) {
            let path = join(&root, &item.name);
            if is_listed(&path) {
                continue;
            }
            if let Some(label) = label(&item.name, area) {
                all.push(row(format!("{label}: {}", item.name), path, item));
            } else if area == "T" && item.total >= large && is_owned_by_user(&path) {
                all.push(row(format!("Large temporary item: {}", item.name), path, item));
            }
        }
    }

    for shared in places.shared {
        for item in reader.subfolders(shared) {
            let path = join(shared, &item.name);
            if is_listed(&path) || item.total < FLOOR || !is_owned_by_user(&path) {
                continue;
            }
            // One row for each session, so a running one isn't swept up
            // with the finished ones.
            if item.name == claude_folder() {
                for project in reader.subfolders(&path) {
                    let folder = join(&path, &project.name);
                    let project = project.name.rsplit('-').find(|p| !p.is_empty()).unwrap_or(&project.name);
                    for session in reader.subfolders(&folder).iter().filter(|s| s.total >= CLAUDE_SESSION) {
                        let name = format!("Claude Code session files ({project}): {}", session.name);
                        all.push(row(name, join(&folder, &session.name), session));
                    }
                }
                continue;
            }
            // Linux has no folder of its own for each account's builds.
            let known = label(&item.name, "T").filter(|_| context.system == System::Linux);
            if let Some(label) = known {
                all.push(row(format!("{label}: {}", item.name), path, &item));
            } else if item.total >= large {
                all.push(row(format!("Temporary folder: {}", item.name), path, &item));
            }
        }
    }
    all
}

/// What a folder in macOS's "T", "C" or "X" is, when its name says so.
pub(super) fn label(name: &str, area: &str) -> Option<&'static str> {
    let is_number = |text: &str| !text.is_empty() && text.chars().all(char::is_numeric);
    match area {
        "T" if name.strip_prefix("go-build").is_some_and(is_number) => Some("Go temporary build"),
        "T" if name.starts_with("bunx-") => Some("Bun temporary package"),
        "T" if name == "node-compile-cache" => Some("Node compilation cache"),
        "T" if name.contains("-deploy-") => Some("Temporary deployment working copy"),
        "T" if name.starts_with("instruments") && name.ends_with(".ktrace") => Some("Instruments recording"),
        "T" if name.starts_with("XcodeDistPipeline.") => Some("Xcode export staging"),
        "T" if name.contains(".ShipIt.") => Some("App update staging"),
        "T" if name.starts_with('.') && name.ends_with(".node-gyp") => Some("node-gyp download"),
        "C" if name == "clang" || name == "org.llvm.clang" => Some("Clang compilation cache"),
        "X" if name.ends_with(".code_sign_clone") => Some("App runtime clones (managed by the app)"),
        _ => None,
    }
}
