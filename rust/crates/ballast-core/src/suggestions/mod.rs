//! What could be cleaned: known places, build folders, and big folders
//! nobody has touched for months.

mod agents;
mod android;
mod archives;
mod databases;
mod docker;
mod ides;
mod lfs;
mod models;
mod photos;
mod recordings;
mod simulators;
#[cfg(test)]
mod source_tests;
mod telegram;
mod temporary;
#[cfg(test)]
pub(crate) mod tests;
mod worktrees;

use std::collections::HashSet;

use crate::catalog::{Catalog, Category, CleanAction, Found, Target};
use crate::cleaner::{PlanItem, can_remove};
use crate::homebrew;
use crate::index::DirRow;
use crate::paths::{self, is_inside};
use crate::preferences::Preferences;
use crate::reader::Reader;
use crate::reclaim::{Reach, Reclaim};
use crate::safety::{Level, Rules, library_bundle};
use crate::sync::unix_now;
use crate::system::System;
use crate::unshared::UnsharedStore;
use crate::{Result, platform, walker};

/// Smaller build folders aren't worth a row.
const ARTIFACT_FLOOR: i64 = 1 << 20;
const STALE_FLOOR: i64 = 500 << 20;
const STALE_LIMIT: usize = 50;

/// What a source works with.
pub struct Context<'a> {
    pub reader: &'a Reader,
    pub home: &'a str,
    pub system: System,
    /// Ask running tools too (`docker system df`, `ollama list`), which can
    /// take seconds.
    pub live_tools: bool,
}

impl Context<'_> {
    /// `path` in the home folder.
    fn at(&self, path: &str) -> String {
        paths::join(self.home, path)
    }

    /// A row for the folder at `path`, if it holds at least `floor`.
    fn folder(
        &self,
        name: impl Into<String>,
        path: String,
        category: Category,
        action: CleanAction,
        floor: i64,
    ) -> Option<Found> {
        let row = self.reader.readable(&path).filter(|r| r.total >= floor)?;
        Some(found(name, path, category, action, &row))
    }
}

fn found(
    name: impl Into<String>,
    path: impl Into<String>,
    category: Category,
    action: CleanAction,
    row: &DirRow,
) -> Found {
    Found::new(Target::new(name, path, category, Some(action)), row.total).newest(row.newest)
}

/// The same for a single file, which the index only lists when it's big.
fn file(name: impl Into<String>, path: String, category: Category, action: CleanAction, floor: i64) -> Option<Found> {
    let info = std::fs::symlink_metadata(paths::native(&path)).ok().filter(|i| i.is_file())?;
    let bytes = walker::measure(&path).filter(|b| *b >= floor)?;
    Some(Found::new(Target::new(name, path, category, Some(action)).file(), bytes).newest(modified(&info)))
}

fn modified(info: &std::fs::Metadata) -> i64 {
    let time = info.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    walker::plausible(time.map_or(0, |t| t.as_secs() as i64))
}

/// Finds suggestions the catalog's fixed places can't: one row for each
/// model, archive, virtual device… Reads the index first and the disk only
/// for what the index points to. Returns nothing on a system it doesn't
/// apply to.
type Source = fn(&Context) -> Vec<Found>;

/// After the temporary folders', in order: of two rows for one path, the
/// first stays.
const SOURCES: &[Source] = &[
    telegram::source,
    photos::source,
    agents::source,
    ides::source,
    databases::source,
    archives::source,
    models::source,
    android::source,
    simulators::source,
    lfs::source,
    docker::source,
    recordings::source,
    worktrees::source,
];

/// Everything worth listing in the startup disk's index.
pub fn all(context: &Context, stale_months: i64, rules: &Rules) -> Result<Vec<Found>> {
    let reader = context.reader;
    // Reading a file's first bytes mustn't download it.
    let _stay = platform::CloudFilesStay::on_this_thread();
    let mut dynamic = temporary::source(context);
    // A build folder in one of these goes with it.
    let temporary: Vec<String> = dynamic.iter().map(|f| f.target.path.clone()).collect();
    dynamic.extend(SOURCES.iter().flat_map(|s| s(context)));
    let mut seen = HashSet::new();
    dynamic.retain(|f| seen.insert(f.target.path.clone()));
    let mut found = known(context, &dynamic)?;
    let builds = outside(build_folders(reader, context.home)?, &temporary);
    found.extend(dynamic);
    found.extend(builds);
    let claimed: HashSet<String> = found.iter().map(|f| f.target.path.clone()).collect();
    found.extend(stale(reader, context.home, stale_months, &claimed, rules)?);
    Ok(found)
}

