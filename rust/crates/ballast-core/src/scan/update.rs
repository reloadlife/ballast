use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::time::Duration;

use super::*;
use crate::changelog::{Accumulator, Change, Outcome, Request};
use crate::index::{COMPATIBLE_SCHEMAS, Located};
use crate::sync::Throttle;
use crate::walker::HardLinks;

/// More distinct changed folders than this and a full walk is cheaper.
pub const MAX_CHANGES: usize = 60_000;
/// Where the replay stops counting. Above `MAX_CHANGES`, because folders
/// inside one rechecked recursively still collapse after the replay.
pub const REPLAY_LIMIT: usize = MAX_CHANGES * 2;

/// Reads the change log; tests pass their own.
pub type Replay<'a> = dyn FnMut(Request, &mut dyn FnMut(usize)) -> Outcome + 'a;

fn needs(reason: FullScanReason) -> Error {
    Error::NeedsFullScan(reason)
}

pub(super) fn update(target: &IndexTarget, job: &Job, replay: &mut Replay) -> Result<usize> {
    if !std::path::Path::new(&target.index).exists() {
        return Err(needs(FullScanReason::NoIndex));
    }
    if target.volume.as_ref().is_some_and(|v| !v.is_journaled) {
        return Err(needs(FullScanReason::NotJournaled));
    }
    let _lock = IndexLock::acquire(&target.index, job)?;
    match locked(target, job, replay) {
        Err(error) if error.is_corruption() => Err(needs(FullScanReason::CorruptIndex)),
        Err(error) if error.is_index_io_error() => {
            target.check_still_mounted()?;
            // Transient after sleep, or a swapped index file: checkpoint on a
            // fresh connection and try once more.
            std::thread::sleep(Duration::from_millis(200));
            if let Ok(db) = IndexDb::open(&target.index, Mode::Write) {
                let _ = db.exec("PRAGMA wal_checkpoint(TRUNCATE);");
            }
            match locked(target, job, replay) {
                Err(error) if error.is_corruption() || error.is_index_io_error() => {
                    target.check_still_mounted()?;
                    Err(needs(FullScanReason::CorruptIndex))
                }
                result => result,
            }
        }
        result => result,
    }
}

