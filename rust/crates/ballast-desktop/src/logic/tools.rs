//! What the pages beyond cleaning ask of the core. Like `engine`, only ever
//! called off the UI thread.

use ballast_core::apps::Inventory;
use ballast_core::catalog::{Catalog, CleanAction};
use ballast_core::cleaner::{Cleaner, PlanItem};
use ballast_core::duplicates::{self, Choice};
use ballast_core::growth::{self, GrowthStore, Period, Summary};
use ballast_core::homebrew::{Failure, Homebrew, Package};
use ballast_core::preferences::Preferences;
use ballast_core::projects::{self, Project};
use ballast_core::reader::Reader;
use ballast_core::safety::{Level, Rules};
use ballast_core::scan::{self, Job};
use ballast_core::sync::{CancelFlag, few_at_a_time, unix_now_f64};
use ballast_core::worktrees::{Git, Worktree};
use ballast_core::{Error, Result, paths, platform, suggestions};

use super::duplicates::Planned;
use super::engine::{CleanReport, cleaned};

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
    result.map_err(|Failure { message, command }| {
        let command = command.map_or(String::new(), |c| format!(" Run this in a terminal instead: {c}"));
        Error::other(format!("{message}{command}"))
    })
}
