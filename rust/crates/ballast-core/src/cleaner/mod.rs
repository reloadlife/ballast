//! Removing things. The verdicts people saw are the confirmation; every
//! check here is made again right before something goes, and is the last line
//! of defence.

mod checkouts;
mod commands;
mod item;
mod purge;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::apps::{AppBundle, Inventory, Locations, bundles, data_folders};
use crate::artifacts::ArtifactKind;
use crate::catalog::{Catalog, CleanAction};
use crate::history::{Origin, Recorder, TrashLog, TrashMove};
use crate::paths::{self, join};
use crate::preferences::Preferences;
use crate::safety::{Level, Rules};
use crate::sync::{CancelFlag, unix_now};
use crate::system::{System, plural};
use crate::volumes::MountTable;
use crate::{compaction, disk_images, format, platform, trash};

pub(crate) use checkouts::{MOST_ENTRIES, repository_in};
pub use checkouts::{linked_worktree, orphaned_checkout};
pub use commands::{first_token, missing_tool};
pub use item::PlanItem;

/// Permanent deletes at least this big are moved aside at once and deleted
/// in the background.
pub const STAGING_THRESHOLD: i64 = 256 << 20;

/// It was safe when it was listed, and isn't any more.
pub const NEEDS_REVIEW: &str = "This item now needs review. Remove it from the list and add it again.";

#[derive(Debug, Clone)]
pub struct Outcome {
    pub item: PlanItem,
    pub error: Option<String>,
    /// Worth knowing, but not a failure ("Kept caches of open apps: Chrome").
    pub note: Option<String>,
    /// What went to the Trash, and where, so it can be put back.
    pub moves: Vec<TrashMove>,
}

impl Outcome {
    pub fn succeeded(&self) -> bool {
        self.error.is_none()
    }
}

/// How one run cleans.
pub struct Cleaner<'a> {
    pub rules: Rules<'a>,
    /// Delete instead of moving to the Trash. Uninstalls go to the Trash
    /// anyway.
    pub permanently: bool,
    /// Listed on their own, or Ballast's: emptying a folder leaves them.
    pub kept: Vec<String>,
    /// Folders the catalog empties, which their parent's rules would protect.
    pub emptied: Vec<String>,
    pub locations: Locations,
    pub staging: String,
    pub staging_threshold: i64,
    /// How long to wait for deletes going on in the background; None waits
    /// for all of them. A process about to exit has to.
    pub wait: Option<Duration>,
    pub cancel: CancelFlag,
    /// Told as things reach the Trash. Stops the run when it fails.
    moved: Option<Moved<'a>>,
    /// Asked about each item right before it goes, on top of the rules.
    pub check: Option<Check<'a>>,
    /// Look for open apps again before each item. Off in tests, which bring
    /// their own.
    pub look_again: bool,
    /// The record `clean_logged` last wrote, if anything was cleaned.
    pub recorded: Option<String>,
}

type Attempt<T> = Result<T, String>;
/// Says why an item can't go after all.
type Check<'a> = Box<dyn FnMut(&PlanItem) -> Result<(), String> + 'a>;
type Moved<'a> = Box<dyn FnMut(&PlanItem, &[TrashMove]) -> crate::Result<()> + 'a>;

/// What one item has moved to the Trash so far.
struct Moves<'m, 'a> {
    item: &'m PlanItem,
    list: Vec<TrashMove>,
    moved: Option<&'m mut Moved<'a>>,
    /// Why the log couldn't be written.
    problem: Option<String>,
}

impl Moves<'_, '_> {
    fn put(&mut self, path: &str) -> std::io::Result<()> {
        if let Some(problem) = &self.problem {
            return Err(std::io::Error::other(problem.clone()));
        }
        self.list.push(TrashMove::new(path, &trash::put(path)?));
        if let Some(Err(error)) = self.moved.as_mut().map(|m| m(self.item, &self.list)) {
            self.problem = Some(format!("the cleanup log can't be written ({error})"));
        }
        Ok(())
    }
}

