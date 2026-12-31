//! monitor-history.sqlite: a sample every 15 seconds for a week, and what
//! slowed the computer down for two. The Mac app keeps the same file.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Row, params};

use super::alerts::{Heavy, HeavyApp, SustainedLoad};
use super::groups::{Kind, Severity};
use super::snapshot::{Pressure, Snapshot};
use super::thermal::ThermalLevel;
use crate::index::{IndexDb, Mode};
use crate::{Result, paths};

/// Seconds between saved samples.
pub const INTERVAL: f64 = 15.0;
/// Samples wait in memory and are written together this often, so a disk
/// that has gone to sleep isn't woken four times a minute.
const BATCH: f64 = 120.0;
/// Seconds before the same app is noted again.
const EVENT_PAUSE: f64 = 60.0;
const PRUNE_PAUSE: f64 = 1800.0;
const DAY: f64 = 86_400.0;
const SAMPLES_KEPT: f64 = 7.0 * DAY;
const EVENTS_KEPT: f64 = 14.0 * DAY;
/// What waits when the file can't be written; older samples are given up.
const MOST_WAITING: usize = 240;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Point {
    /// Unix seconds.
    pub at: i64,
    pub cpu: f64,
    pub cpu_user: f64,
    pub cpu_system: f64,
    pub memory_share: f64,
    pub memory_used: i64,
    pub swap_used: i64,
    pub pressure: Pressure,
    pub down: f64,
    pub up: f64,
    pub disk_read: f64,
    pub disk_write: f64,
    pub battery: Option<i64>,
    pub battery_watts: Option<f64>,
    pub thermal: ThermalLevel,
    pub load: f64,
    /// What used most then.
    pub top_app: Option<String>,
    pub cpu_celsius: Option<f64>,
    pub fan_rpm: Option<i64>,
}

/// An app that stood out.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub at: i64,
    pub app: String,
    pub summary: String,
    pub severity: Severity,
    pub cpu: f64,
    pub memory: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Range {
    Minutes15,
    Hour,
    Hours6,
    Day,
    Week,
}

impl Range {
    pub const ALL: [Self; 5] = [Self::Minutes15, Self::Hour, Self::Hours6, Self::Day, Self::Week];

    pub fn seconds(self) -> i64 {
        match self {
            Self::Minutes15 => 15 * 60,
            Self::Hour => 3600,
            Self::Hours6 => 6 * 3600,
            Self::Day => 24 * 3600,
            Self::Week => 7 * 24 * 3600,
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Minutes15 => "15m",
            Self::Hour => "1h",
            Self::Hours6 => "6h",
            Self::Day => "24h",
            Self::Week => "7d",
        }
    }
}

