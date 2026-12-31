//! Builds and maintains an index. A port of `ScanEngine.swift`.
//!
//! What reaches the disk: a full scan writes one new index, in order, once.
//! An update writes only the rows that changed.

mod after;
mod lock;
#[cfg(test)]
mod tests;
mod update;

use std::collections::BTreeSet;
use std::time::Duration;

pub use after::{after_cleanup, after_put_back};
pub use lock::IndexLock;
pub use update::{MAX_CHANGES, REPLAY_LIMIT, Replay};

use crate::changelog::{self, trimmed};
use crate::error::FullScanReason;
use crate::exclusions::Exclusions;
use crate::files::LARGE_FILE_THRESHOLD;
use crate::index::{IndexDb, LARGE_FILES_KEY, Mode, SCHEMA_VERSION};
use crate::preferences::Preferences;
use crate::sync::{CancelFlag, unix_now_f64};
use crate::volumes::{self, MountedVolume};
use crate::walker::{Threads, WalkNode, WalkOptions, WalkProgress, walk};
use crate::{Error, Result, paths, platform, walker};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanStatus {
    pub title: String,
    pub walk: Option<WalkProgress>,
}

impl ScanStatus {
    fn titled(title: impl Into<String>) -> Self {
        Self { title: title.into(), walk: None }
    }
}

/// How a scan talks to whoever started it.
pub struct Job<'a> {
    pub report: &'a (dyn Fn(ScanStatus) + Sync),
    pub cancel: CancelFlag,
    /// Wait for another process that is writing the index, rather than
    /// failing with `Error::Busy`.
    pub wait: bool,
    /// How long to wait at most; None is about as long as a full scan, or a
    /// minute after a cleanup.
    pub patience: Option<Duration>,
    pub threads: Threads,
}

impl Default for Job<'_> {
    fn default() -> Self {
        Self { report: &|_| {}, cancel: CancelFlag::new(), wait: true, patience: None, threads: Threads::Auto }
    }
}

/// One index and the volume it measures.
#[derive(Debug, Clone)]
pub struct IndexTarget {
    /// The SQLite file.
    pub index: String,
    /// Where walks start, and the name of the index's root row.
    pub root: String,
    pub device: u64,
    /// Set for every volume but the startup disk.
    pub volume: Option<MountedVolume>,
    pub excluded: Exclusions,
}

impl IndexTarget {
    pub fn startup(preferences: &Preferences) -> Result<Self> {
        let root = paths::volume_root().to_owned();
        let device = walker::device(&root).ok_or_else(|| Error::other(format!("can't read {root}")))?;
        Ok(Self { index: paths::index(), root, device, volume: None, excluded: preferences.exclusions() })
    }

    pub fn volume(volume: MountedVolume, preferences: &Preferences) -> Option<Self> {
        Some(Self {
            index: paths::volume_index(&volume.id)?,
            root: volume.path.clone(),
            device: volume.device,
            excluded: Exclusions::on_drive(&volume.path, &preferences.excluded_folders),
            volume: Some(volume),
        })
    }

    pub fn is_startup(&self) -> bool {
        self.volume.is_none()
    }

    /// Title while walking the whole volume.
    pub fn scan_title(&self) -> String {
        self.volume.as_ref().map_or("Scanning disk".into(), |v| format!("Scanning {}", v.name))
    }

    /// Display path → path in this index. Other volumes' are the same both ways.
    pub fn on_volume(&self, display: &str) -> String {
        if self.is_startup() { paths::on_volume(display) } else { display.to_owned() }
    }

    pub fn display(&self, path: &str) -> String {
        if self.is_startup() { paths::display(path) } else { path.to_owned() }
    }

    /// Other partitions the startup disk's index covers. On Linux /home is
    /// often one, and an index without it would miss what people look for.
    fn also(&self) -> Vec<u64> {
        if self.is_startup() { home_partition(self.device).into_iter().collect() } else { Vec::new() }
    }