impl Cleaner<'static> {
    /// For this computer, with what's protected in Settings.
    pub fn current(preferences: &Preferences) -> Self {
        let mut cleaner = Cleaner::new(Rules::current(Inventory::current(), preferences));
        cleaner.look_again = true;
        cleaner
    }
}

impl<'a> Cleaner<'a> {
    pub fn new(rules: Rules<'a>) -> Self {
        let catalog = Catalog::new(rules.system, &rules.home);
        let emptied =
            catalog.targets.into_iter().filter(|t| t.action == Some(CleanAction::Contents)).map(|t| t.path).collect();
        Self {
            locations: Locations::of(&rules.home),
            kept: catalog.kept_when_emptying,
            emptied,
            rules,
            permanently: false,
            // On the home folder's disk, so moving into it is a rename.
            staging: join(paths::support_dir(), "Deleting"),
            staging_threshold: STAGING_THRESHOLD,
            wait: None,
            cancel: CancelFlag::new(),
            moved: None,
            check: None,
            look_again: false,
            recorded: None,
        }
    }

    /// Cleans, and writes it down while it happens, so it can be put back even
    /// when this process ends halfway. Also says why when it had to stop
    /// because the log couldn't be written.
    pub fn clean_logged(
        &mut self,
        items: &[PlanItem],
        origin: Origin,
        log: &TrashLog,
        mut each: impl FnMut(&PlanItem, Option<&Outcome>),
    ) -> (Vec<Outcome>, Option<String>) {
        let recorder = Rc::new(RefCell::new(Recorder::new(log.clone(), self.permanently, origin)));
        let on_move = recorder.clone();
        self.moved = Some(Box::new(move |item, moves| on_move.borrow_mut().moved(item, moves)));
        let cancel = self.cancel.clone();
        let mut problem = None;
        let outcomes = self.clean(items, |item, outcome| {
            if let Some(outcome) = outcome
                && let Err(error) = recorder.borrow_mut().finished(outcome)
            {
                problem = Some(format!(
                    "{} was cleaned, but that couldn't be logged ({error}), so undo won't know about it. Stopped there; put it back from the Trash if you need it.",
                    item.path
                ));
                cancel.set();
            }
            each(item, outcome);
        });
        self.moved = None;
        self.recorded = recorder.borrow().id();
        (outcomes, problem)
    }

    /// Cleans what's ready, in order. `each` is called before an item with
    /// None, and after it with how it went.
    pub fn clean(&mut self, items: &[PlanItem], mut each: impl FnMut(&PlanItem, Option<&Outcome>)) -> Vec<Outcome> {
        let purge = purge::Purge::new(&self.staging);
        if self.permanently {
            // What a crash left behind last time.
            purge.sweep();
        }
        let mut outcomes: Vec<Outcome> = Vec::new();
        let mut moved = self.moved.take();
        for item in items.iter().filter(|i| i.is_ready()) {
            if self.cancel.is_set() {
                break;
            }
            each(item, None);
            if self.look_again {
                self.rules.apps = self.rules.apps.refreshed();
            }
            let mut moves = Moves { item, list: Vec::new(), moved: moved.as_mut(), problem: None };
            let allowed =
                self.other_engine_allows(item).and_then(|()| self.check.as_mut().map_or(Ok(()), |check| check(item)));
            let result = allowed.and_then(|()| self.clean_one(item, &purge, &mut moves));
            let Moves { list: moves, problem, .. } = moves;
            // Whatever did reach the Trash can be put back even on failure.
            let (error, note) = match (problem, result) {
                (Some(problem), _) => {
                    self.cancel.set();
                    let some = plural(moves.len(), "item");
                    (
                        Some(format!(
                            "Stopped: {problem}, so undo may not know about all of it. Look for {some} in the Trash."
                        )),
                        None,
                    )
                }
                (None, Ok(note)) => (None, note),
                (None, Err(error)) => (Some(error), None),
            };
            let outcome = Outcome { item: item.clone(), error, note, moves };
            each(item, Some(&outcome));
            outcomes.push(outcome);
        }
        self.moved = moved;
        let finished = purge.wait(self.wait);
        for outcome in &mut outcomes {
            let Some(failed) = purge.outcome(&outcome.item.path) else { continue };
            let extra = if !finished {
                "Still freeing space in the background"
            } else if failed {
                "Some files couldn't be deleted; Ballast tries again next time it cleans"
            } else {
                continue;
            };
            outcome.note = Some(outcome.note.take().map_or(extra.to_owned(), |note| format!("{note}. {extra}")));
        }
        outcomes
    }

