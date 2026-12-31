//! The last cleanups, and putting them back.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::time::{Duration, Instant};

use crate::cleaner::{Outcome, PlanItem};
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
    /// Tells it from what takes its name in the Trash later; see
    /// `trash::mark`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mark: Option<u64>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl TrashMove {
    pub fn new(from: &str, to: &str) -> Self {
        Self { from: from.to_owned(), to: to.to_owned(), restored: false, mark: trash::mark(to), other: Map::new() }
    }
    /// Can still be undone.
    pub fn is_pending(&self) -> bool {
        !self.restored && self.is_there()
    }
    /// Still in the Trash, and still what was put there.
    fn is_there(&self) -> bool {
        std::fs::symlink_metadata(paths::native(&self.to)).is_ok() && trash::is_from(&self.to, &self.from, self.mark)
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
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl CleanedItem {
    pub fn new(item: &PlanItem, moves: Vec<TrashMove>) -> Self {
        Self { name: item.name.clone(), path: item.path.clone(), bytes: item.bytes, moves, other: Map::new() }
    }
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
            self.items.push(CleanedItem::new(&outcome.item, outcome.moves.clone()));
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
            if !item.is_there() {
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
#[derive(Clone)]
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
        let values = self.read().ok().flatten().unwrap_or_default();
        values.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect()
    }

    /// Adds a record, or replaces the one with its id: a cleanup logs itself
    /// as it goes, so stopping halfway still leaves it in the log.
    pub fn save(&self, record: &CleanupRecord) -> Result<()> {
        let new = serde_json::to_value(record).map_err(|e| Error::other(e.to_string()))?;
        self.change(|records| {
            match records.iter_mut().find(|r| r["id"] == *record.id) {
                Some(old) => *old = new,
                None => records.push(new),
            }
            // The newest of each kind: an agent's many small cleanups don't
            // push out a person's.
            let mut seen = [0; 3];
            let kept: Vec<bool> = records
                .iter()
                .rev()
                .map(|r| {
                    let kind = if r["agent"] == true { 2 } else { usize::from(r["auto"] == true) };
                    seen[kind] += 1;
                    seen[kind] <= self.limit
                })
                .collect();
            let mut kept = kept.into_iter().rev();
            records.retain(|_| kept.next().unwrap_or(true));
        })
    }

    /// Notes what was put back, and touches nothing else in the log: another
    /// cleanup may have added to it since it was read.
    pub fn mark_restored(&self, id: &str, restored: &[TrashMove]) -> Result<()> {
        self.change(|records| {
            let Some(record) = records.iter_mut().find(|r| r["id"] == *id) else { return };
            let items = record.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten();
            for entry in items.filter_map(|i| i.get_mut("moves")?.as_array_mut()).flatten() {
                if restored.iter().any(|m| entry["from"] == *m.from && entry["to"] == *m.to) {
                    entry["restored"] = true.into();
                }
            }
        })
    }

    /// As JSON, so what a newer version wrote stays as it is.
    fn change(&self, change: impl FnOnce(&mut Vec<Value>)) -> Result<()> {
        let _lock = FileLock::acquire(&self.path)?;
        let mut records = match self.read()? {
            Some(records) => records,
            None => {
                self.set_aside()?;
                Vec::new()
            }
        };
        change(&mut records);
        let text = serde_json::to_vec(&records).map_err(|e| Error::other(e.to_string()))?;
        storage::write_atomic(&self.path, &text)
    }

    /// Kept rather than overwritten: a format this version doesn't know
    /// mustn't cost anyone their way back.
    fn set_aside(&self) -> Result<()> {
        let stem = self.path.strip_suffix(".json").unwrap_or(&self.path);
        for number in 1.. {
            let number = if number == 1 { String::new() } else { format!("-{number}") };
            match crate::platform::rename_without_replacing(&self.path, &format!("{stem}.unreadable{number}.json")) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                result => return Ok(result?),
            }
        }
        Ok(())
    }

    /// None when there's a file, but not one this version can read. What
    /// isn't a record at all goes nowhere, but isn't one to put back either.
    fn read(&self) -> Result<Option<Vec<Value>>> {
        match std::fs::read(paths::native(&self.path)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Some(Vec::new())),
            Err(e) => Err(e.into()),
        }
    }
}

/// Writes a cleanup down while it happens, not only when it's done: what was
/// moved before a crash or a closed terminal can still be put back.
pub(crate) struct Recorder {
    log: TrashLog,
    record: CleanupRecord,
    /// What's done; the item going on now comes after it.
    done: usize,
    saved: Option<Instant>,
}

impl Recorder {
    /// Between saves while one folder's contents go: often enough to lose
    /// next to nothing, rarely enough not to rewrite the log for every file.
    const PAUSE: Duration = Duration::from_millis(500);