/// The catalog's places, each without what other rows already count.
fn known(context: &Context, dynamic: &[Found]) -> Result<Vec<Found>> {
    let catalog = Catalog::new(context.system, context.home);
    let taken: HashSet<&str> = dynamic.iter().map(|f| f.target.path.as_str()).collect();
    let mut found = Vec::new();
    for target in &catalog.targets {
        if taken.contains(target.path.as_str()) || is_replaced(&target.path, context.home, dynamic) {
            continue;
        }
        // Some tools clear one folder inside: that one's size, then.
        let cleared = match target.action.as_ref().map(CleanAction::reach) {
            Some(Reach::All { inside: Some(inside) }) => paths::join(&target.path, inside),
            _ => target.path.clone(),
        };
        let Some(row) = context.reader.folder(&cleared)? else { continue };
        let mut result = Found::new(target.clone(), row.total).newest(row.newest);
        if target.action == Some(CleanAction::Contents) {
            // What emptying keeps has rows of its own.
            for kept in catalog.kept_inside(&target.path) {
                result.bytes -= context.reader.folder(kept)?.map_or(0, |r| r.total);
            }
        } else {
            let nested: Vec<&Found> = dynamic.iter().filter(|f| is_inside(&f.target.path, &target.path)).collect();
            for item in &nested {
                if !nested.iter().any(|other| is_inside(&item.target.path, &other.target.path)) {
                    result.bytes -= item.bytes;
                    result.excluding.push(item.target.path.clone());
                }
            }
        }
        // Homebrew's own preview, once it has run, says what goes.
        if target.name == "Homebrew"
            && let Some(bytes) = homebrew::known_cleanup(&target.path)
        {
            if bytes < ARTIFACT_FLOOR {
                continue;
            }
            result.measured = Some(Reclaim::new(None, Some(bytes)));
        }
        if result.bytes > 0 {
            found.push(result);
        }
    }
    Ok(found)
}

/// Places whose contents are listed one by one instead, so the newest one
/// can stay. One row for all of them would take it too.
fn is_replaced(path: &str, home: &str, dynamic: &[Found]) -> bool {
    let archives = paths::join(home, archives::ROOT);
    path == archives && dynamic.iter().any(|f| is_inside(&f.target.path, &archives))
}

/// "app/node_modules" for projects in ~/projects, "~/…" elsewhere at home,
/// the full path anywhere else.
pub fn build_folders(reader: &Reader, home: &str) -> Result<Vec<Found>> {
    let projects = format!("{home}/projects/");
    let rows = reader.artifacts()?.iter().filter(|a| a.bytes >= ARTIFACT_FLOOR).map(|a| {
        let name = a.path.strip_prefix(&projects).map_or_else(|| short(&a.path, home), str::to_owned);
        let target = Target::new(name, a.path.clone(), Category::Artifacts, Some(CleanAction::Remove));
        let mut found = Found::new(target, a.bytes).newest(a.project_newest);
        (found.kind, found.project_newest) = (Some(a.kind), a.project_newest);
        found
    });
    Ok(rows.collect())
}

/// Without those in one of `folders`.
fn outside(mut builds: Vec<Found>, folders: &[String]) -> Vec<Found> {
    builds.retain(|b| !folders.iter().any(|f| b.target.path == *f || is_inside(&b.target.path, f)));
    builds
}

/// Build folders in another drive's index.
pub fn on_drive(reader: &Reader) -> Result<Vec<Found>> {
    build_folders(reader, paths::home())
}

