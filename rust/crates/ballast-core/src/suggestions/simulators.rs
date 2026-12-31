//! Big simulators, to reset with `xcrun simctl erase`. Read from their own
//! property lists: asking `simctl` would start a service.

use super::{Context, found};
use crate::apps::plist;
use crate::catalog::{Category, CleanAction, Found};
use crate::paths::{self, join};
use crate::system::System;

const FLOOR: i64 = 200 << 20;

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, FLOOR)
}

pub(super) fn find(context: &Context, floor: i64) -> Vec<Found> {
    if context.system != System::Mac {
        return Vec::new();
    }
    let root = context.at("Library/Developer/CoreSimulator/Devices");
    let row = |row: &crate::index::DirRow| {
        let path = join(&root, &row.name);
        let device = plist(&join(&path, "device.plist"))?;
        let text = |key: &str| device.get(key).and_then(|v| v.as_string());
        // It goes on a command line.
        let id = text("UDID").filter(|id| id.len() == 36 && paths::canonical_volume_id(id).is_some())?;
        let runtime = readable_runtime(text("runtime").unwrap_or(""));
        let runtime = if runtime.is_empty() { runtime } else { format!(" ({runtime})") };
        let name = format!("Erase simulator: {}{runtime}", text("name").unwrap_or(id));
        let action = CleanAction::Command(format!("xcrun simctl erase {id}"));
        Some(found(name, path, Category::Developer, action, row))
    };
    context.reader.subfolders(&root).iter().filter(|r| r.total >= floor).filter_map(row).collect()
}

/// "com.apple.CoreSimulator.SimRuntime.iOS-18-2" → "iOS 18.2".
fn readable_runtime(raw: &str) -> String {
    let name = raw.strip_prefix("com.apple.CoreSimulator.SimRuntime.").unwrap_or(raw);
    match name.split_once('-') {
        Some((system, version)) => format!("{system} {}", version.replace('-', ".")),
        None => name.to_owned(),
    }
}