    /// A drive unplugged mid-walk leaves every folder unreadable, which
    /// would look like a finished scan of an empty drive. Checked before
    /// anything is saved.
    fn check_still_mounted(&self) -> Result<()> {
        let Some(volume) = &self.volume else { return Ok(()) };
        let same_device = walker::device(&self.root) == Some(self.device);
        // Not every file system has an identifier to compare.
        let same_volume = volumes::identifier(&self.root).is_none_or(|id| id == volume.id);
        if same_device && same_volume { Ok(()) } else { Err(Error::VolumeGone(volume.name.clone())) }
    }

    fn walk(
        &self,
        path: &str,
        excluded: &Exclusions,
        links: Option<&walker::HardLinks>,
        job: &Job,
        progress: &(dyn Fn(WalkProgress) + Sync),
        emit: impl FnMut(WalkNode) -> Result<()>,
    ) -> Result<()> {
        let options = WalkOptions {
            skip: excluded,
            large_files: LARGE_FILE_THRESHOLD,
            threads: job.threads,
            cancelled: &|| job.cancel.is_set(),
            progress,
            links,
            odd_dates: None,
            also: &self.also(),
        };
        walk(path, &options, emit)
    }
}

/// The home folder's device, when it's a local one besides the startup disk's.
fn home_partition(startup: u64) -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    walker::device(paths::home()).filter(|d| *d != startup && is_local_disk(paths::home()))
}

/// What's taken on every partition the startup disk's index covers.
/// `status::capacity` is about the one with people's files alone.
pub fn used_space() -> Option<i64> {
    let used = |path: &str| platform::capacity(path).map(|c| c.total - c.free);
    let root = if cfg!(target_os = "macos") { "/" } else { paths::volume_root() };
    let home = paths::home();
    let apart = walker::device(root).and_then(home_partition).is_some() && !shares_space(root, home);
    Some(used(root)? + if apart { used(home)? } else { 0 })
}

/// Btrfs subvolumes have devices of their own on one partition.
#[cfg(target_os = "linux")]
fn shares_space(a: &str, b: &str) -> bool {
    use crate::platform::linux::{mount_of, mounts};
    let mounts = mounts();
    let source = |path: &str| mount_of(&paths::canonical(path), &mounts).map(|m| m.source.as_str());
    source(a) == source(b)
}

#[cfg(not(target_os = "linux"))]
fn shares_space(_: &str, _: &str) -> bool {
    true
}

#[cfg(target_os = "linux")]
fn is_local_disk(path: &str) -> bool {
    use crate::platform::linux::{mount_of, mounts};
    let mounts = mounts();
    mount_of(&paths::canonical(path), &mounts)
        .is_some_and(|m| m.source.starts_with("/dev/") || matches!(m.fs_type.as_str(), "zfs" | "bcachefs"))
}

#[cfg(not(target_os = "linux"))]
fn is_local_disk(_: &str) -> bool {
    true
}

// MARK: Full scan

/// Measures the whole volume; returns how many folders. Builds a new file
/// beside the index and swaps it in only once it's complete and on disk, so
/// the index is never missing, half-written or mixed with another build.
pub fn full_scan(target: &IndexTarget, job: &Job) -> Result<usize> {
    let lock = IndexLock::acquire(&target.index, job)?;
    // Under the lock no other build is running: whatever is left was
    // abandoned by a scan that crashed or was killed.
    remove_abandoned_builds(&target.index);
    let building = format!("{}.building-{}", target.index, std::process::id());
    let result = build(target, &building, job);
    if result.is_err() {
        remove_with_companions(&building);
    }
    drop(lock);
    result
}