fn locked(target: &IndexTarget, job: &Job, replay: &mut Replay) -> Result<usize> {
    let throttle = Throttle::default();
    let send = |status: ScanStatus| {
        if throttle.ready() {
            (job.report)(status);
        }
    };
    let db = IndexDb::open(&target.index, Mode::Write)?;
    let log = changelog::log_id(target.device);
    // Schema first: older layouts fail on the row queries below.
    if !db.meta("schema")?.is_some_and(|s| COMPATIBLE_SCHEMAS.contains(&s.as_str())) {
        return Err(needs(FullScanReason::OutdatedSchema));
    }
    if db.root()?.is_none() {
        return Err(needs(FullScanReason::NoRoot));
    }
    let since: u64 =
        db.meta("eventId")?.and_then(|e| e.parse().ok()).ok_or_else(|| needs(FullScanReason::NoCheckpoint))?;
    if !target.is_startup() && log.is_none() && changelog::AVAILABLE {
        return Err(needs(FullScanReason::NoHistory));
    }
    // Saved as "" when the volume had no log.
    if db.meta("volume")? != Some(log.unwrap_or_default()) {
        return Err(needs(FullScanReason::HistoryReset));
    }
    if !target.is_startup() {
        adopt_in(&db, target)?;
    }

    send(ScanStatus::titled("Reading change log"));
    let now = changelog::current_event();
    let request = Request {
        root: &target.root,
        device: target.volume.as_ref().map(|_| target.device),
        since,
        accumulator: Accumulator::new(REPLAY_LIMIT, |raw| filter(target, raw)),
    };
    let changes = match replay(request, &mut |events| {
        send(ScanStatus::titled(format!("Reading change log ({events} events)")));
    }) {
        Outcome::Changes(changes) => changes,
        Outcome::TooMany(_) => return Err(needs(FullScanReason::TooManyChanges)),
        Outcome::HistoryLost => return Err(needs(FullScanReason::HistoryLost)),
        Outcome::TimedOut { .. } => return Err(needs(FullScanReason::ReplayTimedOut)),
        Outcome::Unavailable if changelog::AVAILABLE => return Err(needs(FullScanReason::ReplayUnavailable)),
        Outcome::Unavailable => return Err(needs(FullScanReason::NotJournaled)),
    };

    let (mut deep, mut shallow) = plan(&changes, target);
    if deep.contains(&target.root) {
        // The log lost track somewhere below the root without saying where.
        // Every top-level folder is rechecked in place instead of
        // rebuilding: the index stays usable and the work can be cancelled.
        deep = top_level_folders(target);
        shallow = vec![target.root.clone()];
    }
    if deep.len() + shallow.len() > MAX_CHANGES {
        return Err(needs(FullScanReason::TooManyChanges));
    }
    // Folders excluded or included since the index was saved: re-listing
    // each one's parent drops or walks it, so sizes match the list.
    let before = Exclusions::from_fingerprint(&db.meta("excluded")?.unwrap_or_default());
    let toggled: BTreeSet<String> = before
        .paths()
        .symmetric_difference(target.excluded.paths())
        .filter(|p| paths::is_inside(p, &target.root))
        .filter_map(|p| paths::parent(p).map(str::to_owned))
        .collect();

    let updater = Updater::new(&db, target, target.excluded.clone(), job);
    // Deep first: a folder measured once isn't measured again, so a rewalk
    // must not come after a re-listing.
    let work: Vec<(String, bool)> = deep
        .into_iter()
        .map(|p| (p, true))
        .chain(toggled.into_iter().map(|p| (p, false)))
        .chain(shallow.into_iter().map(|p| (p, false)))
        .collect();
    let total = work.len();
    db.transaction(|| {
        for (i, (path, deep)) in work.iter().enumerate() {
            if job.cancel.is_set() {
                return Err(Error::Cancelled);
            }
            updater.step(path, *deep, format!("Updating {} of {total} changed folders", i + 1), &send)?;
        }
        target.check_still_mounted()?;
        save_checkpoint(&db, target, now)
    })?;
    Ok(total)
}

pub(super) fn rescan(target: &IndexTarget, folders: &[String], title: &str, job: &Job) -> Result<()> {
    // A cleanup shouldn't sit behind a whole scan: the change log catches
    // the next update up on whatever this leaves out.
    let limit = if job.wait { Duration::from_secs(60) } else { Duration::ZERO };
    let _lock = IndexLock::acquire_within(&target.index, job, limit)?;
    let throttle = Throttle::default();
    let send = |status: ScanStatus| {
        if throttle.ready() {
            (job.report)(status);
        }
    };
    let db = IndexDb::open(&target.index, Mode::Write)?;
    let updater = Updater::saved(&db, target, job)?;
    // Sorted, so a folder comes before the ones inside it.
    let mut folders = folders.to_vec();
    folders.sort();
    db.transaction(|| {
        for (i, path) in folders.iter().enumerate() {
            if job.cancel.is_set() {
                return Err(Error::Cancelled);
            }
            updater.step(path, true, format!("{title} {} of {}", i + 1, folders.len()), &send)?;
        }
        target.check_still_mounted()
    })
}

pub(super) fn graft(target: &IndexTarget, results: &[(String, Vec<WalkNode>)], job: &Job) -> Result<()> {
    let _lock = IndexLock::acquire(&target.index, job)?;
    let db = IndexDb::open(&target.index, Mode::Write)?;
    let updater = Updater::saved(&db, target, job)?;
    db.transaction(|| {
        for (path, nodes) in results {
            if let Some(found) = db.locate(path)?.pop().filter(|l| l.path == *path)
                && !nodes.is_empty()
            {
                updater.replace(&found, |emit| nodes.iter().cloned().try_for_each(emit))?;
            }
        }
        Ok(())
    })
}

/// Raw event path → index path of a folder inside the target and not
/// excluded, or None.
pub(super) fn filter(target: &IndexTarget, raw: &str) -> Option<String> {
    let path = target.on_volume(trimmed(raw));
    let inside = path == target.root || paths::is_inside(&path, &target.root);
    (inside && !target.excluded.covers(&path)).then_some(path)
}

