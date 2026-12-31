//! Measuring how much of something nothing else shares: what cleaning it
//! really gives back. Nothing in the index knows that, so this looks at every
//! file inside. It only runs when asked for.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, CleanAction, Found};
use crate::locks::FileLock;
use crate::reclaim::{Reach, Reclaim};
use crate::sharing::{Identity, Volume};
use crate::suggestions::Suggestion;
use crate::sync::{CancelFlag, unix_now_f64};
use crate::{Error, Result, paths, storage, walker};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Display path.
    pub path: String,
    pub action: CleanAction,
    /// Folders inside that the row's size leaves out.
    pub excluding: Vec<String>,
}

impl Request {
    /// None for what can't be measured: a tool that clears part of a folder,
    /// a database to compact.
    pub fn of(found: &Found) -> Option<Self> {
        let action = found.target.action.clone().filter(can_measure)?;
        Some(Self { path: found.target.path.clone(), action, excluding: found.excluding.clone() })
    }
}

fn can_measure(action: &CleanAction) -> bool {
    !matches!(action, CleanAction::Vacuum { .. }) && matches!(action.reach(), Reach::All { .. })
}

pub fn measure(request: &Request, catalog: &Catalog, cancel: &CancelFlag) -> Option<i64> {
    let Reach::All { inside } = request.action.reach() else { return None };
    let mut roots = vec![inside.map_or_else(|| request.path.clone(), |i| paths::join(&request.path, i))];
    let mut excluding: HashSet<&str> = request.excluding.iter().map(String::as_str).collect();
    match &request.action {
        CleanAction::Contents => excluding.extend(catalog.kept_inside(&request.path)),
        CleanAction::Uninstall { data, .. } => roots.extend(data.iter().cloned()),
        CleanAction::Vacuum { .. } => return None,
        _ => {}
    }
    unshared(&roots, &excluding, cancel)
}

/// Names of one file, or untouched clones of each other: they count once
/// every one of them has turned up inside.
struct Shared {
    seen: u32,
    all: u32,
    bytes: i64,
}

/// Bytes that come back when `roots` go, whatever else stays. Anything that
/// can't be told counts as shared, so this never promises too much. None
/// when nothing could be read, or when cancelled.
fn unshared(roots: &[String], excluding: &HashSet<&str>, cancel: &CancelFlag) -> Option<i64> {
    let mut links: FxHashMap<(u64, u64), Shared> = FxHashMap::default();
    let mut clones: FxHashMap<u64, Shared> = FxHashMap::default();
    let mut total = 0;
    let mut read_any = false;
    for root in roots {
        let volume = Volume::holding(&paths::native(root));
        let own = |path: &Path, bytes: i64| volume.sharing(path, bytes).map_or(0, |s| s.private_bytes.min(bytes));
        read_any |= walker::files(root, &|path| excluding.contains(path), &|| cancel.is_set(), &mut |file| {
            if file.bytes == 0 {
                return;
            }
            if let Some(link) = file.link {
                if let Some(known) = links.get_mut(&link) {
                    known.seen += 1;
                    return;
                }
                match Identity::at(file.path).map(|i| i.links) {
                    Some(1) => {}
                    Some(all) => {
                        links.insert(link, Shared { seen: 1, all, bytes: own(file.path, file.bytes) });
                        return;
                    }
                    None => return,
                }
            }
            let Some(sharing) = volume.sharing(file.path, file.bytes) else { return };
            match (sharing.clone_id, sharing.clone_count) {
                (Some(id), Some(all)) if sharing.private_bytes == 0 && sharing.shares_all && all > 1 => {
                    clones.entry(id).or_insert(Shared { seen: 0, all, bytes: file.bytes }).seen += 1;
                }
                _ => total += sharing.private_bytes.min(file.bytes),
            }
        })?;
    }
    let complete = links.values().chain(clones.values()).filter(|s| s.seen >= s.all);
    read_any.then(|| total + complete.map(|s| s.bytes).sum::<i64>())
}

// MARK: Saved figures

/// How long a figure can be used. Cleaning other things only makes more of
/// this one unshared, but new clones can make it too high.
pub const LIFETIME: f64 = 86_400.0;

/// Seconds between 1970 and 2001, which the app counts dates from.
const SINCE_2001: f64 = 978_307_200.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Entry {
    bytes: i64,
    date: f64,
}

/// unshared.json: the measured low ends, shared with the app.
#[derive(Debug, Default)]
pub struct UnsharedStore {
    path: String,
    saved: BTreeMap<String, Entry>,
    new: BTreeMap<String, Entry>,
}

/// Emptying a folder and removing it leave different things behind.
fn key(path: &str, action: &CleanAction) -> String {
    if *action == CleanAction::Contents { format!("{path}/*") } else { path.to_owned() }
}

fn read(path: &str) -> BTreeMap<String, Entry> {
    // Only figures that can be measured again: damaged is as good as gone.
    std::fs::read(paths::native(path)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

impl UnsharedStore {
    pub fn load() -> Self {
        Self::at(&paths::join(paths::support_dir(), "unshared.json"))
    }

    pub fn at(path: &str) -> Self {
        Self { path: path.to_owned(), saved: read(path), new: BTreeMap::new() }
    }

    fn age(entry: &Entry, now: f64) -> Option<f64> {
        // A date in the future says the clock was wrong, not that it's new.
        let age = now - SINCE_2001 - entry.date;
        (-60.0..LIFETIME).contains(&age).then_some(age)
    }

    fn entry(&self, path: &str, action: &CleanAction) -> Option<&Entry> {
        let key = key(path, action);
        self.new.get(&key).or_else(|| self.saved.get(&key))
    }

    pub fn bytes(&self, path: &str, action: &CleanAction, now: f64) -> Option<i64> {
        self.entry(path, action).filter(|e| Self::age(e, now).is_some()).map(|e| e.bytes)
    }

    /// Measured less than `seconds` ago.
    pub fn is_fresh(&self, path: &str, action: &CleanAction, seconds: f64, now: f64) -> bool {
        self.entry(path, action).and_then(|e| Self::age(e, now)).is_some_and(|age| age < seconds)
    }

    pub fn set(&mut self, bytes: i64, path: &str, action: &CleanAction, now: f64) {
        self.new.insert(key(path, action), Entry { bytes, date: now - SINCE_2001 });
    }

    /// Adds what's new to what's there now, and drops what's too old.
    pub fn save(&mut self, now: f64) -> Result<()> {
        if self.new.is_empty() {
            return Ok(());
        }
        let _lock = FileLock::acquire(&self.path)?;
        self.saved = read(&self.path);
        self.saved.append(&mut self.new);
        self.saved.retain(|_, entry| Self::age(entry, now).is_some());
        let text = serde_json::to_vec(&self.saved).map_err(|e| Error::other(e.to_string()))?;
        storage::write_if_changed(&self.path, &text)
    }

    /// What cleaning something gives back, by the latest measurement.
    pub fn reclaim(&self, path: &str, bytes: i64, action: &CleanAction, now: f64) -> Reclaim {
        Reclaim::measured(bytes, action, self.bytes(path, action, now))
    }

    /// Gives suggestions their latest measurements. A tool's own figure
    /// stays.
    pub fn attach(&self, list: &mut [Suggestion]) {
        let now = unix_now_f64();
        for suggestion in list.iter_mut().filter(|s| can_measure(&s.item.action)) {
            let item = &mut suggestion.item;
            item.reclaim = self.reclaim(&item.path, item.bytes, &item.action, now);
            suggestion.found.measured = Some(item.reclaim);
        }
    }
}