fn build(target: &IndexTarget, building: &str, job: &Job) -> Result<usize> {
    // Taken before walking, so changes made during the walk are replayed by
    // the next update.
    let start_event = changelog::current_event();
    let db = IndexDb::open(building, Mode::Build)?;
    let title = target.scan_title();
    let mut folders = 0;
    db.exec("BEGIN")?;
    target.walk(
        &target.root,
        &target.excluded,
        None,
        job,
        &|walk| (job.report)(ScanStatus { title: title.clone(), walk: Some(walk) }),
        |node| {
            // Ids count up from the root, so rows are only ever appended.
            let parent = (node.parent >= 0).then_some(node.parent + 1);
            db.upsert(node.local + 1, parent, &node.name, &node, true)?;
            folders += 1;
            if folders % 50_000 == 0 {
                db.exec("COMMIT; BEGIN")?;
                if job.cancel.is_set() {
                    return Err(Error::Cancelled);
                }
            }
            Ok(())
        },
    )?;
    db.exec("COMMIT")?;
    target.check_still_mounted()?;
    crate::platform::release_freed_memory();
    (job.report)(ScanStatus::titled("Saving index"));
    db.create_indexes()?;
    save_checkpoint(&db, target, start_event)?;
    db.set_meta(LARGE_FILES_KEY, &LARGE_FILE_THRESHOLD.to_string())?;
    target.check_still_mounted()?;
    db.close()?;
    crate::platform::release_freed_memory();
    publish(building, &target.index)?;
    Ok(folders)
}

fn remove_abandoned_builds(index: &str) {
    let Some(folder) = paths::parent(index) else { return };
    let prefix = format!("{}.building", paths::name(index));
    for entry in std::fs::read_dir(paths::native(folder)).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn remove_with_companions(path: &str) {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let _ = std::fs::remove_file(paths::native(&format!("{path}{suffix}")));
    }
}

/// Replaces `index` with `building` in one step. Connections still open on
/// the old file keep reading it until they reopen.
fn publish(building: &str, index: &str) -> Result<()> {
    // Written without a journal: on disk before it replaces anything.
    // (`sync_all` is F_FULLFSYNC on macOS.)
    std::fs::OpenOptions::new().write(true).open(paths::native(building))?.sync_all()?;
    let mut attempts = 0;
    loop {
        match std::fs::rename(paths::native(building), paths::native(index)) {
            Ok(()) => break,
            // Windows won't replace a file someone is reading just now.
            Err(_) if cfg!(windows) && attempts < 50 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => return Err(e.into()),
        }
    }
    // The old file's log isn't the new one's: SQLite would replay it.
    for suffix in ["-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(paths::native(&format!("{index}{suffix}")));
    }
    #[cfg(unix)]
    if let Some(folder) = paths::parent(index).and_then(|f| std::fs::File::open(f).ok()) {
        let _ = folder.sync_all();
    }
    Ok(())
}

fn save_checkpoint(db: &IndexDb, target: &IndexTarget, event: u64) -> Result<()> {
    db.set_meta("excluded", &target.excluded.fingerprint())?;
    db.set_meta("eventId", &event.to_string())?;
    db.set_meta("volume", &changelog::log_id(target.device).unwrap_or_default())?;
    db.set_meta("scannedAt", &unix_now_f64().to_string())?;
    db.set_meta("schema", SCHEMA_VERSION)?;
    // What the volume list shows while the drive is unplugged.
    if let Some(volume) = &target.volume {
        let flag = |on: bool| if on { "1" } else { "0" };
        db.set_meta("mountPath", &volume.path)?;
        db.set_meta("volumeName", &volume.name)?;
        db.set_meta("format", &volume.format)?;
        db.set_meta("journaled", flag(volume.is_journaled))?;
        db.set_meta("removable", flag(volume.is_removable))?;
        db.set_meta("totalBytes", &volume.total.to_string())?;
    }
    Ok(())
}

// MARK: Keeping it current

/// Rechecks only the folders the change log reports. Fails with
/// `NeedsFullScan` when there's no usable history.
pub fn update(target: &IndexTarget, job: &Job) -> Result<usize> {
    update::update(target, job, &mut |request, progress| changelog::replay(request, Default::default(), progress))
}

/// `update` with the change log supplied by the caller.
pub fn update_with(target: &IndexTarget, job: &Job, replay: &mut Replay) -> Result<usize> {
    update::update(target, job, replay)
}

/// What bringing an index up to date took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refreshed {
    /// Folders rechecked from the change log.
    Updated(usize),
    /// Folders measured, and why the log wasn't enough.
    Scanned(usize, FullScanReason),
}

