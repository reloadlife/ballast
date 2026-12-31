//! The last cleanups, and putting them back.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::cleaner::Outcome;
use crate::locks::FileLock;
use crate::sync::unix_now_f64;
use crate::volumes::MountTable;
use crate::{Error, Result, paths, storage, trash};

/// Seconds between 1970 and 2001, which the app counts dates from.
const SINCE_2001: f64 = 978_307_200.0;

/// One file or folder a cleanup moved to the Trash, and where it went there
/// (the Trash renames on name clashes: "node_modules 2").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashMove {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub restored: bool,
}

impl TrashMove {
    pub fn new(from: &str, to: &str) -> Self {
        Self { from: from.to_owned(), to: to.to_owned(), restored: false }
    }
    /// Can still be undone.
    pub fn is_pending(&self) -> bool {
        !self.restored && std::fs::symlink_metadata(paths::native(&self.to)).is_ok()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CleanedItem {
    #[serde(default)]
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub bytes: i64,
    /// Empty when it was deleted outright or cleaned by a tool's command.
    #[serde(default, deserialize_with = "readable")]
    pub moves: Vec<TrashMove>,
}

impl CleanedItem {
    /// Its name, or the path's for a record without one.
    pub fn title(&self) -> &str {
        if self.name.is_empty() { paths::name(&self.path) } else { &self.name }
    }
}

/// Who asked for a cleanup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Person,
    /// An auto-clean rule.
    Auto,
    /// The command line, or an agent.
    Agent,
}

/// What one cleanup did, kept so it can be put back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CleanupRecord {
    #[serde(default = "new_id")]
    pub id: String,
    /// Seconds since 2001, as the app writes it; see `unix_date`.
    #[serde(default)]
    date: f64,
    #[serde(default)]
    pub permanent: bool,
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub agent: bool,
    #[serde(default, deserialize_with = "readable")]
    pub items: Vec<CleanedItem>,
    /// What a newer version wrote.
    #[serde(flatten)]
    other: Map<String, Value>,
}

