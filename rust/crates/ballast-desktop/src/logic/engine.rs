//! What the app asks of the core. Everything here can take a while, so it
//! only runs off the UI thread (`state::Ballast`). Each call opens what it
//! needs and lets go of it, so nothing holds the index between two clicks,
//! and reads the settings itself, so a folder protected a moment ago is.

use ballast_core::apps::Inventory;
use ballast_core::catalog::CleanAction;
use ballast_core::cleaner::{Outcome, PlanItem};
use ballast_core::cleanup::{Cleanup, Report};
use ballast_core::history::{CleanupRecord, Origin, TrashLog};
use ballast_core::locks::FileLock;
use ballast_core::preferences::Preferences;
use ballast_core::reader::Reader;
use ballast_core::safety::Rules;
use ballast_core::scan::{self, IndexTarget, Job, ScanStatus};
use ballast_core::status::{self, Status};
use ballast_core::suggestions::{self, Suggestion};
use ballast_core::sync::CancelFlag;
use ballast_core::volumes::{self, Disk, UnsupportedVolume};
use ballast_core::{Error, Result, index, paths, platform, readings, trash};

use super::explorer::{BigFile, Entry, FolderPage, Hit};

/// Which index a page reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DiskId {
    #[default]
    Startup,
    Drive(String),
}

impl DiskId {
    fn reader(&self) -> Result<Reader> {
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
    /// Folders the last scan couldn't read, which another account owns.
    pub locked: usize,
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
    Ok(Loaded {
        status: status::measure(&overview, &list)?,
        trash: reader.size(&trash::home()).unwrap_or(0),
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
    let _ = readings::record(loaded.status.free_bytes, None);
    Ok(Some(loaded))
}

#[derive(Debug, Clone)]
pub struct CleanReport {
    pub outcomes: Vec<Outcome>,
    pub record: CleanupRecord,
    /// Why it stopped early.
    pub problem: Option<String>,
    /// How much more is free than before, as measured.
    pub freed: i64,
}

/// Cleans `items`, which a person has just confirmed, and nothing else.
pub fn clean(
    items: &[PlanItem],
    permanently: bool,
    cancel: CancelFlag,
    mut done: impl FnMut(usize),
) -> Result<CleanReport> {
    let preferences = Preferences::load()?;
    let before = free();
    let mounted = volumes::mounted().0;
    let mut count = 0;
    let cleanup = Cleanup { permanently, volumes: &mounted, cancel, ..Cleanup::new(Origin::Person, &preferences) };
    let Report { outcomes, record, problem } = cleanup.run(items, |_, outcome| {
        if outcome.is_some() {
            count += 1;
            done(count);
        }
    })?;
    let after = free();
    let freed = (after - before).max(0);
    if outcomes.iter().any(Outcome::succeeded) {
        let _ = readings::record(after, Some(freed));
    }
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
    let preferences = Preferences::load()?;
    let log = TrashLog::default();
    let record = log.load().into_iter().find(|r| r.id == id);
    let mut record = record.ok_or_else(|| Error::other("This cleanup is no longer in the history."))?;
    let (restored, problems) = record.put_back();
    log.save(&record)?;
    if !restored.is_empty() {
        let mut touched: Vec<String> = restored.iter().map(|m| m.from.clone()).collect();
        if platform::has_full_disk_access() {
            touched.push(trash::home());
        }
        scan::remeasure(&touched, &volumes::mounted().0, &preferences, &Job::default());
    }
    Ok(PutBack { id: id.to_owned(), restored: restored.len(), problems })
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

/// Changes one setting without losing what another Ballast saved meanwhile.
pub fn change_preferences(change: impl FnOnce(&mut Preferences)) -> Result<Preferences> {
    change_preferences_at(&Preferences::path(), change)
}

fn change_preferences_at(path: &str, change: impl FnOnce(&mut Preferences)) -> Result<Preferences> {
    let _lock = FileLock::acquire(path)?;
    let mut preferences = Preferences::load_from(path)?;
    change(&mut preferences);
    preferences.save_to(path)?;
    Ok(preferences)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_setting_changes_and_the_rest_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = paths::from_native(&dir.path().join("settings.json")).unwrap();
        std::fs::write(&path, r#"{"menuBarShowsCPU": false, "protectedFolders": ["/x"]}"#).unwrap();
        change_preferences_at(&path, |p| p.stale_months = 12).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("menuBarShowsCPU") && text.contains(r#""staleMonths": 12"#) && text.contains("/x"));
        // Unreadable settings are never written over with the defaults.
        std::fs::write(&path, "{").unwrap();
        assert!(change_preferences_at(&path, |p| p.stale_months = 3).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
    }
}