/// `~` for the home folder.
pub fn short(path: &str, home: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// Big folders nothing has changed in for `months`, outermost only.
fn stale(reader: &Reader, home: &str, months: i64, claimed: &HashSet<String>, rules: &Rules) -> Result<Vec<Found>> {
    let cutoff = unix_now() - (months as f64 * 30.44 * 86_400.0) as i64;
    let app_data = match rules.system {
        System::Mac => vec!["Library"],
        System::Linux => vec![".config", ".local", ".cache", ".var"],
        System::Windows => vec!["AppData"],
    };
    let app_data: Vec<String> = app_data.into_iter().map(|p| paths::join(home, p)).collect();
    // Folders that hold a claimed one, looked up instead of compared.
    let holders: HashSet<&str> =
        claimed.iter().flat_map(|p| std::iter::successors(paths::parent(p), |q| paths::parent(q))).collect();
    let is_claimed = |path: &str| {
        holders.contains(path) || std::iter::successors(Some(path), |p| paths::parent(p)).any(|p| claimed.contains(p))
    };
    let mut found: Vec<_> = reader
        .big_folders()?
        .iter()
        // Unknown isn't old.
        .filter(|f| f.row.total >= STALE_FLOOR && f.row.newest > 0 && f.row.newest < cutoff)
        .filter(|f| !app_data.iter().any(|a| is_inside(&f.path, a)) && !is_claimed(&f.path))
        .filter(|f| library_bundle(&f.path).is_none() && can_remove(rules, &f.path))
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    let mut kept: HashSet<&str> = HashSet::new();
    found.retain(|f| {
        let nested = std::iter::successors(paths::parent(&f.path), |p| paths::parent(p)).any(|p| kept.contains(p));
        !nested && kept.insert(&f.path)
    });
    found.sort_by_key(|f| std::cmp::Reverse(f.row.total));
    let row = |f: &&crate::reader::Folder| {
        let target = Target::new(short(&f.path, home), f.path.clone(), Category::Stale, Some(CleanAction::Remove));
        Found::new(target, f.row.total).newest(f.row.newest)
    };
    Ok(found.iter().take(STALE_LIMIT).map(row).collect())
}

/// A suggestion with the verdict it has right now.
#[derive(Debug, Clone)]
pub struct Suggestion {
    pub found: Found,
    pub item: PlanItem,
}

impl Suggestion {
    /// What the command line and agents may clean: safe, on the list, and
    /// something the Trash can give back.
    pub fn can_clean(&self) -> bool {
        self.found.is_bulk_selectable()
            && self.item.safety.level == Level::Safe
            && !self.item.action.is_always_permanent()
    }
}

/// Everything Ballast can clean on the startup disk, biggest first.
pub fn current(reader: &Reader, preferences: &Preferences, rules: &Rules, live_tools: bool) -> Result<Vec<Suggestion>> {
    let context = Context { reader, home: &rules.home, system: rules.system, live_tools };
    let found = all(&context, preferences.stale_months, rules)?;
    let list: Vec<Suggestion> = found
        .into_iter()
        .filter_map(|found| PlanItem::from_found(&found, rules).map(|item| Suggestion { found, item }))
        // Build folders of installed software (/opt, /usr/lib) aren't a project's.
        .filter(|s| {
            let is_build = s.found.target.category == Category::Artifacts;
            !is_build || s.item.safety.level != Level::Blocked || is_inside(&s.item.path, &rules.home)
        })
        .collect();
    Ok(finished(list))
}

/// Build folders on another drive, biggest first.
pub fn current_on_drive(reader: &Reader, rules: &Rules) -> Result<Vec<Suggestion>> {
    let judged = |found: Found| PlanItem::from_found(&found, rules).map(|item| Suggestion { found, item });
    Ok(finished(on_drive(reader)?.into_iter().filter_map(judged).collect()))
}

/// In order, and with what was measured of them.
fn finished(mut list: Vec<Suggestion>) -> Vec<Suggestion> {
    UnsharedStore::load().attach(&mut list);
    list.sort_by_key(|s| std::cmp::Reverse(s.item.bytes));
    list
}

/// What cleaning everything safe at once would take: outermost first, so
/// nothing is counted twice.
pub fn safe<'a>(list: impl IntoIterator<Item = &'a Suggestion>, catalog: &Catalog) -> Vec<&'a Suggestion> {
    let mut list: Vec<&Suggestion> = list.into_iter().filter(|s| s.found.is_bulk_selectable()).collect();
    list.sort_by(|a, b| a.item.path.cmp(&b.item.path));
    let mut kept: Vec<&Suggestion> = Vec::new();
    for suggestion in list {
        let covered = kept.iter().any(|k| catalog.covers(&k.item.path, &k.item.action, &suggestion.item.path));
        if !covered && suggestion.item.is_ready() {
            kept.push(suggestion);
        }
    }
    kept
}
