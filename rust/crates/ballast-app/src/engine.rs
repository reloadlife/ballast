//! What the app asks of the core. Everything here can take a while, so it
//! only runs off the UI thread (`state::Ballast`). Each call opens what it
//! needs and lets go of it, so nothing holds the index between two clicks,
//! and reads the settings itself, so a folder protected a moment ago is.

use std::sync::Arc;

use ballast_core::apps::Inventory;
use ballast_core::catalog::{Catalog, CleanAction};
use ballast_core::cleaner::{Cleaner, Outcome, PlanItem};
use ballast_core::findings::Inputs;
use ballast_core::history::{CleanupRecord, Origin, TrashLog};
use ballast_core::installers;
use ballast_core::locks::FileLock;
use ballast_core::monitor::history::History;
use ballast_core::preferences::Preferences;
use ballast_core::reader::Reader;
use ballast_core::safety::Rules;
use ballast_core::scan::{self, IndexTarget, Job, ScanStatus};
use ballast_core::status::{self, Status};
use ballast_core::suggestions::{self, Suggestion};
use ballast_core::sync::{CancelFlag, unix_now};
use ballast_core::system::System;
use ballast_core::volumes::{self, Disk, MountedVolume, UnsupportedVolume};
use ballast_core::{Error, Result, admin_scan, autoclean, growth, index, paths, platform, readings, trash};

use super::explorer::{BigFile, Entry, FolderPage, Hit};

/// Which index a page reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DiskId {
    #[default]
    Startup,
    Drive(String),
}

impl DiskId {
    pub fn reader(&self) -> Result<Reader> {
        match self {
            Self::Startup => Reader::startup(),
            Self::Drive(id) => {
                let path = paths::volume_index(id).ok_or_else(|| Error::other("This drive can't be opened."))?;
                Ok(Reader::new(index::open_existing(&path)?, false))
            }
        }
    }
}

/// Everything Home and Clean Up show.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub status: Status,
    pub list: Vec<Suggestion>,
    pub trash: i64,
    /// What the findings are worked out from, but for free space and health.
    pub inputs: Inputs,
    /// Folders the last scan couldn't read, which another account owns.
    pub locked: usize,
}

/// Free space again: one system call, for when the window comes back. Whether
/// it's worth drawing: small changes happen all the time.
pub fn refresh_free_space(loaded: &mut Arc<Loaded>) -> bool {
    let Some(capacity) = status::capacity() else { return false };
    let is_worth_it = (loaded.status.free_bytes - capacity.free).abs() > 50_000_000;
    if is_worth_it {
        let loaded = Arc::make_mut(loaded);
        loaded.status = loaded.status.clone().updated(&capacity);
    }
    is_worth_it
}

pub fn has_index() -> bool {
    paths::exists(&paths::index())
}

/// `live` also asks Docker and other tools that are running.
pub fn load(live: bool) -> Result<Loaded> {
    let preferences = Preferences::load()?;
    let reader = Reader::startup()?;
    let rules = Rules::current(Inventory::current(), &preferences);
    let list = suggestions::current(&reader, &preferences, &rules, live)?;
    let overview = reader.overview()?;
    let mut inputs = Inputs::new(System::CURRENT).disk(&reader, &list, Catalog::current(), &rules.apps)?.left_behind(
        &reader,
        paths::home(),
        preferences.stale_months,
        &rules.apps,
    );
    // Only what a monitor running elsewhere saved.
    inputs.load = History::default().lasting(unix_now()).unwrap_or_default();
    Ok(Loaded {
        status: status::measure(&overview, &list)?,
        trash: inputs.trash,
        inputs,
        locked: overview.locked_by_permissions,
        list,
    })
}

/// `load`, and what others read (the command line's `status`) saved too.
pub fn reload() -> Result<Loaded> {
    let loaded = load(false)?;
    loaded.status.save()?;
    Ok(loaded)
}

/// Brings an index up to date. Only a complete scan replaces the last one.
pub fn scan(disk: &DiskId, report: &(dyn Fn(ScanStatus) + Sync), cancel: CancelFlag) -> Result<Option<Loaded>> {
    platform::check_account()?;
    let preferences = Preferences::load()?;
    let target = match disk {
        DiskId::Startup => IndexTarget::startup(&preferences)?,
        DiskId::Drive(id) => {
            let volume = volumes::mounted().0.into_iter().find(|v| v.id == *id);
            volume
                .and_then(|v| IndexTarget::volume(v, &preferences))
                .ok_or_else(|| Error::other("This drive isn't connected."))?
        }
    };
    scan::refresh(&target, &Job { report, cancel, ..Job::default() })?;
    if *disk != DiskId::Startup {
        return Ok(None);
    }
    let loaded = reload()?;
    // For "what grew" and the free-space chart; the scan stands without.
    let _ = growth::record(&Reader::startup()?);
    let _ = readings::record(loaded.status.free_bytes, None);
    Ok(Some(loaded))
}

