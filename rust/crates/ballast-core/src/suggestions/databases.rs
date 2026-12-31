//! SQLite databases with a lot of free space inside, to compact in place:
//! known ones first, then any big one in the index. How much one would give
//! back is in its first 100 bytes.

use std::collections::HashSet;

use super::Context;
use crate::catalog::{Category, CleanAction, Found, Target};
use crate::compaction;
use crate::index::Ancestors;
use crate::knowledge::Knowledge;
use crate::paths::{self, is_inside, join};
use crate::safety::library_bundle;
use crate::system::System;
use crate::walker;

const FLOOR: i64 = 50 << 20;
/// Less of the file than this isn't worth rewriting it for.
const SHARE: f64 = 0.15;
const EXTENSIONS: [&str; 4] = ["sqlite", "sqlite3", "db", "vscdb"];

pub(super) struct Database {
    pub name: String,
    pub path: String,
    /// Apps that have it open while they run.
    pub owners: Vec<String>,
    /// Found by looking, so nobody vouches for it.
    pub needs_review: bool,
}

pub(super) fn source(context: &Context) -> Vec<Found> {
    let mut list = known(context);
    list.extend(discovered(context, &list));
    list.iter().filter_map(|d| measure(d, FLOOR)).collect()
}

fn known(context: &Context) -> Vec<Database> {
    let editors = match context.system {
        System::Mac => "Library/Application Support",
        System::Linux => ".config",
        System::Windows => "AppData/Roaming",
    };
    let is_mac = context.system == System::Mac;
    let state = |app: &str| format!("{editors}/{app}/User/globalStorage/state.vscdb");
    let rows: [(&str, String, &[&str]); 6] = [
        ("Codex history", ".codex/thread_history_1.sqlite".into(), &["com.openai.codex", "Codex"]),
        ("OpenCode", ".local/share/opencode/opencode.db".into(), &["ai.opencode.desktop", "opencode"]),
        ("T3 Code", ".t3/userdata/statev2.sqlite".into(), &["com.t3code.app", "t3code", "T3 Code"]),
        ("Cursor state", state("Cursor"), if is_mac { &["com.todesktop.230313mzl4w4u92"] } else { &["cursor"] }),
        (
            "VS Code state",
            state("Code"),
            if is_mac { &["com.microsoft.VSCode"] } else { &["Visual Studio Code", "code"] },
        ),
        (
            "VS Code Insiders state",
            state("Code - Insiders"),
            if is_mac { &["com.microsoft.VSCodeInsiders"] } else { &["Code - Insiders", "code-insiders"] },
        ),
    ];
    rows.into_iter()
        .map(|(name, path, owners)| Database {
            name: format!("Compact {name} database"),
            path: context.at(&path),
            owners: owners.iter().map(|o| (*o).to_owned()).collect(),
            needs_review: false,
        })
        .collect()
}

/// Big databases anywhere in the home folder that belong to an app.
fn discovered(context: &Context, known: &[Database]) -> Vec<Database> {
    let reader = context.reader;
    if !reader.has_large_files() {
        return Vec::new();
    }
    let mut seen: HashSet<String> = known.iter().map(|d| d.path.clone()).collect();
    let mut tree = Ancestors::new(&reader.db);
    let mut all = Vec::new();
    for row in reader.db.large_files(usize::MAX).unwrap_or_default() {
        if row.file.bytes < FLOOR || !EXTENSIONS.contains(&paths::extension(&row.file.name).as_str()) {
            continue;
        }
        let Some(folder) = tree.row(row.dir).and_then(|r| tree.path(&r)).ok().map(|p| reader.display(&p)) else {
            continue;
        };
        let path = join(&folder, &row.file.name);
        if is_eligible(&path, context.home, context.system) && seen.insert(path.clone()) {
            all.push(Database {
                name: format!("Compact {} ({})", row.file.name, paths::name(&folder)),
                owners: owners(&path, context.home, context.system),
                path,
                needs_review: true,
            });
        }
    }
    all
}

