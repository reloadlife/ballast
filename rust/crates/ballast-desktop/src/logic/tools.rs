//! What the pages beyond cleaning ask of the core. Like `engine`, only ever
//! called off the UI thread.

use std::io::BufWriter;

use ballast_core::apps::Inventory;
use ballast_core::autoclean::{self, Allowed, Run};
use ballast_core::catalog::{Catalog, CleanAction};
use ballast_core::cleaner::{Cleaner, PlanItem};
use ballast_core::duplicates::{self, Choice};
use ballast_core::export::{self, ExportRow, Format};
use ballast_core::growth::{self, GrowthStore, Period, Summary};
use ballast_core::homebrew::{Failure, Homebrew, Package};
use ballast_core::media::{self, Location};
use ballast_core::preferences::Preferences;
use ballast_core::projects::{self, Project};
use ballast_core::reader::{Folder, Reader};
use ballast_core::safety::{Level, Rules};
use ballast_core::scan::{self, Job, ScanStatus};
use ballast_core::suggestions::Suggestion;
use ballast_core::sync::{CancelFlag, few_at_a_time, unix_now_f64};
use ballast_core::system::System;
use ballast_core::unshared::{self, Request, UnsharedStore};
use ballast_core::worktrees::{Git, Worktree};
use ballast_core::{Error, Result, open_deleted, paths, platform, status, suggestions, system_data};

use super::duplicates::Planned;
use super::engine::{CleanReport, DiskId, cleaned};
use super::explorer::Hit;

/// None without a history yet.
pub fn growth(period: Option<Period>) -> Result<Option<Summary>> {
    let Some(store) = GrowthStore::existing(&paths::growth())? else { return Ok(None) };
    let root = paths::display(paths::volume_root());
    growth::summary(&store, &root, period, 200, unix_now_f64()).map(Some)
}

// MARK: Duplicates

pub fn find_duplicates(cancel: &CancelFlag, progress: impl FnMut(duplicates::Progress)) -> Result<duplicates::Report> {
    let preferences = Preferences::load()?;
    let reader = Reader::startup()?;
    let files = reader.large_files(usize::MAX)?;
    let files = files.ok_or_else(|| Error::other("The last scan didn't list files. Scan again first."))?;
    let rules = Rules::current(Inventory::current(), &preferences);
    let list = suggestions::current(&reader, &preferences, &rules, false)?;
    let may_be_cleaned = duplicates::cleaned_places(&rules, Catalog::current(), &list);
    // What can't be cleaned isn't worth reading.
    let is_protected = |path: &str| rules.assess(path, false).level == Level::Blocked;
    duplicates::find(&files, is_protected, may_be_cleaned, paths::home(), cancel, progress)
}

/// The copies a person picked, as things to clean, with their verdicts now.
pub fn judge_copies(planned: &[Planned]) -> Result<Vec<Vec<PlanItem>>> {
    let rules = Rules::current(Inventory::current(), &Preferences::load()?);
    let judge = |(path, bytes): &(String, i64)| {
        let item = PlanItem::assess(paths::name(path), path, *bytes, CleanAction::Remove, &rules);
        PlanItem { included: true, ..item }
    };
    Ok(planned.iter().map(|p| p.remove.iter().map(judge).collect()).collect())
}

/// Always to the Trash, and only while the kept copy is still there.
pub fn remove_duplicates(
    report: &duplicates::Report,
    planned: &[(Planned, Vec<PlanItem>)],
    cancel: CancelFlag,
    done: impl FnMut(usize),
) -> Result<CleanReport> {
    let preferences = Preferences::load()?;
    let mut cleaner = Cleaner::current(&preferences);
    cleaner.cancel = cancel;
    let choice = |(plan, items): &(Planned, Vec<PlanItem>)| {
        Some((report.groups.get(plan.group)?, plan.kept.clone(), items.clone()))
    };
    let found: Vec<_> = planned.iter().filter_map(choice).collect();
    let choices: Vec<Choice> =
        found.iter().map(|(group, kept, items)| Choice { group, kept, remove: items.clone() }).collect();
    cleaned(&preferences, |log, each| duplicates::remove(&choices, cleaner, log, each), done)
}

// MARK: Projects

pub fn projects() -> Result<Vec<Project>> {
    projects::all(&Reader::startup()?, &quiet_rules()?)
}

/// What's protected in Settings counts; what's running doesn't, or an open
/// editor would hold up everything in its folder.
fn quiet_rules() -> Result<Rules<'static>> {
    Ok(Rules::current(Inventory::default(), &Preferences::load()?))
}