/// Whether this computer can ask for a password for one read.
pub const CAN_SCAN_AS_ADMIN: bool = !cfg!(windows);

/// Measures what only an administrator can read. The system asks for the
/// password, not Ballast.
pub fn scan_locked(report: &(dyn Fn(ScanStatus) + Sync), cancel: CancelFlag) -> Result<Loaded> {
    platform::check_account()?;
    let target = IndexTarget::startup(&Preferences::load()?)?;
    admin_scan::measure_locked(&target, false, &Job { report, cancel, ..Job::default() })?;
    reload()
}

#[derive(Debug, Clone)]
pub struct CleanReport {
    pub outcomes: Vec<Outcome>,
    /// The log's record of it, to put it back.
    pub record: Option<String>,
    /// Why it stopped early.
    pub problem: Option<String>,
    /// How much more is free than before, as measured.
    pub freed: i64,
}

/// Held while anything is cleaned or put back, by any Ballast.
pub fn run_lock() -> Result<FileLock> {
    platform::check_account()?;
    autoclean::run_lock()?
        .ok_or_else(|| Error::other("Ballast is already cleaning in the background. Try again in a moment."))
}

/// Cleans `items`, which a person has just confirmed, and nothing else.
/// `drives` are the drives they were picked on.
pub fn clean(
    items: &[PlanItem],
    drives: Vec<MountedVolume>,
    permanently: bool,
    cancel: CancelFlag,
    done: impl FnMut(usize),
) -> Result<CleanReport> {
    let preferences = Preferences::load()?;
    let mut cleaner = Cleaner::current(&preferences);
    (cleaner.permanently, cleaner.cancel) = (permanently, cancel);
    // The drive an item was listed on comes before what's connected now: one
    // swapped for another meanwhile has other files at the same place.
    let mounted = volumes::holding(&items.iter().map(|i| i.path.clone()).collect::<Vec<_>>());
    cleaner.check = Some(Box::new(move |item: &PlanItem| {
        let holds = |v: &&MountedVolume| paths::is_inside(&item.path, &v.path);
        match drives.iter().find(holds).or_else(|| mounted.iter().find(holds)) {
            Some(volume) => volumes::check_ready(volume, &item.path),
            None => Ok(()),
        }
    }));
    cleaned(&preferences, |log, each| cleaner.clean_logged(items, Origin::Person, log, each), done)
}

type Each<'a> = &'a mut dyn FnMut(&PlanItem, Option<&Outcome>);

/// What goes around every removal: the lock, the log, and bringing the index
/// up to date.
pub fn cleaned(
    preferences: &Preferences,
    remove: impl FnOnce(&TrashLog, Each) -> (Vec<Outcome>, Option<String>),
    mut done: impl FnMut(usize),
) -> Result<CleanReport> {
    let _lock = run_lock()?;
    let log = TrashLog::default();
    let (before, last) = (free(), log.load().pop().map(|r| r.id));
    let mut count = 0;
    let (outcomes, problem) = remove(&log, &mut |_, outcome| {
        if outcome.is_some() {
            count += 1;
            done(count);
        }
    });
    scan::after_cleanup(&outcomes, preferences);
    let after = free();
    let freed = (after - before).max(0);
    if outcomes.iter().any(Outcome::succeeded) {
        let _ = readings::record(after, Some(freed));
    }
    let record = log.load().pop().map(|r| r.id).filter(|id| Some(id) != last.as_ref());
    Ok(CleanReport { outcomes, record, problem, freed })
}

fn free() -> i64 {
    status::capacity().map_or(0, |c| c.free)
}