    fn other_engine_allows(&self, item: &PlanItem) -> Attempt<()> {
        match self.rules.other_opinion(&item.path, &item.action) {
            Some(now) if now.stops() => Err(now.reason),
            Some(now) if now.level == Level::Caution && item.safety.level != Level::Caution => Err(NEEDS_REVIEW.into()),
            _ => Ok(()),
        }
    }

    fn clean_one(&self, item: &PlanItem, purge: &purge::Purge, moves: &mut Moves) -> Attempt<Option<String>> {
        // Files only in the cloud must not be downloaded to be thrown away.
        let _stay = platform::CloudFilesStay::on_this_thread();
        match &item.action {
            CleanAction::Remove => self.remove(item, purge, moves).map(|()| None),
            CleanAction::Contents => self.empty_folder(item, purge, moves),
            CleanAction::EmptyTrash => self.empty_trash(),
            CleanAction::Command(command) => self.run_tool(item, command).map(|()| None),
            CleanAction::Vacuum { owners, .. } => self.vacuum(item, owners).map(Some),
            CleanAction::Uninstall { bundle_id, data } => self.uninstall(item, bundle_id, data, moves),
            CleanAction::Leftovers { id } => self.leftovers(item, id, moves).map(|()| None),
        }
    }

    /// Moves `path` out of the way for good. `big` ones go aside first.
    fn take(
        &self,
        path: &str,
        item: &PlanItem,
        aside: bool,
        purge: &purge::Purge,
        moves: &mut Moves,
    ) -> std::io::Result<()> {
        // The path was judged as text; a name that isn't text can't be.
        if !paths::is_exact(path) {
            return Err(std::io::Error::other("its name isn't valid text"));
        }
        if !self.permanently {
            return moves.put(path);
        }
        if aside && purge.stage(path, &item.path) {
            return Ok(());
        }
        trash::remove(&paths::native(path))
    }

    fn remove(&self, item: &PlanItem, purge: &purge::Purge, moves: &mut Moves) -> Attempt<()> {
        let path = &item.path;
        let Ok(info) = std::fs::symlink_metadata(paths::native(path)) else {
            return Err("It's no longer there.".into());
        };
        // An app may have been opened, or a folder protected, since.
        let is_directory = info.is_dir() || item.is_directory;
        let now = self.rules.assess(path, is_directory);
        if now.stops() {
            return Err(now.reason);
        }
        if now.level == Level::Caution && item.safety.level != Level::Caution {
            return Err(NEEDS_REVIEW.into());
        }
        if disk_images::is_image(path) {
            let images = disk_images::mounted()
                .ok_or("Couldn't check whether this disk image is mounted. Try again in a moment.")?;
            if images.contains(&paths::canonical(path)) {
                return Err("This disk image is mounted. Eject it first.".into());
            }
        }
        if info.is_dir() {
            if let Some(mount) = MountTable::read().inside(&paths::canonical(path)) {
                return Err(format!("Another disk is mounted inside it, at {}. Unmount it first.", mount.path));
            }
            if let Some(worktree) = linked_worktree(path) {
                return Err(format!(
                    "Holds Git worktrees ({worktree}). Remove them in Projects, so each repository forgets them and uncommitted work is checked first."
                ));
            }
            if ArtifactKind::detect(path).is_some() {
                self.check_for_repositories(path, item.safety.level == Level::Caution)?;
            }
            // Reviewed by hand (caution) is the only way an orphan goes.
            if let Some(orphan) = orphaned_checkout(path).filter(|_| item.safety.level != Level::Caution) {
                return Err(format!(
                    "Holds a Git checkout ({orphan}) whose repository is gone or on a drive that isn't connected, so uncommitted work can't be checked. Look inside first, then add it again to review it."
                ));
            }
        }
        let big = item.bytes >= self.staging_threshold;
        self.take(path, item, big, purge, moves).map_err(|e| self.explain(&e, path))
    }