/// A list where one element that can't be read is dropped, not the lot.
fn readable<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(
    input: D,
) -> std::result::Result<Vec<T>, D::Error> {
    let values = Value::deserialize(input)?;
    let Value::Array(values) = values else { return Ok(Vec::new()) };
    Ok(values.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}

/// A random UUID in the app's upper-case spelling.
fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    // Each `RandomState` is seeded from the system's random numbers.
    let number = || RandomState::new().build_hasher().finish();
    let bits = (u128::from(number()) << 64) | u128::from(number());
    let bits = bits & !(0xF << 76) | (4 << 76); // version 4
    let bits = bits & !(0x3 << 62) | (0x2 << 62); // variant
    let hex = format!("{bits:032X}");
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

impl CleanupRecord {
    pub fn new(permanent: bool, origin: Origin) -> Self {
        Self {
            id: new_id(),
            date: unix_now_f64() - SINCE_2001,
            permanent,
            auto: origin == Origin::Auto,
            agent: origin == Origin::Agent,
            items: Vec::new(),
            other: Map::new(),
        }
    }

    /// Adds what an outcome did; nothing when it did nothing.
    pub fn add(&mut self, outcome: &Outcome) -> bool {
        let did = outcome.succeeded() || !outcome.moves.is_empty();
        if did {
            let item = &outcome.item;
            self.items.push(CleanedItem {
                name: item.name.clone(),
                path: item.path.clone(),
                bytes: item.bytes,
                moves: outcome.moves.clone(),
            });
        }
        did
    }

    pub fn origin(&self) -> Origin {
        match (self.auto, self.agent) {
            (true, _) => Origin::Auto,
            (_, true) => Origin::Agent,
            _ => Origin::Person,
        }
    }
    pub fn unix_date(&self) -> i64 {
        (self.date + SINCE_2001) as i64
    }
    pub fn bytes(&self) -> i64 {
        self.items.iter().map(|i| i.bytes).sum()
    }
    pub fn can_put_back(&self) -> bool {
        self.items.iter().flat_map(|i| &i.moves).any(TrashMove::is_pending)
    }
    pub fn was_put_back(&self) -> bool {
        self.items.iter().flat_map(|i| &i.moves).any(|m| m.restored)
    }

    /// Moves everything still in the Trash back where it was. Nothing is
    /// ever overwritten. Returns what came back, and one plain sentence for
    /// each item that didn't.
    pub fn put_back(&mut self) -> (Vec<TrashMove>, Vec<String>) {
        let (mut restored, mut problems) = (Vec::new(), Vec::new());
        for item in self.items.iter_mut().flat_map(|i| &mut i.moves).filter(|m| !m.restored) {
            let name = paths::name(&item.from);
            if std::fs::symlink_metadata(paths::native(&item.to)).is_err() {
                // On a drive that's unplugged now it's still there, and Put
                // Back works again once it's connected.
                let gone = MountTable::read().drive(&item.to).filter(|d| !d.is_connected);
                problems.push(match gone {
                    Some(drive) => format!("{name} is in the Trash on {}, which isn't connected.", drive.name),
                    None => format!("{name} is no longer in the Trash."),
                });
                continue;
            }
            match trash::restore(&item.to, &item.from) {
                Ok(()) => {
                    item.restored = true;
                    restored.push(item.clone());
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    problems.push(format!("A new {name} exists there now, so it was left in the Trash."));
                }
                Err(e) => problems.push(format!("{name} couldn't be put back: {e}")),
            }
        }
        (restored, problems)
    }
}

/// trash-log.json, newest last. The app, its background job and the command
/// line all add to it, so every change holds a file lock. Writes replace the
/// file whole, so reading needs none.
pub struct TrashLog {
    path: String,
    limit: usize,
}

impl Default for TrashLog {
    fn default() -> Self {
        Self::at(&paths::join(paths::support_dir(), "trash-log.json"))
    }
}

impl TrashLog {
    pub fn at(path: &str) -> Self {
        Self { path: path.to_owned(), limit: 20 }
    }

    pub fn load(&self) -> Vec<CleanupRecord> {
        self.read().ok().flatten().unwrap_or_default()
    }

    /// Adds a record, or replaces the one with its id: a cleanup logs itself
    /// after every item, so stopping halfway still leaves it in the log.
    pub fn save(&self, record: &CleanupRecord) -> Result<()> {
        let _lock = FileLock::acquire(&self.path)?;
        let mut records = match self.read()? {
            Some(records) => records,
            None => {
                // Kept aside rather than overwritten: a format this version
                // doesn't know mustn't cost anyone their way back.
                let aside = format!("{}.unreadable.json", self.path.strip_suffix(".json").unwrap_or(&self.path));
                std::fs::rename(paths::native(&self.path), paths::native(&aside))?;
                Vec::new()
            }
        };
        match records.iter_mut().find(|r| r.id == record.id) {
            Some(old) => *old = record.clone(),
            None => records.push(record.clone()),
        }
        let extra = records.len().saturating_sub(self.limit);
        let text = serde_json::to_vec(&records[extra..]).map_err(|e| Error::other(e.to_string()))?;
        storage::write_atomic(&self.path, &text)
    }

    /// None when there's a file, but not one this version can read.
    fn read(&self) -> Result<Option<Vec<CleanupRecord>>> {
        let bytes = match std::fs::read(paths::native(&self.path)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Some(Vec::new())),
            Err(e) => return Err(e.into()),
        };
        let values: Option<Vec<Value>> = serde_json::from_slice(&bytes).ok();
        Ok(values.map(|v| v.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> (tempfile::TempDir, TrashLog, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::from_native(dir.path()).unwrap();
        (dir, TrashLog::at(&format!("{root}/trash-log.json")), root)
    }

    #[test]
    fn reads_what_the_app_writes_and_keeps_what_it_does_not_know() {
        let (_dir, log, root) = log();
        let text = r#"[{"id":"1B4E28BA-2FA1-41D2-883F-0016D3CCA427","date":820000000.5,"permanent":false,"auto":true,"new":7,
            "items":[{"path":"/a/b","bytes":5,"moves":[{"from":"/a/b","to":"/t/b"},{"bad":1}]},{"nope":1}]}, 3]"#;
        std::fs::write(format!("{root}/trash-log.json"), text).unwrap();
        let mut records = log.load();
        assert_eq!((records.len(), records[0].items.len(), records[0].items[0].moves.len()), (1, 1, 1));
        assert_eq!((records[0].unix_date(), records[0].auto, records[0].agent), (1_798_307_200, true, false));
        records[0].agent = true;
        log.save(&records[0]).unwrap();
        assert!(std::fs::read_to_string(format!("{root}/trash-log.json")).unwrap().contains(r#""new":7"#));
        assert_eq!(log.load(), records);
    }

    #[test]
    fn keeps_the_newest_twenty_and_updates_in_place() {
        let (_dir, log, _) = log();
        let mut records: Vec<CleanupRecord> = (0..25).map(|_| CleanupRecord::new(false, Origin::Agent)).collect();
        for record in &records {
            log.save(record).unwrap();
        }
        records[24].permanent = true;
        log.save(&records[24]).unwrap();
        assert_eq!(log.load(), records[5..]);
        assert_eq!((records[0].id.len(), records[0].id.as_bytes()[14]), (36, b'4'));
    }

    #[test]
    fn an_unreadable_log_is_set_aside() {
        let (_dir, log, root) = log();
        std::fs::write(format!("{root}/trash-log.json"), "{ not json").unwrap();
        log.save(&CleanupRecord::new(false, Origin::Person)).unwrap();
        assert_eq!(log.load().len(), 1);
        assert_eq!(std::fs::read_to_string(format!("{root}/trash-log.unreadable.json")).unwrap(), "{ not json");
    }

    #[test]
    fn putting_back_makes_missing_folders_and_overwrites_nothing() {
        let (_dir, _, root) = log();
        for name in ["one", "two"] {
            std::fs::write(format!("{root}/{name} in trash"), name).unwrap();
        }
        std::fs::write(format!("{root}/two"), "new").unwrap();
        let mut record = CleanupRecord::new(false, Origin::Person);
        let moves = ["gone/deep/one", "two", "three"].iter().zip(["one", "two", "three"]);
        let moves = moves
            .map(|(from, to)| TrashMove::new(&format!("{root}/{from}"), &format!("{root}/{to} in trash")))
            .collect();
        record.items.push(CleanedItem { name: "x".into(), path: root.clone(), bytes: 0, moves });
        let (restored, problems) = record.put_back();
        assert_eq!((restored.len(), problems.len()), (1, 2), "{problems:?}");
        assert!(problems[0].starts_with("A new two exists") && problems[1].contains("no longer"));
        assert_eq!(std::fs::read_to_string(format!("{root}/gone/deep/one")).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(format!("{root}/two")).unwrap(), "new");
        assert!(record.can_put_back() && record.was_put_back());
    }

    /// The Swift app's `TolerantDecodingTests`.
    #[test]
    fn missing_keys_are_filled_in() {
        let (_dir, log, root) = log();
        let text = r#"[
            {"permanent": false, "items": [{"path": "/x/node_modules", "moves": [{"from": "/x/node_modules", "to": "/t/n"}]}]},
            {"items": "nope"},
            {"items": [{"path": "/y/target", "moves": [{"from": "/y/target"}, {"from": "/y/target", "to": "/t/target", "restored": true}]}]}
        ]"#;
        std::fs::write(format!("{root}/trash-log.json"), text).unwrap();
        let records = log.load();
        let item = &records[0].items[0];
        assert_eq!(
            (item.title(), item.bytes, item.moves[0].restored, records[0].auto),
            ("node_modules", 0, false, false)
        );
        let last = records.last().unwrap();
        assert_eq!(last.items[0].moves.len(), 1);
        assert!(last.was_put_back() && !last.can_put_back() && !last.permanent);
    }

    /// A cleanup in progress logs itself after every item.
    #[test]
    fn a_record_grows_in_place() {
        let (_dir, log, _) = log();
        let mut record = CleanupRecord::new(false, Origin::Auto);
        for name in ["a", "b"] {
            let item = CleanedItem { name: name.into(), path: format!("/x/{name}"), bytes: 1, moves: Vec::new() };
            record.items.push(item);
            log.save(&record).unwrap();
        }
        let records = log.load();
        assert_eq!((records.len(), records[0].items.len(), records[0].origin()), (1, 2, Origin::Auto));
    }
}