/// The root's folders on its own volume, excluded ones left out.
fn top_level_folders(target: &IndexTarget) -> Vec<String> {
    let mut folders: Vec<String> = std::fs::read_dir(paths::native(&target.root))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .map(|name| paths::join(&target.root, &name))
        .filter(|p| walker::device(p) == Some(target.device) && !target.excluded.contains(p))
        .collect();
    folders.sort();
    folders
}

/// Drops changes already covered by a recursive recheck above them.
pub(super) fn plan(changes: &[Change], target: &IndexTarget) -> (Vec<String>, Vec<String>) {
    let mut deep = BTreeSet::new();
    let mut shallow = BTreeSet::new();
    for change in changes {
        if let Some(path) = filter(target, &change.path) {
            if change.recursive {
                deep.insert(path)
            } else {
                shallow.insert(path)
            };
        }
    }
    let covered = |path: &str, by: &BTreeSet<String>, itself: bool| {
        (itself && by.contains(path))
            || std::iter::successors(paths::parent(path), |p| paths::parent(p)).any(|p| by.contains(p))
    };
    let kept: BTreeSet<String> = deep.iter().filter(|p| !covered(p, &deep, false)).cloned().collect();
    let shallow = shallow.into_iter().filter(|p| !covered(p, &kept, true)).collect();
    (kept.into_iter().collect(), shallow)
}

/// Applies changes to single folders while keeping every total above right.
struct Updater<'a> {
    db: &'a IndexDb,
    target: &'a IndexTarget,
    excluded: Exclusions,
    job: &'a Job<'a>,
    /// Hard-linked files counted so far in this transaction.
    links: HardLinks,
    /// Folders re-listed, and roots of subtrees walked in full. Measuring
    /// one again would find nothing new, and would skip its hard-linked
    /// files as already counted.
    relisted: RefCell<HashSet<String>>,
    walked: RefCell<HashSet<String>>,
}

impl<'a> Updater<'a> {
    fn new(db: &'a IndexDb, target: &'a IndexTarget, excluded: Exclusions, job: &'a Job<'a>) -> Self {
        Self {
            db,
            target,
            excluded,
            job,
            links: HardLinks::default(),
            relisted: RefCell::default(),
            walked: RefCell::default(),
        }
    }

    /// Sticks to the exclusions the index was built with; only `update`
    /// applies new ones.
    fn saved(db: &'a IndexDb, target: &'a IndexTarget, job: &'a Job<'a>) -> Result<Self> {
        let excluded = Exclusions::from_fingerprint(&db.meta("excluded")?.unwrap_or_default());
        Ok(Self::new(db, target, excluded, job))
    }

    fn is_measured(&self, path: &str) -> bool {
        let walked = self.walked.borrow();
        self.relisted.borrow().contains(path)
            || (!walked.is_empty()
                && std::iter::successors(Some(path), |p| paths::parent(p)).any(|p| walked.contains(p)))
    }

    fn step(&self, path: &str, deep: bool, title: String, send: &(dyn Fn(ScanStatus) + Sync)) -> Result<()> {
        let status = |mut walk: WalkProgress| {
            walk.path = self.target.display(&walk.path);
            send(ScanStatus { title: title.clone(), walk: Some(walk) });
        };
        status(WalkProgress { path: path.to_owned(), ..Default::default() });
        self.refresh(path, deep, &status)
    }

    /// `deep` rewalks the whole subtree; otherwise only direct children are
    /// re-listed and unchanged subfolders keep their stored totals.
    fn refresh(&self, path: &str, deep: bool, progress: &(dyn Fn(WalkProgress) + Sync)) -> Result<()> {
        // The deepest indexed folder on this path that still exists: new
        // folders are picked up by their parent, deleted ones vanish from it.
        let known = self.db.locate(path)?;
        let is_folder = |p: &str| std::fs::symlink_metadata(paths::native(p)).is_ok_and(|m| m.is_dir());
        let Some(found) = known.into_iter().rev().find(|l| is_folder(&l.path)) else { return Ok(()) };
        if self.is_measured(&found.path) {
            return Ok(());
        }
        if deep && found.path == path {
            self.walked.borrow_mut().insert(found.path.clone());
            self.replace(&found, |emit| self.walk(&found.path, progress, emit))
        } else {
            self.relisted.borrow_mut().insert(found.path.clone());
            self.relist(&found, progress)
        }
    }