const TABLES: &str = "CREATE TABLE IF NOT EXISTS samples(
        ts INTEGER PRIMARY KEY,
        cpu REAL NOT NULL,
        cpu_user REAL NOT NULL,
        cpu_sys REAL NOT NULL,
        mem_frac REAL NOT NULL,
        mem_used INTEGER NOT NULL,
        swap_used INTEGER NOT NULL,
        pressure INTEGER NOT NULL,
        net_in REAL NOT NULL,
        net_out REAL NOT NULL,
        disk_read REAL NOT NULL,
        disk_write REAL NOT NULL,
        battery_pct INTEGER NOT NULL,
        battery_watts REAL,
        thermal INTEGER NOT NULL,
        load1 REAL NOT NULL,
        top_app TEXT,
        cpu_temp REAL,
        fan_rpm INTEGER
    );
    CREATE TABLE IF NOT EXISTS events(
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        ts INTEGER NOT NULL,
        app_name TEXT NOT NULL,
        summary TEXT NOT NULL,
        severity INTEGER NOT NULL,
        cpu_pct REAL NOT NULL,
        mem_bytes INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS events_ts ON events(ts DESC);";

const COLUMNS: &str = "ts, cpu, cpu_user, cpu_sys, mem_frac, mem_used, swap_used, pressure, net_in, net_out, \
    disk_read, disk_write, battery_pct, battery_watts, thermal, load1, top_app, cpu_temp, fan_rpm";

pub struct History {
    path: String,
    db: Option<IndexDb>,
    samples: Vec<Point>,
    events: Vec<Event>,
    last_sample: f64,
    last_written: f64,
    last_pruned: f64,
    last_event: HashMap<String, f64>,
}

impl Default for History {
    fn default() -> Self {
        Self::at(&paths::join(paths::support_dir(), "monitor-history.sqlite"))
    }
}

impl History {
    pub fn at(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            db: None,
            samples: Vec::new(),
            events: Vec::new(),
            last_sample: 0.0,
            last_written: 0.0,
            last_pruned: 0.0,
            last_event: HashMap::new(),
        }
    }

    /// Notes the snapshot when one is due, and writes what waits once in a
    /// while. Call `flush` at the end.
    pub fn record(&mut self, snapshot: &Snapshot) -> Result<()> {
        let now = snapshot.at;
        if snapshot.memory.total == 0 && snapshot.cpu.per_core.is_empty() {
            return Ok(());
        }
        if self.last_written == 0.0 {
            self.last_written = now;
        }
        if now - self.last_sample >= INTERVAL {
            self.last_sample = now;
            self.samples.push(Point::new(snapshot));
        }
        for culprit in &snapshot.culprits {
            let name = &culprit.group.name;
            if self.last_event.get(name).is_some_and(|at| now - at < EVENT_PAUSE) {
                continue;
            }
            self.last_event.insert(name.clone(), now);
            self.events.push(Event {
                at: now.round() as i64,
                app: name.clone(),
                summary: culprit.summary.clone(),
                severity: culprit.severity,
                cpu: culprit.group.cpu,
                memory: culprit.group.memory as i64,
            });
        }
        if now - self.last_written >= BATCH { self.flush() } else { Ok(()) }
    }

    /// Writes everything that waits, in one go.
    pub fn flush(&mut self) -> Result<()> {
        if self.samples.is_empty() && self.events.is_empty() {
            return Ok(());
        }
        self.last_event.retain(|_, at| self.last_sample - *at < EVENT_PAUSE);
        self.last_written = self.last_sample;
        let written = self.write();
        if written.is_ok() {
            self.samples.clear();
            self.events.clear();
        } else {
            // Opened anew next time.
            self.db = None;
            for extra in [self.samples.len(), self.events.len()].map(|n| n.saturating_sub(MOST_WAITING)) {
                self.samples.drain(..extra.min(self.samples.len()));
                self.events.drain(..extra.min(self.events.len()));
            }
        }
        written
    }

    fn write(&mut self) -> Result<()> {
        let db = match self.db.take() {
            Some(db) => db,
            None => open(&self.path)?,
        };
        let prune = self.last_sample - self.last_pruned >= PRUNE_PAUSE;
        db.transaction(|| {
            // The app may be keeping this history at the same moment. One
            // sample every 15 seconds is enough, whoever took it.
            let mut insert = db.connection().prepare_cached(&format!(
                "INSERT INTO samples({COLUMNS}) SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, \
                 ?15, ?16, ?17, ?18, ?19 WHERE NOT EXISTS (SELECT 1 FROM samples WHERE ts > ?1 - ?20 AND ts < ?1 + ?20)"
            ))?;
            for p in &self.samples {
                insert.execute(params![
                    p.at,
                    format!("{:.4}", p.cpu),
                    format!("{:.4}", p.cpu_user),
                    format!("{:.4}", p.cpu_system),
                    format!("{:.4}", p.memory_share),
                    p.memory_used,
                    p.swap_used,
                    p.pressure as i64,
                    format!("{:.1}", p.down),
                    format!("{:.1}", p.up),
                    format!("{:.1}", p.disk_read),
                    format!("{:.1}", p.disk_write),
                    p.battery.unwrap_or(-1),
                    p.battery_watts.map(|w| format!("{w:.2}")),
                    p.thermal as i64,
                    format!("{:.2}", p.load),
                    p.top_app,
                    p.cpu_celsius.map(|c| format!("{c:.1}")),
                    p.fan_rpm,
                    INTERVAL as i64,
                ])?;
            }
            let mut insert = db.connection().prepare_cached(
                "INSERT INTO events(ts, app_name, summary, severity, cpu_pct, mem_bytes) SELECT ?1, ?2, ?3, ?4, ?5, ?6 \
                 WHERE NOT EXISTS (SELECT 1 FROM events WHERE app_name = ?2 AND ts > ?1 - ?7 AND ts < ?1 + ?7)",
            )?;
            for e in &self.events {
                let cpu = format!("{:.1}", e.cpu);
                insert.execute(params![
                    e.at,
                    e.app,
                    e.summary,
                    e.severity as i64,
                    cpu,
                    e.memory,
                    EVENT_PAUSE as i64
                ])?;
            }
            if prune {
                for (table, kept) in [("samples", SAMPLES_KEPT), ("events", EVENTS_KEPT)] {
                    let before = (self.last_sample - kept).round() as i64;
                    db.connection().execute(&format!("DELETE FROM {table} WHERE ts < ?"), [before])?;
                }
            }
            Ok(())
        })?;
        if prune {
            self.last_pruned = self.last_sample;
        }
        self.db = Some(db);
        Ok(())
    }

    /// What was saved up to `now`, in at most `most` points that keep the
    /// peaks' names. Creates nothing where there's no history yet.
    pub fn points(&self, range: Range, most: usize, now: i64) -> Result<Vec<Point>> {
        let Some(db) = self.reader()? else { return Ok(Vec::new()) };
        // One from an older version, whose next writer adds what's missing.
        let has_sensors = db.connection().prepare("SELECT cpu_temp, fan_rpm FROM samples LIMIT 0").is_ok();
        let columns = if has_sensors { COLUMNS.to_owned() } else { COLUMNS.replace("cpu_temp, fan_rpm", "NULL, NULL") };
        let sql = format!("SELECT {columns} FROM samples WHERE ts >= ? ORDER BY ts");
        let mut statement = db.connection().prepare(&sql)?;
        let rows = statement.query_map([now - range.seconds()], point)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(downsample(rows, most))
    }

    /// The newest first.
    pub fn events(&self, range: Range, most: usize, now: i64) -> Result<Vec<Event>> {
        let Some(db) = self.reader()? else { return Ok(Vec::new()) };
        let mut statement = db.connection().prepare(
            "SELECT ts, app_name, summary, severity, cpu_pct, mem_bytes FROM events
             WHERE ts >= ? ORDER BY ts DESC, id DESC LIMIT ?",
        )?;
        let event = |row: &Row| {
            let severity: i64 = row.get(3)?;
            Ok(Event {
                at: row.get(0)?,
                app: row.get(1)?,
                summary: row.get(2)?,
                severity: if severity >= Severity::Critical as i64 { Severity::Critical } else { Severity::Elevated },
                cpu: row.get(4)?,
                memory: row.get(5)?,
            })
        };
        let rows = statement.query_map(params![now - range.seconds(), most as i64], event)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Load that goes on right now and has for a while, from what a monitor
    /// saved up to moments ago. Without one running, nothing: old load isn't
    /// news.
    pub fn lasting(&self, now: i64) -> Result<Heavy> {
        let points = self.points(Range::Minutes15, usize::MAX, now)?;
        // Samples are written together, so the newest can be that old.
        let fresh = |p: &&Point| (0..=(BATCH + 2.0 * INTERVAL) as i64).contains(&(now - p.at));
        let Some(newest) = points.last().filter(fresh) else { return Ok(Heavy::default()) };
        // One missed sample doesn't end a stretch.
        let starved = points.iter().rev().take_while(|p| p.pressure == Pressure::Critical).map(|p| p.at);
        let memory_is_critical = lasts(starved, newest.at, 2 * INTERVAL as i64 + 1);

        let mut seen: BTreeMap<String, Vec<Event>> = BTreeMap::new();
        for event in self.events(Range::Minutes15, usize::MAX >> 1, now)? {
            seen.entry(event.app.clone()).or_default().push(event);
        }
        let apps = seen.into_iter().filter_map(|(name, events)| {
            // An app over the line is noted once a minute, so these follow
            // each other for as long as it stays there.
            let critical = events.iter().take_while(|e| e.severity == Severity::Critical).map(|e| e.at);
            let what = strain(&events[0].summary, newest)?;
            lasts(critical, newest.at, (EVENT_PAUSE + 2.0 * INTERVAL) as i64).then(|| HeavyApp {
                id: name.clone(),
                name,
                what,
            })
        });
        Ok(Heavy { apps: apps.collect(), memory_is_critical })
    }

    fn reader(&self) -> Result<Option<IndexDb>> {
        if !paths::native(&self.path).exists() {
            return Ok(None);
        }
        let db = IndexDb::open(&self.path, Mode::Read)?;
        Ok(Some(db).filter(|db| db.table_exists("samples").is_ok_and(|exists| exists)))
    }

    pub fn clear(&mut self) -> Result<()> {
        *self = Self::at(&self.path);
        for end in ["", "-wal", "-shm"] {
            match std::fs::remove_file(paths::native(&format!("{}{end}", self.path))) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }
}

/// Whether times, newest first, reach from `until` far enough back with no
/// gap over `gap` seconds.
fn lasts(times: impl Iterator<Item = i64>, until: i64, gap: i64) -> bool {
    let mut since = until;
    for time in times {
        if since - time > gap {
            break;
        }
        since = since.min(time);
    }
    until - since >= SustainedLoad::SECONDS as i64
}

/// How an app wore the computer down, from what was noted: "145% CPU",
/// "145% · 9.2 GB" or "9.2 GB (28%)". None for memory while none is short,
/// which hurts nobody.
fn strain(summary: &str, at: &Point) -> Option<&'static str> {
    let kind = if summary.contains(" · ") {
        Kind::CpuAndMemory
    } else if !summary.ends_with("% CPU") {
        if at.pressure == Pressure::Normal {
            return None;
        }
        Kind::MemoryPressure
    } else if at.thermal >= ThermalLevel::Serious {
        Kind::Heat
    } else {
        Kind::Cpu
    };
    Some(kind.strain())
}

fn open(path: &str) -> Result<IndexDb> {
    if let Some(folder) = paths::parent(path) {
        std::fs::create_dir_all(paths::native(folder))?;
    }
    let db = IndexDb::open(path, Mode::Store)?;
    db.exec(TABLES)?;
    // Files from before sensors were kept.
    for column in ["cpu_temp REAL", "fan_rpm INTEGER"] {
        let _ = db.exec(&format!("ALTER TABLE samples ADD COLUMN {column};"));
    }
    Ok(db)
}

impl Point {
    fn new(s: &Snapshot) -> Self {
        let top = s.culprits.first().map(|c| &c.group).or(s.groups.first());
        Self {
            at: s.at.round() as i64,
            cpu: s.cpu.total,
            cpu_user: s.cpu.user,
            cpu_system: s.cpu.system,
            memory_share: s.memory.used_share(),
            memory_used: s.memory.used as i64,
            swap_used: s.memory.swap_used as i64,
            pressure: s.memory.pressure,
            down: s.network.down,
            up: s.network.up,
            disk_read: s.disk.read,
            disk_write: s.disk.write,
            battery: s.battery.map(|b| b.percent),
            battery_watts: s.battery.and_then(|b| b.watts),
            thermal: s.thermal_state,
            load: s.cpu.load.map_or(0.0, |l| l[0]),
            top_app: top.map(|g| g.name.clone()),
            cpu_celsius: s.thermals.cpu(),
            fan_rpm: s.thermals.fastest_fan(),
        }
    }
}

fn point(row: &Row) -> rusqlite::Result<Point> {
    let battery: i64 = row.get(12)?;
    Ok(Point {
        at: row.get(0)?,
        cpu: row.get(1)?,
        cpu_user: row.get(2)?,
        cpu_system: row.get(3)?,
        memory_share: row.get(4)?,
        memory_used: row.get(5)?,
        swap_used: row.get(6)?,
        pressure: Pressure::from_level(row.get(7)?),
        down: row.get(8)?,
        up: row.get(9)?,
        disk_read: row.get(10)?,
        disk_write: row.get(11)?,
        battery: (battery >= 0).then_some(battery),
        battery_watts: row.get(13)?,
        thermal: ThermalLevel::from_level(row.get(14)?),
        load: row.get(15)?,
        top_app: row.get(16)?,
        cpu_celsius: row.get(17)?,
        fan_rpm: row.get(18)?,
    })
}

/// Averages over even stretches. The app named is the one at the peak.
fn downsample(rows: Vec<Point>, most: usize) -> Vec<Point> {
    if rows.len() <= most || most <= 2 {
        return rows;
    }
    let size = rows.len() as f64 / most as f64;
    (0..most)
        .filter_map(|i| {
            let end = (((i + 1) as f64 * size) as usize).min(rows.len());
            let part = rows.get((i as f64 * size) as usize..end).filter(|p| !p.is_empty())?;
            let mean = |value: fn(&Point) -> f64| part.iter().map(value).sum::<f64>() / part.len() as f64;
            let known = |value: fn(&Point) -> Option<f64>| {
                let values: Vec<f64> = part.iter().filter_map(value).collect();
                (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
            };
            let peak = part.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu))?;
            Some(Point {
                at: part[part.len() / 2].at,
                cpu: mean(|p| p.cpu),
                cpu_user: mean(|p| p.cpu_user),
                cpu_system: mean(|p| p.cpu_system),
                memory_share: mean(|p| p.memory_share),
                memory_used: mean(|p| p.memory_used as f64) as i64,
                swap_used: mean(|p| p.swap_used as f64) as i64,
                pressure: part.iter().map(|p| p.pressure).max()?,
                down: mean(|p| p.down),
                up: mean(|p| p.up),
                disk_read: mean(|p| p.disk_read),
                disk_write: mean(|p| p.disk_write),
                battery: known(|p| p.battery.map(|b| b as f64)).map(|b| b.round() as i64),
                battery_watts: known(|p| p.battery_watts),
                thermal: part.iter().map(|p| p.thermal).max()?,
                load: mean(|p| p.load),
                top_app: peak.top_app.clone(),
                cpu_celsius: known(|p| p.cpu_celsius),
                fan_rpm: known(|p| p.fan_rpm.map(|r| r as f64)).map(|r| r.round() as i64),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::groups::{Culprit, Group, Kind};
    use super::super::snapshot::{Battery, Cpu, Memory};
    use super::*;

    const START: f64 = 1_760_000_000.0;

    fn snapshot(second: f64, cpu: f64, heavy: bool) -> Snapshot {
        let group = Group { name: "Xcode".into(), cpu: 145.0, memory: 5_000_000_000, ..Group::default() };
        let culprit =
            Culprit { group: group.clone(), severity: Severity::Critical, kind: Kind::Cpu, summary: "145% CPU".into() };
        Snapshot {
            at: START + second,
            cpu: Cpu { total: cpu, per_core: vec![0.5], load: Some([3.2, 1.0, 1.0]), ..Cpu::default() },
            memory: Memory { total: 16 << 30, used: 10 << 30, ..Memory::default() },
            battery: Some(Battery { percent: 82, watts: Some(-7.126), ..Battery::default() }),
            groups: vec![group],
            culprits: if heavy { vec![culprit] } else { Vec::new() },
            ..Snapshot::default()
        }
    }

    fn store() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = paths::from_native(&dir.path().join("monitor-history.sqlite")).unwrap();
        (dir, path)
    }

    #[test]
    fn keeps_samples_and_what_stood_out() {
        let (_dir, path) = store();
        let mut history = History::at(&path);
        for i in 0..10 {
            history.record(&snapshot(f64::from(i * 30), 0.2 + f64::from(i) * 0.05, i == 5)).unwrap();
        }
        history.flush().unwrap();
        let now = START as i64 + 350;
        let points = history.points(Range::Minutes15, 100, now).unwrap();
        assert_eq!((points.len(), points[5].top_app.as_deref()), (10, Some("Xcode")));
        assert_eq!((points[0].battery, points[0].battery_watts), (Some(82), Some(-7.13)));
        assert_eq!((points[0].cpu_celsius, points[0].fan_rpm, points[0].load), (None, None, 3.2));

        let few = history.points(Range::Minutes15, 4, now).unwrap();
        assert_eq!(few.len(), 4);
        assert!((few[0].cpu - 0.225).abs() < 1e-9);

        let events = history.events(Range::Minutes15, 40, now).unwrap();
        assert_eq!((events.len(), events[0].app.as_str(), events[0].severity), (1, "Xcode", Severity::Critical));

        history.clear().unwrap();
        assert!(history.points(Range::Week, 140, now).unwrap().is_empty());
        assert!(history.events(Range::Week, 40, now).unwrap().is_empty());
        assert!(!std::path::Path::new(&path).exists(), "looking creates nothing");
    }

    #[test]
    fn writes_seldom_and_all_at_once() {
        let (_dir, path) = store();
        let mut history = History::at(&path);
        for second in 0..120 {
            history.record(&snapshot(f64::from(second), 0.5, true)).unwrap();
        }
        assert!(!std::path::Path::new(&path).exists(), "nothing yet");
        history.record(&snapshot(120.0, 0.5, true)).unwrap();
        let now = START as i64 + 120;
        let points = history.points(Range::Hour, 140, now).unwrap();
        assert_eq!(
            points.iter().map(|p| p.at - START as i64).collect::<Vec<_>>(),
            [0, 15, 30, 45, 60, 75, 90, 105, 120]
        );
        assert_eq!(history.events(Range::Hour, 40, now).unwrap().len(), 3, "once a minute for each app");
    }

    #[test]
    fn shares_the_file_with_another_writer_and_drops_what_is_old() {
        let (_dir, path) = store();
        let (mut app, mut own) = (History::at(&path), History::at(&path));
        app.record(&snapshot(-8.0 * DAY, 0.1, false)).unwrap();
        app.record(&snapshot(0.0, 0.1, false)).unwrap();
        app.flush().unwrap();
        own.record(&snapshot(7.0, 0.9, false)).unwrap();
        own.record(&snapshot(22.0, 0.9, false)).unwrap();
        own.flush().unwrap();
        let points = own.points(Range::Week, 140, START as i64 + 30).unwrap();
        assert_eq!(points.iter().map(|p| p.at - START as i64).collect::<Vec<_>>(), [0, 22]);
        let all: i64 =
            open(&path).unwrap().connection().query_row("SELECT count(*) FROM samples", [], |r| r.get(0)).unwrap();
        assert_eq!(all, 2, "nothing older than a week");
    }

    #[test]
    fn two_watchers_note_an_app_once() {
        let (_dir, path) = store();
        let (mut one, mut other) = (History::at(&path), History::at(&path));
        for second in 0..=120 {
            one.record(&snapshot(f64::from(second), 0.5, true)).unwrap();
            other.record(&snapshot(f64::from(second) + 0.4, 0.5, true)).unwrap();
        }
        one.flush().unwrap();
        other.flush().unwrap();
        let events = one.events(Range::Hour, 40, START as i64 + 130).unwrap();
        assert_eq!(events.iter().map(|e| e.at - START as i64).collect::<Vec<_>>(), [120, 60, 0]);
    }

    #[test]
    fn older_files_gain_the_new_columns() {
        let (_dir, path) = store();
        let old = TABLES.replace(",\n        cpu_temp REAL,\n        fan_rpm INTEGER", "");
        assert!(!old.contains("cpu_temp"));
        let db = IndexDb::open(&path, Mode::Store).unwrap();
        db.exec(&old).unwrap();
        db.exec("INSERT INTO samples VALUES (1759999990, 0.5, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, -1, NULL, 0, 0, NULL)")
            .unwrap();
        db.close().unwrap();
        let mut history = History::at(&path);
        let points = history.points(Range::Hour, 140, START as i64).unwrap();
        assert_eq!((points[0].pressure, points[0].battery), (Pressure::Warning, None));
        history.record(&snapshot(60.0, 0.5, false)).unwrap();
        history.flush().unwrap();
        assert_eq!(history.points(Range::Hour, 140, START as i64 + 60).unwrap().len(), 2);
    }

    fn heavy(at: f64, kind: Kind, summary: &str, pressure: Pressure) -> Snapshot {
        let mut snapshot = snapshot(at, 0.9, true);
        snapshot.memory.pressure = pressure;
        for culprit in &mut snapshot.culprits {
            (culprit.kind, culprit.summary) = (kind, summary.into());
        }
        snapshot
    }

    #[test]
    fn load_that_lasts_is_read_back_and_a_spike_is_not() {
        let after = |seconds: i32, gap: std::ops::Range<i32>, summary: &str, pressure| {
            let (_dir, path) = store();
            let mut history = History::at(&path);
            for second in (0..=seconds).step_by(5).filter(|s| !gap.contains(s)) {
                history.record(&heavy(f64::from(second), Kind::Cpu, summary, pressure)).unwrap();
            }
            history.flush().unwrap();
            let end = START as i64 + i64::from(seconds);
            (history.lasting(end + 60).unwrap(), history.lasting(end + 600).unwrap())
        };
        let (now, later) = after(300, 0..0, "145% CPU", Pressure::Normal);
        assert_eq!((now.apps.len(), now.apps[0].name.as_str()), (1, "Xcode"));
        assert_eq!((now.apps[0].what, now.memory_is_critical), ("used a lot of processor time", false));
        assert_eq!(later, Heavy::default(), "no monitor runs any more");
        assert_eq!(after(60, 0..0, "145% CPU", Pressure::Critical).0, Heavy::default(), "a spike");
        assert_eq!(after(300, 50..240, "145% CPU", Pressure::Critical).0, Heavy::default(), "a break starts over");
        assert_eq!(after(300, 0..0, "9.2 GB (40%)", Pressure::Normal).0, Heavy::default(), "none is short");
        let (starved, _) = after(300, 0..0, "9.2 GB (40%)", Pressure::Critical);
        assert!(starved.memory_is_critical && starved.apps[0].what == "used most of the memory");
        assert_eq!(History::at("/no/such/history").lasting(0).unwrap(), Heavy::default());
    }
}