/// From the home folder: databases the system, a sync client or Ballast
/// itself manages.
fn managed(system: System) -> &'static [&'static str] {
    match system {
        System::Mac => &[
            "Library/Mail/",
            "Library/Messages/",
            "Library/Metadata/",
            "Library/Biome/",
            "Library/Keychains/",
            "Library/Safari/",
            "Library/Photos/",
            "Library/Calendars/",
            "Library/Accounts/",
            "Library/Daemon Containers/",
            "Library/Application Support/Ballast/",
            "Library/Application Support/CloudDocs/",
            "Library/Application Support/FileProvider/",
            "Library/Application Support/MobileSync/",
            "Library/Group Containers/group.com.apple.",
            "Library/Containers/com.apple.",
            ".Trash/",
        ],
        System::Linux => &[
            ".local/share/ballast/",
            ".local/share/Trash/",
            ".local/share/keyrings/",
            ".local/share/evolution/",
            ".local/share/gnome-shell/",
            ".local/share/akonadi/",
            ".cache/tracker3/",
            ".cache/localsearch3/",
            ".gnupg/",
            ".pki/",
        ],
        System::Windows => &[
            "AppData/Local/Ballast/",
            "AppData/Local/Microsoft/",
            "AppData/Local/Packages/",
            "AppData/Local/ConnectedDevicesPlatform/",
            "AppData/Roaming/Microsoft/",
            "AppData/Roaming/Apple Computer/",
        ],
    }
}

pub(super) fn is_eligible(path: &str, home: &str, system: System) -> bool {
    let Some(relative) = path.strip_prefix(home).and_then(|p| p.strip_prefix('/')) else { return false };
    EXTENSIONS.contains(&paths::extension(path).as_str())
        && library_bundle(path).is_none()
        && !managed(system).iter().any(|m| relative.starts_with(m))
        && !relative.split('/').any(|p| p == ".git")
        && !is_inside(path, paths::support_dir())
        && !Knowledge::of(system).lookup(path, home).is_some_and(|known| known.entry.never_touch)
}

/// Who probably has it open, so they're asked to quit first.
pub(super) fn owners(path: &str, home: &str, system: System) -> Vec<String> {
    let known = Knowledge::of(system).lookup(path, home).map(|known| known.owner_keys(path)).unwrap_or_default();
    if !known.is_empty() {
        return known;
    }
    let parts: Vec<&str> = path.strip_prefix(home).unwrap_or("").split('/').filter(|p| !p.is_empty()).collect();
    let owner = match (system, parts.as_slice()) {
        (System::Mac, ["Library", "Application Support" | "Containers" | "Group Containers", owner, ..]) => owner,
        (System::Linux, [".config" | ".cache", owner, ..] | [".local", "share" | "state", owner, ..]) => owner,
        (System::Linux, [".var", "app", owner, ..] | ["snap", owner, ..]) => owner,
        (System::Windows, ["AppData", _, owner, ..]) => owner,
        (_, [first, ..]) if first.starts_with('.') && first.len() > 2 => &first[1..],
        _ => return Vec::new(),
    };
    vec![owner.to_owned()]
}

pub(super) fn measure(database: &Database, floor: i64) -> Option<Found> {
    let header = compaction::read_header(&database.path)?;
    let info = std::fs::symlink_metadata(paths::native(&database.path)).ok()?;
    let bytes = walker::measure(&database.path)?;
    let gain = header.reclaimable().min(bytes);
    if gain < floor || (gain as f64) < bytes as f64 * SHARE {
        return None;
    }
    let category = if database.needs_review { Category::Developer } else { Category::Caches };
    let action = CleanAction::Vacuum { owners: database.owners.clone(), requires_review: database.needs_review };
    let target = Target::new(&database.name, &database.path, category, Some(action)).file();
    Some(Found::new(target, gain).newest(super::modified(&info)))
}