/// The Trash as something to clean, wherever it's asked for.
pub fn trash_item(bytes: i64) -> PlanItem {
    let rules = Rules::current(Inventory::default(), &Preferences::default());
    PlanItem::assess(super::text::TRASH, &trash::home(), bytes, CleanAction::EmptyTrash, &rules)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PutBack {
    pub id: String,
    pub restored: usize,
    pub problems: Vec<String>,
}

pub fn put_back(id: &str) -> Result<PutBack> {
    let _lock = run_lock()?;
    let log = TrashLog::default();
    let record = log.load().into_iter().find(|r| r.id == id);
    let mut record = record.ok_or_else(|| Error::other("This cleanup is no longer in the history."))?;
    let (restored, problems) = record.put_back();
    log.mark_restored(id, &restored)?;
    if !restored.is_empty() {
        scan::after_put_back(&restored, &Preferences::load()?);
    }
    Ok(PutBack { id: id.to_owned(), restored: restored.len(), problems })
}

/// Installers left in the folders downloads end up in, to look through.
pub fn installers() -> Result<Vec<PlanItem>> {
    let rules = Rules::current(Inventory::current(), &Preferences::load()?);
    let apps: Vec<String> = rules.apps.installed.iter().map(|a| a.name.clone()).collect();
    let folders = installers::folders(paths::home());
    let found = installers::scan(&folders, &apps, System::CURRENT, Reader::startup().ok().as_ref());
    Ok(found.iter().map(|i| i.item(&rules)).collect())
}

/// What can be cleaned on another drive, from its index.
pub fn on_drive(id: &str) -> Result<Vec<PlanItem>> {
    let rules = Rules::current(Inventory::current(), &Preferences::load()?);
    let list = suggestions::current_on_drive(&DiskId::Drive(id.to_owned()).reader()?, &rules)?;
    Ok(list.into_iter().map(|s| s.item).collect())
}

/// A cleanup, and how much of it is still in the Trash.
#[derive(Debug, Clone)]
pub struct Past {
    pub record: CleanupRecord,
    pub trashed: usize,
    pub pending: usize,
}

/// The last cleanups, newest first.
pub fn history() -> Vec<Past> {
    let past = |record: CleanupRecord| {
        let moves = || record.items.iter().flat_map(|i| &i.moves);
        let (trashed, pending) = (moves().count(), moves().filter(|m| m.is_pending()).count());
        Past { record, trashed, pending }
    };
    TrashLog::default().load().into_iter().rev().map(past).collect()
}

/// A folder of an index: by its row, its path, or the top.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Place {
    #[default]
    Top,
    Row(i64),
    Path(String),
}

pub fn open_folder(disk: &DiskId, place: &Place) -> Result<FolderPage> {
    let reader = disk.reader()?;
    let gone = || Error::other("This folder isn't in the last scan. Scan again to see what's there now.");
    let row = match place {
        Place::Top => reader.db.root()?,
        Place::Row(id) => reader.db.row(*id)?,
        Place::Path(path) => reader.folder(path)?,
    };
    let row = row.ok_or_else(gone)?;
    let trail = reader.db.chain(row.id)?;
    let show = |path: String| if reader.is_startup() { paths::display(&path) } else { path };
    let path = show(reader.db.path(row.id)?);
    let mut entries: Vec<Entry> = reader.db.children(row.id)?.into_iter().map(|r| Entry::folder(r, &path)).collect();
    let files = reader.db.large_files_in(row.id)?;
    entries.extend(files.into_iter().map(|f| Entry::file(f.file, &path)));
    Ok(FolderPage::new(row, path, trail, entries))
}

const SEARCH_LIMIT: usize = 500;
const FILES_LIMIT: usize = 1000;

pub fn search(disk: &DiskId, text: &str) -> Result<Vec<Hit>> {
    let found = disk.reader()?.search(text, SEARCH_LIMIT)?;
    Ok(found.into_iter().map(|f| Hit { id: f.row.id, bytes: f.row.total, name: f.row.name, path: f.path }).collect())
}

/// None until a scan has listed them.
pub fn large_files(disk: &DiskId) -> Result<Option<Vec<BigFile>>> {
    let files = disk.reader()?.large_files(FILES_LIMIT)?;
    let file = |f: ballast_core::reader::BigFile| BigFile {
        name: f.row.file.name,
        path: f.path,
        bytes: f.row.file.bytes,
        changed: f.row.file.modified,
    };
    Ok(files.map(|list| list.into_iter().map(file).collect()))
}

/// What a file or folder is, and whether it may go, as things are now.
pub fn judge(path: &str, bytes: i64) -> Result<PlanItem> {
    let rules = Rules::current(Inventory::current(), &Preferences::load()?);
    Ok(PlanItem::assess(paths::name(path), path, bytes, CleanAction::Remove, &rules))
}

/// Other drives: connected ones first, then those with an index only.
#[derive(Debug, Clone, Default)]
pub struct Drives {
    pub disks: Vec<Disk>,
    pub unsupported: Vec<UnsupportedVolume>,
}

pub fn drives() -> Result<Drives> {
    let preferences = Preferences::load()?;
    let (mounted, unsupported) = volumes::mounted();
    for volume in &mounted {
        if let Some(target) = IndexTarget::volume(volume.clone(), &preferences) {
            let _ = scan::adopt(&target);
        }
    }
    Ok(Drives { disks: volumes::disks(mounted, volumes::known(&paths::volumes_dir())), unsupported })
}

pub fn forget(id: &str) -> Result<()> {
    volumes::forget(id, &paths::volumes_dir())
}
