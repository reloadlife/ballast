//! Folder sizes over time, so Ballast can say what grew.
//!
//! growth.sqlite is beside the index and shared with the app: a full scan
//! replaces the index and renumbers every row, so history is kept by path
//! where a rebuild can't reach it. Only folders of at least [`FLOOR`] are
//! recorded, one snapshot a day, the day's last reading winning. Every day
//! is kept for 30 days, then one a week up to 90.

#[cfg(test)]
mod tests;

use rusqlite::params;
use rustc_hash::FxHashMap;

use crate::index::{IndexDb, Mode};
use crate::reader::Reader;
use crate::sync::unix_now_f64;
use crate::{Result, dates, paths, platform};

/// Decimal, like every figure shown: "20 MB" means 20,000,000 bytes.
pub const FLOOR: i64 = 20_000_000;
/// The newest snapshot as it was when the app was last opened.
pub const SESSION_KEY: i64 = -1;
pub const RETENTION_DAYS: i64 = 90;
pub const DAILY_DAYS: i64 = 30;

/// Smaller changes aren't listed: they wouldn't explain a full disk.
pub const MINIMUM: i64 = 100_000_000;
/// A folder is only listed for what its listed subfolders don't explain; if
/// they cover this much of its change, they speak for it.
const EXPLAINED_SHARE: f64 = 0.8;

const DAY: f64 = 86_400.0;

/// Display path → bytes.
pub type Sizes = FxHashMap<String, i64>;

// MARK: Store

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snapshot {
    /// Local day number, or [`SESSION_KEY`].
    pub key: i64,
    /// Unix seconds.
    pub taken: f64,
    /// Folders below this weren't recorded: a missing path means "smaller
    /// than this", not "empty".
    pub floor: i64,
}

pub struct GrowthStore {
    db: IndexDb,
}

/// Local calendar day, so "today" turns over at the person's midnight.
pub fn day_key(time: f64) -> i64 {
    ((time + dates::local_offset(time as i64) as f64) / DAY).floor() as i64
}

