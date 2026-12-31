//! Xcode archives, except each app's newest: its symbols are what a crash
//! report of the released build needs.

use std::collections::HashMap;
use std::time::UNIX_EPOCH;

use super::{Context, modified};
use crate::apps::plist;
use crate::catalog::{Category, CleanAction, Found, Target};
use crate::paths::{self, join};
use crate::system::System;

const FLOOR: i64 = 10 << 20;
pub(super) const ROOT: &str = "Library/Developer/Xcode/Archives";

struct Archive {
    path: String,
    title: String,
    app: String,
    created: i64,
    bytes: i64,
}

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, FLOOR)
}

pub(super) fn find(context: &Context, floor: i64) -> Vec<Found> {
    if context.system != System::Mac {
        return Vec::new();
    }
    let root = context.at(ROOT);
    let mut archives = Vec::new();
    for day in context.reader.subfolders(&root) {
        let folder = join(&root, &day.name);
        for row in context.reader.subfolders(&folder).iter().filter(|r| r.name.ends_with(".xcarchive")) {
            archives.extend(read(join(&folder, &row.name), row.total));
        }
    }
    let mut newest: HashMap<&str, (i64, &str)> = HashMap::new();
    for archive in &archives {
        let this = (archive.created, archive.path.as_str());
        let best = newest.entry(&archive.app).or_insert(this);
        *best = this.max(*best);
    }
    let mut older: Vec<&Archive> =
        archives.iter().filter(|a| newest[a.app.as_str()].1 != a.path && a.bytes >= floor).collect();
    older.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    let row = |a: &Archive| {
        let target = Target::new(&a.title, &a.path, Category::Developer, Some(CleanAction::Remove));
        Found::new(target, a.bytes).newest(a.created)
    };
    older.into_iter().map(row).collect()
}

fn read(path: String, bytes: i64) -> Option<Archive> {
    let info = plist(&join(&path, "Info.plist"))?;
    let properties = info.get("ApplicationProperties").and_then(|p| p.as_dictionary());
    let property = |key: &str| properties.and_then(|p| p.get(key)?.as_string()).unwrap_or("").to_owned();
    let name = info.get("Name").and_then(|n| n.as_string());
    let name = name.unwrap_or_else(|| paths::name(&path).trim_end_matches(".xcarchive")).to_owned();
    let (version, build) = (property("CFBundleShortVersionString"), property("CFBundleVersion"));
    let version = if build.is_empty() { version } else { format!("{version} ({build})") };
    let created = info.get("CreationDate").and_then(|d| d.as_date()).map(std::time::SystemTime::from);
    let created = created.map(|d| d.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64));
    let changed = || std::fs::symlink_metadata(paths::native(&path)).map_or(0, |i| modified(&i));
    Some(Archive {
        title: format!("Xcode archive: {name} {version}").trim_end().to_owned(),
        app: Some(property("CFBundleIdentifier")).filter(|id| !id.is_empty()).unwrap_or(name),
        created: created.unwrap_or_else(changed),
        path,
        bytes,
    })
}