/// A linked worktree, and what stands in the way of removing it.
#[derive(Debug, Clone)]
pub struct Tree {
    pub tree: Worktree,
    pub bytes: Option<i64>,
    pub blocked: Option<String>,
    /// About commits that are on no remote.
    pub unpushed: Option<String>,
}

pub fn worktrees(repository: &str) -> Result<Vec<Tree>> {
    let (git, rules) = (Git::default(), quiet_rules()?);
    let reader = Reader::startup().ok();
    let list: Vec<Worktree> = git.list(repository)?.into_iter().filter(|t| !t.is_main).collect();
    let checked = few_at_a_time(2, &list, &git.cancel, |tree| {
        let blocked = git.check(tree, &rules).unwrap_or_else(|e| Some(format!("It couldn't be checked: {e}")));
        (blocked, if tree.is_prunable { None } else { git.pushed(tree).note() })
    });
    let trees = list.iter().zip(checked).map(|(tree, checked)| {
        let (blocked, unpushed) = checked.unwrap_or_else(|| (Some("It wasn't checked.".into()), None));
        Tree { bytes: reader.as_ref().and_then(|r| r.size(&tree.path)), tree: tree.clone(), blocked, unpushed }
    });
    Ok(trees.collect())
}

/// Git checks everything again right before. Whoever calls this has asked.
pub fn remove_worktree(tree: &Worktree, repository: &str) -> Result<()> {
    platform::check_account()?;
    Git::default().remove(tree, repository, &quiet_rules()?)?;
    // The index catches up later when this fails.
    scan::remeasure(std::slice::from_ref(&tree.path), &[], &Preferences::load()?, &Job::default());
    Ok(())
}

// MARK: Homebrew

pub fn has_homebrew() -> bool {
    Homebrew::find().is_some()
}

fn homebrew() -> Result<Homebrew> {
    platform::check_account()?;
    Homebrew::find().ok_or_else(|| Error::other("Homebrew isn't there any more."))
}

/// What's installed, without starting `brew`. `ask` lets it look for updates,
/// which goes online.
pub fn packages(ask: bool) -> Result<Vec<Package>> {
    let brew = homebrew()?;
    let mut packages = brew.packages(Reader::startup().ok().as_ref());
    if ask {
        brew.check(&mut packages, true)?;
    }
    Ok(packages)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrewChange {
    Upgrade,
    Uninstall,
}

/// Whoever calls this has asked.
pub fn change_package(package: &Package, change: BrewChange) -> Result<String> {
    let brew = homebrew()?;
    let result = match change {
        BrewChange::Upgrade => brew.upgrade(package),
        BrewChange::Uninstall => brew.uninstall(package),
    };
    result.map_err(said)
}

/// Uninstalls dependencies nothing needs. Whoever calls this has asked.
pub fn remove_orphans() -> Result<String> {
    homebrew()?.remove_orphans().map_err(said)
}

/// What Homebrew itself says nothing needs any more.
pub fn orphans() -> Result<Vec<String>> {
    Ok(homebrew()?.extras()?.orphans.unwrap_or_default())
}

fn said(Failure { message, command }: Failure) -> Error {
    let command = command.map_or(String::new(), |c| format!(" Run this in a terminal instead: {c}"));
    Error::other(format!("{message}{command}"))
}

// MARK: What people look into

/// The media apps the knowledge base covers on Linux and Windows, so a short
/// list doesn't pass for a complete one.
pub const MEDIA_APPS: &str = "Spotify";

/// A place a media app keeps, and how to clean it, when that can be done here.
#[derive(Debug, Clone)]
pub struct Media {
    pub place: Location,
    pub item: Option<PlanItem>,
}

pub fn media() -> Result<Vec<Media>> {
    let rules = Rules::current(Inventory::current(), &Preferences::load()?);
    let found = media::locations(&Reader::startup()?, &rules, Catalog::current(), media::FLOOR);
    Ok(found.into_iter().map(|place| Media { item: place.item(&rules), place }).collect())
}

pub fn system_data() -> Result<system_data::Report> {
    let capacity = status::capacity().ok_or_else(|| Error::other("The disk's free space can't be read."))?;
    system_data::report(
        &Reader::startup()?,
        System::CURRENT,
        paths::home(),
        capacity.total - capacity.free,
        system_data::volumes(),
        open_deleted::scan(open_deleted::FLOOR),
    )
}

/// What it all comes to. With the home folder on a disk of its own the
/// disk's figure is short of what's listed.
pub fn system_total(report: &system_data::Report) -> i64 {
    report.total.max(report.folders.iter().chain(&report.volumes).map(|p| p.bytes).sum())
}

/// Folders that hold much themselves, rather than in one further down.
pub fn hotspots(disk: &DiskId) -> Result<Vec<Hit>> {
    let found = big_by_themselves(&disk.reader()?)?;
    Ok(found.into_iter().map(|f| Hit { id: f.row.id, bytes: f.row.total, name: f.row.name, path: f.path }).collect())
}

fn big_by_themselves(reader: &Reader) -> Result<Vec<Folder>> {
    const LARGE: i64 = 1 << 30;
    let total = reader.db.root()?.map_or(0, |r| r.total);
    // Drives are often small: there a twentieth of what's on one is much.
    let floor = if reader.is_startup() { LARGE } else { (total / 20).clamp(1 << 20, LARGE) };
    reader.hotspots(50, floor)
}

/// Writes what's in a folder, or the hotspots without one, as JSON when the
/// file is called that and as CSV otherwise. Never over a file that's there.
pub fn export(disk: &DiskId, folder: Option<&str>, file: &str) -> Result<usize> {
    let reader = disk.reader()?;
    let rows: Vec<ExportRow> = match folder {
        Some(path) => {
            let row = reader.folder(path)?.ok_or_else(|| Error::other("This folder isn't in the last scan."))?;
            let inside = reader.db.children(row.id)?;
            inside.iter().map(|r| ExportRow::new(&paths::join(path, &r.name), r, row.total)).collect()
        }
        None => {
            let total = reader.db.root()?.map_or(0, |r| r.total);
            big_by_themselves(&reader)?.iter().map(|f| ExportRow::new(&f.path, &f.row, total)).collect()
        }
    };
    let format = if paths::extension(file) == "json" { Format::Json } else { Format::Csv };
    let new = std::fs::OpenOptions::new().write(true).create_new(true).open(paths::native(file));
    let new = new.map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => Error::other(format!("{file} exists already. Choose another name.")),
        _ => e.into(),
    })?;
    export::write(&rows, format, BufWriter::new(new))?;
    Ok(rows.len())
}