impl GrowthStore {
    /// Opens the history to add to it.
    pub fn open(path: &str) -> Result<Self> {
        if let Some(folder) = paths::parent(path) {
            std::fs::create_dir_all(paths::native(folder))?;
        }
        let db = IndexDb::open(path, Mode::Store)?;
        // Versions that opened this file as an index left an empty table.
        db.exec(
            "DROP TABLE IF EXISTS files;
            CREATE TABLE IF NOT EXISTS paths(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE);
            CREATE TABLE IF NOT EXISTS snapshots(key INTEGER PRIMARY KEY, taken REAL NOT NULL, floor INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS sizes(
                key INTEGER NOT NULL, path_id INTEGER NOT NULL, bytes INTEGER NOT NULL,
                PRIMARY KEY(key, path_id)) WITHOUT ROWID;",
        )?;
        Ok(Self { db })
    }

    /// Opens the history to look at it; None when nothing was recorded yet.
    pub fn existing(path: &str) -> Result<Option<Self>> {
        if !paths::exists(path) {
            return Ok(None);
        }
        let db = IndexDb::open(path, Mode::Read)?;
        Ok(if db.table_exists("snapshots")? { Some(Self { db }) } else { None })
    }

    /// Saves today's sizes over any earlier reading today. `new_session`
    /// first keeps the newest snapshot aside as "since last open".
    ///
    /// Only rows that changed are written, and nothing when none did.
    pub fn record(&self, sizes: &Sizes, now: f64, floor: i64, new_session: bool) -> Result<()> {
        let today = day_key(now);
        let connection = self.db.connection();
        self.db.transaction(|| {
            let snapshots = self.snapshots()?;
            if let Some(latest) = snapshots.iter().rfind(|s| s.key >= 0).filter(|_| new_session) {
                self.copy(latest.key, SESSION_KEY)?;
            }
            let last = snapshots.iter().find(|s| s.key == today);
            let mut old = self.sizes(today)?;
            let mut changed = last.is_none_or(|s| s.floor != floor);
            for (path, bytes) in sizes.iter().filter(|(_, bytes)| **bytes >= floor) {
                if old.remove(path) == Some(*bytes) {
                    continue;
                }
                changed = true;
                connection.prepare_cached("INSERT OR IGNORE INTO paths(path) VALUES (?)")?.execute([path])?;
                connection
                    .prepare_cached(
                        "INSERT OR REPLACE INTO sizes(key, path_id, bytes) VALUES (?, (SELECT id FROM paths WHERE path = ?), ?)",
                    )?
                    .execute(params![today, path, bytes])?;
            }
            for path in old.keys() {
                changed = true;
                connection
                    .prepare_cached("DELETE FROM sizes WHERE key = ? AND path_id = (SELECT id FROM paths WHERE path = ?)")?
                    .execute(params![today, path])?;
            }
            if changed {
                connection.execute(
                    "INSERT OR REPLACE INTO snapshots(key, taken, floor) VALUES (?, ?, ?)",
                    params![today, now, floor],
                )?;
            }
            if last.is_none() { self.prune(today) } else { Ok(()) }
        })
    }

    /// The session copy first, then by day.
    pub fn snapshots(&self) -> Result<Vec<Snapshot>> {
        let mut statement =
            self.db.connection().prepare_cached("SELECT key, taken, floor FROM snapshots ORDER BY key")?;
        let rows = statement.query_map([], |r| Ok(Snapshot { key: r.get(0)?, taken: r.get(1)?, floor: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn sizes(&self, key: i64) -> Result<Sizes> {
        let mut statement = self
            .db
            .connection()
            .prepare_cached("SELECT p.path, s.bytes FROM sizes s JOIN paths p ON p.id = s.path_id WHERE s.key = ?")?;
        let rows = statement.query_map([key], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn copy(&self, key: i64, target: i64) -> Result<()> {
        let connection = self.db.connection();
        connection.execute("DELETE FROM sizes WHERE key = ?", [target])?;
        connection.execute(
            "INSERT INTO sizes(key, path_id, bytes) SELECT ?, path_id, bytes FROM sizes WHERE key = ?",
            [target, key],
        )?;
        connection.execute(
            "INSERT OR REPLACE INTO snapshots(key, taken, floor) SELECT ?, taken, floor FROM snapshots WHERE key = ?",
            [target, key],
        )?;
        Ok(())
    }

    /// Drops days past the retention window and thins older ones to the last
    /// of each week, then paths no snapshot mentions any more.
    fn prune(&self, today: i64) -> Result<()> {
        let connection = self.db.connection();
        let days: Vec<i64> = self.snapshots()?.iter().map(|s| s.key).filter(|k| *k >= 0).collect();
        let (oldest, daily) = (today - RETENTION_DAYS, today - DAILY_DAYS);
        // Ascending, so the last day of each week is the one that stays.
        let mut weekly: FxHashMap<i64, i64> = FxHashMap::default();
        weekly.extend(days.iter().filter(|d| (oldest..daily).contains(*d)).map(|d| (d / 7, *d)));
        let expired = |day: &i64| *day < oldest || (*day < daily && weekly.get(&(day / 7)) != Some(day));
        for day in days.into_iter().filter(expired) {
            connection.execute("DELETE FROM sizes WHERE key = ?", [day])?;
            connection.execute("DELETE FROM snapshots WHERE key = ?", [day])?;
        }
        connection.execute("DELETE FROM paths WHERE id NOT IN (SELECT DISTINCT path_id FROM sizes)", [])?;
        Ok(())
    }
}

/// Forgets every snapshot.
pub fn clear(path: &str) -> Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        match std::fs::remove_file(paths::native(&format!("{path}{suffix}"))) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

/// Today's folder sizes from the startup disk's index. The app's "last
/// open" copy is left alone.
pub fn record(reader: &Reader) -> Result<()> {
    let folders = reader.big_folders()?.iter().filter(|f| f.row.total >= FLOOR);
    let sizes: Sizes = folders.map(|f| (f.path.clone(), f.row.total)).collect();
    if sizes.is_empty() {
        return Ok(());
    }
    GrowthStore::open(&paths::growth())?.record(&sizes, unix_now_f64(), FLOOR, false)
}

// MARK: Comparing

/// How far back "what grew" looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    LastOpen,
    Day,
    Week,
    Month,
}

impl Period {
    pub const ALL: [Self; 4] = [Self::LastOpen, Self::Day, Self::Week, Self::Month];

    pub fn title(self) -> &'static str {
        match self {
            Self::LastOpen => "Since Last Open",
            Self::Day => "Last 24 Hours",
            Self::Week => "Last 7 Days",
            Self::Month => "Last 30 Days",
        }
    }

    fn seconds(self) -> Option<f64> {
        match self {
            Self::LastOpen => None,
            Self::Day => Some(DAY),
            Self::Week => Some(7.0 * DAY),
            Self::Month => Some(30.0 * DAY),
        }
    }
}

/// One folder in "what grew".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Display path.
    pub path: String,
    /// The folder's own change minus what the listed folders inside it
    /// already show, so no byte is counted twice.
    pub bytes: i64,
    /// The folder's whole change.
    pub change: i64,
    /// Size now; None when it's gone or below the recording floor.
    pub size: Option<i64>,
    /// The biggest listed folders inside this one, up to three, whose change
    /// `bytes` leaves out, and how many there are in all.
    pub inside: Vec<String>,
    pub inside_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// Unix seconds of the reading compared with.
    pub since: f64,
    /// Biggest first; no row's bytes are in another's.
    pub grew: Vec<Row>,
    /// Space that disappeared from folders that shrank, counted once.
    pub freed: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Summary {
    /// The ones there is history for.
    pub periods: Vec<Period>,
    pub period: Option<Period>,
    pub report: Option<Report>,
    /// Net change of the whole disk since yesterday's last reading.
    pub today: Option<i64>,
    /// Days with a snapshot, and when the first was taken.
    pub days: usize,
    pub since: Option<f64>,
}

/// The snapshot a period compares with: the reading nearest to "now minus
/// the period", within half to one and a half times it, so "7 days" never
/// quietly means 60.
pub fn baseline(period: Period, snapshots: &[Snapshot], current: &Snapshot, now: f64) -> Option<Snapshot> {
    let Some(interval) = period.seconds() else {
        return snapshots.iter().find(|s| s.key == SESSION_KEY && s.taken < current.taken).copied();
    };
    let distance = |s: &Snapshot| (s.taken - (now - interval)).abs();
    snapshots
        .iter()
        .filter(|s| s.key >= 0 && s.key != current.key)
        .filter(|s| (now - 1.5 * interval..=now - interval / 2.0).contains(&s.taken))
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .copied()
}

pub fn periods(snapshots: &[Snapshot], current: &Snapshot, now: f64) -> Vec<Period> {
    Period::ALL.into_iter().filter(|p| baseline(*p, snapshots, current, now).is_some()).collect()
}

/// Change per path between two snapshots. A path missing from one side was
/// below that side's floor, so it counts as the floor there: the change shown
/// is never more than what happened.
pub fn changes(old: &Sizes, old_floor: i64, new: &Sizes, new_floor: i64) -> Sizes {
    let grown = new.iter().map(|(path, bytes)| {
        let change = old.get(path).map_or_else(|| (bytes - old_floor).max(0), |before| bytes - before);
        (path.clone(), change)
    });
    let gone = old.iter().filter(|(path, _)| !new.contains_key(*path));
    grown.chain(gone.map(|(path, before)| (path.clone(), (new_floor - before).min(0)))).collect()
}

/// What the listed folders below a folder come to. Only a few names are
/// carried up, so a disk where everything changed stays linear.
#[derive(Default)]
struct Below<'a> {
    top: Vec<&'a str>,
    count: usize,
    explained: i64,
}

/// The folders that explain the positive changes, biggest first. Deepest
/// folders go first; a parent is listed only for the change its listed
/// subfolders leave unexplained, and only when that's at least `minimum` and
/// a fifth of its own change.
pub fn rank(changes: &Sizes, sizes: &Sizes, minimum: i64) -> Vec<Row> {
    let depth = |path: &str| path.split('/').filter(|p| !p.is_empty()).count();
    let mut paths: Vec<(usize, &str)> = changes.keys().map(|p| (depth(p), p.as_str())).collect();
    paths.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    // What each folder passes on is added to its parent's entry.
    let mut below: FxHashMap<&str, Below> = FxHashMap::default();
    let mut listed = Vec::new();
    for (_, path) in paths {
        let mut inside = below.remove(path).unwrap_or_default();
        inside.top.sort_by(|a, b| changes[*b].cmp(&changes[*a]).then(a.cmp(b)));
        inside.top.truncate(3);
        let change = changes[path];
        let rest = change - inside.explained;
        let is_listed = change > 0 && rest >= minimum && rest as f64 >= change as f64 * (1.0 - EXPLAINED_SHARE);
        if is_listed {
            listed.push(Row {
                path: path.to_owned(),
                bytes: rest,
                change,
                size: sizes.get(path).copied(),
                inside: inside.top.iter().map(|p| (*p).to_owned()).collect(),
                inside_count: inside.count,
            });
            inside = Below { top: vec![path], count: 1, explained: change };
        }
        if let Some(parent) = paths::parent(path).filter(|_| inside.count > 0) {
            let above = below.entry(parent).or_default();
            above.top.extend(inside.top);
            above.count += inside.count;
            above.explained += inside.explained;
        }
    }
    listed.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    listed
}

/// Growth and shrinkage between two snapshots.
pub fn report(old: &Sizes, old_floor: i64, new: &Sizes, new_floor: i64, since: f64, limit: usize) -> Report {
    let changes = changes(old, old_floor, new, new_floor);
    let mut grew = rank(&changes, new, MINIMUM);
    grew.truncate(limit);
    let shrunk: Sizes = changes.into_iter().map(|(path, change)| (path, -change)).collect();
    Report { since, grew, freed: rank(&shrunk, &Sizes::default(), MINIMUM).iter().map(|r| r.bytes).sum() }
}

/// Compares the newest snapshot with the chosen period's, or with the first
/// period that has one. `root` is the whole disk's display path.
pub fn summary(store: &GrowthStore, root: &str, requested: Option<Period>, limit: usize, now: f64) -> Result<Summary> {
    let snapshots = store.snapshots()?;
    let daily: Vec<&Snapshot> = snapshots.iter().filter(|s| s.key >= 0).collect();
    let today = day_key(now);
    let Some(current) = daily.iter().find(|s| s.key == today).or(daily.last()) else { return Ok(Summary::default()) };
    let periods = periods(&snapshots, current, now);
    let preferred = [Period::Day, Period::LastOpen, Period::Week, Period::Month];
    let period = requested.into_iter().chain(preferred).find(|p| periods.contains(p));
    let new = store.sizes(current.key)?;
    let report = match period.and_then(|p| baseline(p, &snapshots, current, now)) {
        Some(base) => Some(report(&store.sizes(base.key)?, base.floor, &new, current.floor, base.taken, limit)),
        None => None,
    };
    let yesterday = daily.iter().find(|s| s.key == current.key - 1).map(|s| store.sizes(s.key)).transpose()?;
    let change = yesterday.and_then(|before| Some(new.get(root)? - before.get(root)?));
    Ok(Summary { periods, period, report, today: change, days: daily.len(), since: daily.first().map(|s| s.taken) })
}

/// What a row is called: its folder's name, or the disk's.
pub fn name(path: &str) -> String {
    if path == paths::display(paths::volume_root()) { platform::volume_name() } else { paths::name(path).to_owned() }
}