    fn walk(
        &self,
        path: &str,
        progress: &(dyn Fn(WalkProgress) + Sync),
        emit: &mut dyn FnMut(WalkNode) -> Result<()>,
    ) -> Result<()> {
        self.target.walk(path, &self.excluded, Some(&self.links), self.job, progress, emit)
    }

    /// Swaps a folder's subtree for a freshly measured one.
    fn replace(
        &self,
        found: &Located,
        produce: impl FnOnce(&mut dyn FnMut(WalkNode) -> Result<()>) -> Result<()>,
    ) -> Result<()> {
        let row = &found.row;
        self.db.delete_descendants(row.id)?;
        let root = self.store(Some(row.id), row.parent, &row.name, produce)?;
        self.db.propagate(row.parent, root.total - row.total, root.files - row.files, root.newest)
    }

    fn relist(&self, found: &Located, progress: &(dyn Fn(WalkProgress) + Sync)) -> Result<()> {
        let row = &found.row;
        let also = self.target.also();
        let options = WalkOptions { skip: &self.excluded, also: &also, ..Default::default() };
        let mut listing = match walker::relist(&found.path, self.target.device, &options, &self.links) {
            Ok(listing) => listing,
            // Keep the old sizes, mark as locked.
            Err(err) => return self.db.set_error(row.id, err),
        };
        let mut new: BTreeSet<String> = std::mem::take(&mut listing.folders).into_iter().collect();
        let (mut total, mut files, mut newest) = (listing.own, listing.files, listing.newest);
        for child in self.db.children(row.id)? {
            if new.remove(&child.name) {
                total += child.total;
                files += child.files;
                newest = newest.max(child.newest);
            } else {
                self.db.delete_subtree(child.id)?;
            }
        }
        for name in new {
            if self.job.cancel.is_set() {
                return Err(Error::Cancelled);
            }
            let path = paths::join(&found.path, &name);
            self.walked.borrow_mut().insert(path.clone());
            let node = self.store(None, Some(row.id), &name, |emit| self.walk(&path, progress, emit))?;
            total += node.total;
            files += node.files;
            newest = newest.max(node.newest);
        }
        // Most events name a folder that ends up as it was: nothing to write.
        let mut stored: Vec<_> = self.db.large_files_in(row.id)?.into_iter().map(|r| r.file).collect();
        stored.sort_by(|a, b| a.name.cmp(&b.name));
        if stored != listing.large {
            self.db.replace_files(row.id, &listing.large)?;
        }
        let now = (listing.own, listing.files, total, files, newest, 0);
        if now != (row.own, row.own_files, row.total, row.files, row.newest, row.err) {
            self.db.set_sizes(row.id, listing.own, listing.files, total, files, newest)?;
        }
        self.db.propagate(row.parent, total - row.total, files - row.files, newest)
    }

    /// Inserts a walk's output under `parent`, mapping walk-local ids onto
    /// fresh row ids. `root_id` reuses an existing row for the walk root.
    fn store(
        &self,
        root_id: Option<i64>,
        parent: Option<i64>,
        name: &str,
        produce: impl FnOnce(&mut dyn FnMut(WalkNode) -> Result<()>) -> Result<()>,
    ) -> Result<WalkNode> {
        let base = self.db.max_id()? + 1;
        let id = |local: i64| if local == 0 { root_id.unwrap_or(base) } else { base + local };
        let mut root = None;
        produce(&mut |node: WalkNode| {
            let is_root = node.local == 0;
            let (parent, name) = if is_root { (parent, name) } else { (Some(id(node.parent)), node.name.as_str()) };
            self.db.upsert(id(node.local), parent, name, &node, false)?;
            if is_root {
                root = Some(node);
            }
            Ok(())
        })?;
        root.ok_or_else(|| Error::other(format!("walk of {name} found nothing")))
    }
}