/// Whether an app that stays open should update its index now, given the
/// seconds since the last time and how far free space has moved. An update
/// is cheap but wakes the disk, so a quiet one is left alone for longer.
pub fn is_update_due(age: i64, free_change: i64) -> bool {
    const BIG_CHANGE: u64 = 1 << 30;
    age >= 5 * 60 && (free_change.unsigned_abs() >= BIG_CHANGE || age >= 30 * 60)
}

/// `update`, or a full scan when that isn't possible.
pub fn refresh(target: &IndexTarget, job: &Job) -> Result<Refreshed> {
    match update(target, job) {
        Ok(count) => Ok(Refreshed::Updated(count)),
        Err(Error::NeedsFullScan(reason)) => Ok(Refreshed::Scanned(full_scan(target, job)?, reason)),
        Err(error) => Err(error),
    }
}

/// Rewalks the given folders (index paths): locked ones after access was
/// granted, or ones that were just cleaned. Those that no longer exist are
/// dropped from their parent.
pub fn rescan(target: &IndexTarget, folders: &[String], title: &str, job: &Job) -> Result<()> {
    update::rescan(target, folders, title, job)
}

/// Remeasures display paths after a cleanup, each in the index of the
/// volume it's on; volumes without an index are skipped. Returns what went
/// wrong, so the caller can say the index is behind.
pub fn remeasure(display: &[String], volumes: &[MountedVolume], preferences: &Preferences, job: &Job) -> Vec<Error> {
    let unique: BTreeSet<&str> = display.iter().map(|p| trimmed(p)).collect();
    let mut startup = Vec::new();
    let mut others: Vec<(&MountedVolume, Vec<String>)> = Vec::new();
    for path in unique {
        let volume =
            volumes.iter().filter(|v| path == v.path || paths::is_inside(path, &v.path)).max_by_key(|v| v.path.len());
        match volume {
            Some(volume) => match others.iter_mut().find(|(v, _)| v.id == volume.id) {
                Some((_, list)) => list.push(path.to_owned()),
                None => others.push((volume, vec![path.to_owned()])),
            },
            None if cfg!(target_os = "macos") && path.starts_with("/Volumes/") => {}
            None => startup.push(paths::on_volume(path)),
        }
    }
    let mut errors = Vec::new();
    let mut attempt = |target: Result<IndexTarget>, folders: &[String]| {
        let result = target.and_then(|target| {
            let exists = std::path::Path::new(&target.index).exists();
            if exists { rescan(&target, folders, "Measuring", job) } else { Ok(()) }
        });
        errors.extend(result.err());
    };
    if !startup.is_empty() {
        attempt(IndexTarget::startup(preferences), &startup);
    }
    for (volume, folders) in others {
        if let Some(target) = IndexTarget::volume(volume.clone(), preferences) {
            attempt(Ok(target), &folders);
        }
    }
    errors
}

/// Subtrees measured by another process, as root: what the user couldn't read.
pub fn graft(target: &IndexTarget, results: &[(String, Vec<WalkNode>)], job: &Job) -> Result<()> {
    update::graft(target, results, job)
}

/// A volume that came back under another name ("/Volumes/Drive 1") keeps
/// its index: only the root row's name changes. Skipped while another
/// process holds the index.
pub fn adopt(target: &IndexTarget) -> Result<()> {
    if target.is_startup() || !std::path::Path::new(&target.index).exists() {
        return Ok(());
    }
    let named = |db: &IndexDb| Ok::<_, Error>(db.root()?.is_some_and(|r| r.name != target.root));
    if !named(&IndexDb::open(&target.index, Mode::Read)?)? {
        return Ok(());
    }
    let _lock = match IndexLock::acquire(&target.index, &Job { wait: false, ..Default::default() }) {
        Err(Error::Busy) => return Ok(()),
        lock => lock?,
    };
    adopt_in(&IndexDb::open(&target.index, Mode::Write)?, target)
}

fn adopt_in(db: &IndexDb, target: &IndexTarget) -> Result<()> {
    let Some(root) = db.root()?.filter(|r| r.name != target.root) else { return Ok(()) };
    db.set_name(root.id, &target.root)?;
    db.set_meta("mountPath", &target.root)
}