/// Finds out what nothing else shares, so "up to" becomes a figure. Reads
/// where each file's blocks are, not what's in them.
pub fn measure(list: &[Suggestion], cancel: &CancelFlag, mut progress: impl FnMut(usize, usize)) -> Result<()> {
    const FRESH: f64 = 3600.0;
    let mut store = UnsharedStore::load();
    let due = |r: &Request| !store.is_fresh(&r.path, &r.action, FRESH, unix_now_f64());
    let due: Vec<Request> = list.iter().filter_map(|s| Request::of(&s.found)).filter(due).collect();
    for (i, request) in due.iter().enumerate() {
        if cancel.is_set() {
            break;
        }
        progress(i, due.len());
        if let Some(bytes) = unshared::measure(request, Catalog::current(), cancel) {
            store.set(bytes, &request.path, &request.action, unix_now_f64());
        }
    }
    // Stopped halfway, what's measured still counts.
    store.save(unix_now_f64())
}

/// What the auto-clean rules call due; nothing is changed.
/// Brings the index up to date first.
pub fn due(report: &(dyn Fn(ScanStatus) + Sync), cancel: CancelFlag) -> Result<Run> {
    autoclean::run(Allowed::Look, &Preferences::load()?, &Job { report, cancel, ..Job::default() })
}

/// Cleans what `due` found and a person agreed to, and no more than that.
pub fn clean_due(agreed: &Run) -> Result<Run> {
    platform::check_account()?;
    autoclean::run(Allowed::Agreed(agreed), &Preferences::load()?, &Job::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_known_media_app_is_named() {
        for system in [System::Linux, System::Windows] {
            for entry in media::entries(system) {
                assert!(entry.name.contains(MEDIA_APPS), "{}", entry.name);
            }
        }
    }

    #[test]
    fn system_data_is_never_less_than_its_parts() {
        let part = |bytes| system_data::Part { name: String::new(), detail: String::new(), bytes, path: None };
        let report = |total| system_data::Report { total, folders: vec![part(5), part(3)], ..Default::default() };
        assert_eq!([system_total(&report(0)), system_total(&report(9))], [8, 9]);
    }
}