    /// A build makes build output again, but not a repository someone keeps
    /// in it. `reviewed`: whoever chose it was told when it is one itself.
    fn check_for_repositories(&self, path: &str, reviewed: bool) -> Attempt<()> {
        // Deleting for good reads all of it anyway. From the Trash it can
        // come back, so there the look may end early.
        let mut left = if self.permanently { usize::MAX } else { MOST_ENTRIES };
        match repository_in(path, true, &mut left) {
            Some(None) => Ok(()),
            Some(Some(found)) if reviewed && found == paths::native(path) => Ok(()),
            Some(Some(found)) => {
                let found = paths::from_native(&found).unwrap_or_else(|| path.to_owned());
                Err(format!(
                    "Holds a repository or a checkout, at {found}, which no build makes again. Look inside it, and move or remove it yourself first."
                ))
            }
            None if self.permanently => {
                Err("Not all of it can be read, so it can't be checked for repositories before it's deleted for good."
                    .into())
            }
            None => Ok(()),
        }
    }

    fn explain(&self, error: &std::io::Error, path: &str) -> String {
        let name = paths::name(path);
        if is_permission_denied(error) {
            let system = self.rules.system.name();
            return format!(
                "{system} didn't let Ballast remove {name}. Its permissions or the system protect it, or a program is using it."
            );
        }
        format!("{name} couldn't be removed: {error}")
    }