    pub fn new(log: TrashLog, permanent: bool, origin: Origin) -> Self {
        Self { log, record: CleanupRecord::new(permanent, origin), done: 0, saved: None }
    }

    /// The record's, once it's in the log.
    pub fn id(&self) -> Option<String> {
        self.saved.map(|_| self.record.id.clone())
    }

    /// Something of `item` went to the Trash.
    pub fn moved(&mut self, item: &PlanItem, moves: &[TrashMove]) -> Result<()> {
        if self.saved.is_some_and(|s| s.elapsed() < Self::PAUSE) {
            return Ok(());
        }
        self.record.items.truncate(self.done);
        self.record.items.push(CleanedItem::new(item, moves.to_vec()));
        self.save()
    }

    pub fn finished(&mut self, outcome: &Outcome) -> Result<()> {
        self.record.items.truncate(self.done);
        if !self.record.add(outcome) {
            return Ok(());
        }
        self.done = self.record.items.len();
        self.save()
    }

    fn save(&mut self) -> Result<()> {
        self.log.save(&self.record)?;
        self.saved = Some(Instant::now());
        Ok(())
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
        // Not even a record this version can't read is lost.
        let kept = std::fs::read_to_string(format!("{root}/trash-log.json")).unwrap();
        assert!(kept.contains(r#""new":7"#) && kept.ends_with(",3]"), "{kept}");
        assert_eq!(log.load(), records);
        std::fs::write(format!("{root}/trash-log.json"), text).unwrap();
        log.mark_restored(&records[0].id, &[TrashMove::new("/a/b", "/t/b")]).unwrap();
        let kept = std::fs::read_to_string(format!("{root}/trash-log.json")).unwrap();
        assert!(
            kept.contains(r#"{"bad":1}"#) && kept.contains(r#"{"nope":1}"#) && log.load()[0].was_put_back(),
            "{kept}"
        );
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
        let person = CleanupRecord::new(false, Origin::Person);
        log.save(&person).unwrap();
        for _ in 0..25 {
            log.save(&CleanupRecord::new(false, Origin::Agent)).unwrap();
        }
        assert_eq!((log.load().len(), &log.load()[0]), (21, &person), "each kind has its own twenty");
        assert_eq!((records[0].id.len(), records[0].id.as_bytes()[14]), (36, b'4'));
    }

    #[test]
    fn an_unreadable_log_is_set_aside() {
        let (_dir, log, root) = log();
        std::fs::write(format!("{root}/trash-log.json"), "{ not json").unwrap();
        log.save(&CleanupRecord::new(false, Origin::Person)).unwrap();
        assert_eq!(log.load().len(), 1);
        assert_eq!(std::fs::read_to_string(format!("{root}/trash-log.unreadable.json")).unwrap(), "{ not json");
        std::fs::write(format!("{root}/trash-log.json"), "{ again").unwrap();
        log.save(&CleanupRecord::new(false, Origin::Person)).unwrap();
        assert_eq!(std::fs::read_to_string(format!("{root}/trash-log.unreadable.json")).unwrap(), "{ not json");
        assert_eq!(std::fs::read_to_string(format!("{root}/trash-log.unreadable-2.json")).unwrap(), "{ again");
    }

    #[test]
    fn putting_back_makes_missing_folders_and_overwrites_nothing() {
        let (_dir, _, root) = log();
        let root = paths::canonical(&root);
        for folder in ["Trash/files", "Trash/info"] {
            std::fs::create_dir_all(format!("{root}/{folder}")).unwrap();
        }
        let item = |name: &str, from: &str| {
            std::fs::write(format!("{root}/Trash/files/{name}"), name).unwrap();
            // What the Trash on Linux records.
            std::fs::write(
                format!("{root}/Trash/info/{name}.trashinfo"),
                format!("[Trash Info]\nPath={root}/{from}\n"),
            )
            .unwrap();
            TrashMove::new(&format!("{root}/{from}"), &format!("{root}/Trash/files/{name}"))
        };
        let moves = vec![item("one", "gone/deep/one"), item("two", "two"), item("three", "three")];
        std::fs::remove_file(format!("{root}/Trash/files/three")).unwrap();
        std::fs::write(format!("{root}/two"), "new").unwrap();
        let mut record = CleanupRecord::new(false, Origin::Person);
        record.items.push(CleanedItem { name: "x".into(), path: root.clone(), bytes: 0, moves, other: Map::new() });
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
            let item = serde_json::json!({"name": name, "path": format!("/x/{name}")});
            let item = serde_json::from_value(item).unwrap();
            record.items.push(item);
            log.save(&record).unwrap();
        }
        let records = log.load();
        assert_eq!((records.len(), records[0].items.len(), records[0].origin()), (1, 2, Origin::Auto));
    }
}