    /// Everything inside goes, except what belongs to an app that's open
    /// right now: pulling a cache out from under a running app is how apps
    /// break.
    fn empty_folder(&self, item: &PlanItem, purge: &purge::Purge, moves: &mut Moves) -> Attempt<Option<String>> {
        let folder = &item.path;
        let is_known = self.emptied.contains(folder) && self.rules.canonical(folder) == *folder;
        let own = self.rules.assess_ignoring_protection(folder, true);
        if !is_known && own.stops() {
            return Err(own.reason);
        }
        if self.rules.is_in_protected(folder) {
            return Err("You protected this folder in Settings.".into());
        }
        let entries = std::fs::read_dir(paths::native(folder)).map_err(|e| self.explain(&e, folder))?;
        let mounts = MountTable::read();
        // Programs put what they're using right now in the temporary folder.
        let is_temporary = self.rules.system == System::Windows && self.rules.within(folder, &self.rules.temporary);
        let (mut skipped, mut failed): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        let (mut protected, mut unsure, mut in_use, mut removed, mut denied) = (0, 0, 0, 0, 0);
        for entry in entries.flatten() {
            if self.cancel.is_set() || moves.problem.is_some() {
                break;
            }
            let Ok(name) = entry.file_name().into_string() else {
                protected += 1;
                continue;
            };
            let child = join(folder, &name);
            // Folders protected in Settings, or holding one, stay.
            if self.rules.user_protection_of(&child).is_some() {
                protected += 1;
                continue;
            }
            // Listed on its own (pip's cache), or Ballast's own.
            if self.kept.iter().any(|k| self.rules.within(k, &child)) {
                continue;
            }
            let Ok(info) = entry.metadata() else { continue };
            let is_directory = info.is_dir();
            let mut keys = vec![name.clone()];
            keys.extend(vendor_folders(&child, is_directory));
            if let Some(app) = self.rules.apps.running_owner(&keys) {
                if !skipped.contains(&app.name) {
                    skipped.push(app.name.clone());
                }
                continue;
            }
            let verdict = self.rules.assess(&child, is_directory);
            if verdict.stops() || (is_directory && mounts.inside(&child).is_some()) {
                protected += 1;
                continue;
            }
            if is_temporary {
                // By age instead: nobody can review all of it.
                if has_changed_since(&paths::native(&child), unix_now() - 86_400) {
                    in_use += 1;
                    continue;
                }
            } else if verdict.level == Level::Caution && item.safety.level != Level::Caution {
                unsure += 1;
                continue;
            }
            // On Windows an open file stops a rename but not the deletes
            // before it: aside first keeps it all or nothing.
            let aside = item.bytes >= self.staging_threshold || cfg!(windows);
            match self.take(&child, item, aside, purge, moves) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) if is_permission_denied(&e) => denied += 1,
                Err(_) => failed.push(name),
            }
        }
        // Stopping halfway left it part-emptied: not a success.
        if self.cancel.is_set() {
            let some = if removed > 0 { format!(" ({} removed).", plural(removed, "item")) } else { ".".into() };
            return Err(format!("Stopped before this folder was emptied{some}"));
        }
        let first = |names: &[String]| names[..names.len().min(3)].join(", ");
        // A few entries the system protects are normal; nothing removed at
        // all is a failed clean.
        if removed == 0 && denied + failed.len() > 0 {
            if failed.is_empty() {
                let more = if platform::has_full_disk_access() {
                    "."
                } else {
                    ". Giving Ballast Full Disk Access may allow more."
                };
                return Err(format!("{} protects everything left in this folder{more}", self.rules.system.name()));
            }
            return Err(format!("{} couldn't be removed ({})", plural(failed.len() + denied, "item"), first(&failed)));
        }
        let mut notes = Vec::new();
        if !skipped.is_empty() {
            notes.push(format!("Kept caches of open apps: {}", skipped.join(", ")));
        }
        if protected > 0 {
            notes.push(format!("Kept {} protected by your settings or safety rules", plural(protected, "item")));
        }
        if unsure > 0 {
            notes.push(format!("Kept {} to look at first", plural(unsure, "item")));
        }
        if in_use > 0 {
            notes.push(format!("Kept {} from the last day, which may be in use", plural(in_use, "item")));
        }
        if denied > 0 {
            notes.push(format!("Kept {} {} protects", plural(denied, "item"), self.rules.system.name()));
        }
        if !failed.is_empty() {
            notes.push(format!("Couldn't remove {}: {}", plural(failed.len(), "item"), first(&failed)));
        }
        Ok((!notes.is_empty()).then(|| notes.join(". ")))
    }

    /// Like the file manager's own Empty Trash, on every connected drive.
    fn empty_trash(&self) -> Attempt<Option<String>> {
        match trash::empty(&MountTable::read().trashes()) {
            Ok(0) => Ok(None),
            Ok(failed) => Err(format!("{} in the Trash couldn't be removed", plural(failed, "item"))),
            Err(e) if cfg!(target_os = "macos") && is_permission_denied(&e) => {
                commands::empty_trash_in_finder(&self.cancel)?;
                Ok(Some("Emptied by Finder, since Ballast can't read the Trash without Full Disk Access.".into()))
            }
            Err(e) => Err(format!("The Trash couldn't be emptied: {e}")),
        }
    }

    fn run_tool(&self, item: &PlanItem, command: &str) -> Attempt<()> {
        if let Some(verdict) = self.rules.user_protection_of(&item.path) {
            return Err(verdict.reason);
        }
        if let Some(app) = item::simulator(command, &self.rules.apps) {
            return Err(format!("{} is open. Quit it first before erasing a simulator.", app.name));
        }
        if command.starts_with("docker ") && !crate::docker::is_local_context() {
            return Err("Active Docker context points to a remote host. Switch to a local context (`docker context use default` or `orbstack`) before pruning.".into());
        }
        if let Some(repository) = item.path.strip_suffix("/.git/lfs/objects").filter(|_| command.contains("lfs prune"))
            && !(crate::lfs::is_installed() && crate::lfs::is_harmless(repository))
        {
            return Err("This repository's settings changed, or Git LFS did. Look at the list again.".into());
        }
        let result = commands::run(command, &self.cancel);
        crate::homebrew::after_command(command);
        result
    }

    fn vacuum(&self, item: &PlanItem, owners: &[String]) -> Attempt<String> {
        if let Some(verdict) = self.rules.user_protection_of(&item.path) {
            return Err(verdict.reason);
        }
        if let Some(app) = self.rules.apps.running_owner(owners) {
            return Err(format!("{} is open and uses this database. Quit it first before compacting.", app.name));
        }
        let reclaimed = compaction::vacuum(&item.path).map_err(|e| e.to_string())?;
        Ok(if reclaimed > 0 {
            format!("Compacted database and reclaimed {}", format::bytes(reclaimed))
        } else {
            "Database was already compact".into()
        })
    }

    fn leftovers(&self, item: &PlanItem, id: &str, moves: &mut Moves) -> Attempt<()> {
        // Still gone, still that folder, nothing protected.
        let now = self.rules.leftovers(&item.path, id);
        if now.stops() {
            return Err(now.reason);
        }
        if let Some(mount) = MountTable::read().inside(&paths::canonical(&item.path)) {
            return Err(format!("Another disk is mounted inside it, at {}. Unmount it first.", mount.path));
        }
        // Always the Trash, as with an app.
        moves.put(&item.path).map_err(|e| self.explain(&e, &item.path))
    }

    fn uninstall(&self, item: &PlanItem, id: &str, data: &[String], moves: &mut Moves) -> Attempt<Option<String>> {
        // Still the same app, still closed, nothing protected.
        let now = self.rules.uninstall(&item.path, id, data, &self.locations);
        if now.stops() {
            return Err(now.reason);
        }
        // Only data the same rules still match. What's already gone (a
        // Caches item on the same list) is skipped.
        let app = AppBundle::read(&item.path, true).ok_or("This app changed since it was added. Add it again.")?;
        let others = bundles(&self.locations.roots, true);
        let current = data_folders(&app, &others, &self.locations, platform::has_full_disk_access());
        // Always the Trash: an app's data deserves a way back.
        let mut put = |path: &str| moves.put(path);
        put(&item.path).map_err(|e| self.explain(&e, &item.path))?;
        let there = data.iter().filter(|p| std::fs::symlink_metadata(paths::native(p)).is_ok());
        let kept: Vec<&str> =
            there.filter(|p| !current.contains(p) || put(p).is_err()).map(|p| paths::name(p)).collect();
        Ok((!kept.is_empty()).then(|| {
            format!(
                "Kept {} that couldn't be moved: {}",
                plural(kept.len(), "data item"),
                kept[..kept.len().min(3)].join(", ")
            )
        }))
    }
}

/// macOS (SIP, privacy protection), file permissions, a read-only disk, or a
/// file in use on Windows: not something trying again fixes.
fn is_permission_denied(error: &std::io::Error) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    matches!(error.kind(), std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem)
        || (cfg!(windows) && error.raw_os_error() == Some(SHARING_VIOLATION))
}

/// Whether anything in here changed after `time`, or can't be checked: an old
/// folder can hold a file written a second ago.
pub(crate) fn has_changed_since(path: &std::path::Path, time: i64) -> bool {
    let Ok(info) = std::fs::symlink_metadata(path) else { return true };
    let modified = info.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    if modified.is_none_or(|m| m.as_secs() as i64 > time) {
        return true;
    }
    info.is_dir()
        && std::fs::read_dir(path)
            .map_or(true, |mut entries| entries.any(|e| e.map_or(true, |e| has_changed_since(&e.path(), time))))
}

/// "Google", "JetBrains": a vendor folder's own folders name the apps
/// ("Chrome", "IntelliJIdea2025.1"). An identifier already says it all.
fn vendor_folders(child: &str, is_directory: bool) -> Vec<String> {
    if !is_directory || paths::name(child).contains('.') {
        return Vec::new();
    }
    let mut names = paths::names_in(child);
    names.retain(|n| !n.starts_with('.'));
    names.sort();
    names.truncate(32);
    names
}

/// Whether removing `path` could ever be allowed, whoever is running.
pub fn can_remove(rules: &Rules, path: &str) -> bool {
    rules.assess(path, true).level != Level::Blocked
}
