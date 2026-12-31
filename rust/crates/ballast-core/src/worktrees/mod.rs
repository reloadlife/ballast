//! A repository's Git worktrees: listing them, and removing one through Git
//! after making sure nothing in it would be lost.
//!
//! These are repositories Ballast merely found on the disk, so nothing their
//! own configuration names may ever run.

#[cfg(test)]
pub(crate) mod tests;

use std::collections::BTreeSet;
use std::time::Duration;

use crate::command::{Run, environment};
use crate::paths::{self, is_inside, join};
use crate::reader::Reader;
use crate::safety::Rules;
use crate::sync::CancelFlag;
use crate::{Error, Result, artifacts};

/// For checking one worktree; a huge or stuck one mustn't hold up the rest.
const CHECK: Duration = Duration::from_secs(10);

/// A repository's own config can name commands for Git to run (a file
/// watcher, hooks, and through a missing object, a remote's transport).
/// None of those may. Filters are handled by `filter_overrides`.
const INERT: [&str; 4] = ["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: String,
    pub head: String,
    /// "refs/heads/main"; None when its HEAD is detached.
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_locked: bool,
    /// Its folder is missing.
    pub is_prunable: bool,
}

impl Worktree {
    pub fn label(&self) -> &str {
        self.branch.as_ref().map_or("Detached HEAD", |b| b.strip_prefix("refs/heads/").unwrap_or(b))
    }
}

/// Whether a worktree's commits are on a remote. Removing a worktree keeps
/// its branch, so this doesn't stop a removal, but whoever decides sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pushed {
    Yes,
    /// Commits on no remote branch, counted up to `MOST_COMMITS`.
    No(usize),
    Unknown,
}

const MOST_COMMITS: usize = 1000;

impl Pushed {
    /// None when there's nothing to say.
    pub fn note(self) -> Option<String> {
        match self {
            Self::Yes => None,
            Self::No(count) if count >= MOST_COMMITS => {
                Some(format!("{MOST_COMMITS} or more commits aren't on any remote."))
            }
            Self::No(1) => Some("1 commit isn't on any remote.".into()),
            Self::No(count) => Some(format!("{count} commits aren't on any remote.")),
            Self::Unknown => Some("Couldn't tell whether its commits are on a remote.".into()),
        }
    }
}

fn executable() -> &'static str {
    if cfg!(target_os = "macos") { "/usr/bin/git" } else { "git" }
}

/// Git, for one job that can be cancelled.
#[derive(Default)]
pub struct Git {
    pub cancel: CancelFlag,
}

impl Git {
    fn run(&self, folder: &str, arguments: &[&str], timeout: Duration) -> Result<String> {
        // `tools` already keeps Git from locking the index or asking for
        // passwords, and drops the caller's own GIT_ variables.
        let mut environment = environment::tools();
        environment.insert("GIT_NO_LAZY_FETCH".into(), "1".into());
        // For versions that don't know the one above. Nothing here needs a
        // remote, and this beats what the repository's config allows.
        environment.insert("GIT_ALLOW_PROTOCOL".into(), "none".into());
        let arguments = [&["-C", folder], &INERT[..], arguments].concat();
        let run = Run::new(executable(), arguments).environment(environment).timeout(timeout).cancel(&self.cancel);
        let output = run.output().map_err(|e| Error::other(e.to_string()))?;
        if output.truncated {
            return Err(Error::other("Git listed too much to look through."));
        }
        if output.succeeded() {
            return Ok(output.text());
        }
        let detail = output.tail();
        Err(Error::other(if detail.is_empty() { format!("git exited with status {}.", output.status) } else { detail }))
    }

    /// The same with the filters `folder`'s repository defines turned off.
    fn run_unfiltered(&self, folder: &str, of: &str, arguments: &[&str], timeout: Duration) -> Result<String> {
        let overrides = self.settings(of)?;
        let arguments: Vec<&str> = overrides.iter().map(String::as_str).chain(arguments.iter().copied()).collect();
        self.run(folder, &arguments, timeout)
    }

    /// What turns off the filters a repository's own config defines. Fails
    /// when that config would make a check mean something else.
    fn settings(&self, of: &str) -> Result<Vec<String>> {
        let listing = self.run(of, &["config", "--list", "--show-scope", "--name-only", "-z"], CHECK)?;
        // The checks would look there, and the removal here.
        if listing.split('\0').any(|name| name.eq_ignore_ascii_case("core.worktree")) {
            return Err(Error::other(
                "Its Git config points at another folder (core.worktree), so what's in this one can't be checked.",
            ));
        }
        filter_overrides(&listing)
    }

    /// The main working tree first.
    pub fn list(&self, repository: &str) -> Result<Vec<Worktree>> {
        Ok(parse(&self.run(repository, &["worktree", "list", "--porcelain", "-z"], CHECK)?))
    }

    /// Why this worktree can't be removed as it is; None when nothing in it
    /// would be lost. `rules` needn't know what's running.
    pub fn check(&self, worktree: &Worktree, rules: &Rules) -> Result<Option<String>> {
        if let Some(reason) = refusal(worktree, rules) {
            return Ok(Some(reason));
        }
        // Git would look inside submodules with their own config; it refuses
        // to remove a worktree that has any, so their state doesn't matter.
        let status = [
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-z",
            "-uall",
            "--ignored=no",
            "--ignore-submodules=dirty",
        ];
        let status = self.run_unfiltered(&worktree.path, &worktree.path, &status, CHECK)?;
        if !status.is_empty() {
            return Ok(Some(CHANGED.into()));
        }
        if let Some(reason) = self.unfinished(&worktree.path)? {
            return Ok(Some(reason));
        }
        // Marked so that `status` doesn't look at them.
        if let Some(name) = hidden_files(&self.run(&worktree.path, &["ls-files", "-v", "-z"], CHECK)?, &worktree.path) {
            return Ok(Some(format!(
                "Git is told not to look for changes in some files ({name}), so there may be some. Undo that with `git update-index --no-skip-worktree --no-assume-unchanged`, then check again."
            )));
        }
        let ignored = self.ignored(&worktree.path, CHECK)?;
        let mut refs = None;
        if worktree.branch.is_none() {
            let holding = ["for-each-ref", "--contains", "HEAD", "--format=%(refname)"];
            let kinds = ["refs/heads", "refs/remotes", "refs/tags"];
            refs = Some(self.run(&worktree.path, &[&holding[..], &kinds[..]].concat(), CHECK)?);
        }
        Ok(verdict(worktree, &ignored, refs.as_deref()))
    }

    /// A rebase, merge or the like that stopped halfway keeps work only in
    /// Git's folder for this worktree, which goes with it.
    fn unfinished(&self, folder: &str) -> Result<Option<String>> {
        const SIGNS: [&str; 8] = [
            "rebase-merge",
            "rebase-apply",
            "MERGE_HEAD",
            "MERGE_AUTOSTASH",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "BISECT_LOG",
            "sequencer",
        ];
        let git = self.run(folder, &["rev-parse", "--absolute-git-dir"], CHECK)?;
        let git = paths::normalize_separators(git.trim_end_matches(['\r', '\n'])).into_owned();
        for sign in SIGNS {
            match std::fs::symlink_metadata(paths::native(&join(&git, sign))) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Ok(_) => {
                    return Ok(Some(
                        "A rebase, merge, cherry-pick, revert or bisect hasn't finished here. Finish or abort it before removing this worktree.".into(),
                    ));
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(None)
    }

    /// Nearly every worktree has build output, so ignored files are listed
    /// apart: folders by name only, without going into them.
    fn ignored(&self, folder: &str, timeout: Duration) -> Result<String> {
        let list = ["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"];
        self.run(folder, &[&["--no-optional-locks"], &list[..]].concat(), timeout)
    }

    pub fn pushed(&self, worktree: &Worktree) -> Pushed {
        let most = format!("--max-count={MOST_COMMITS}");
        let count = ["rev-list", "--count", &most, "HEAD", "--not", "--remotes"];
        match self.run(&worktree.path, &count, CHECK).ok().and_then(|text| text.trim().parse().ok()) {
            Some(0) => Pushed::Yes,
            Some(count) => Pushed::No(count),
            None => Pushed::Unknown,
        }
    }

    /// Lists and checks again right before removing. Never forces, deletes a
    /// branch or prunes another registration. Whoever calls this has asked a
    /// person.
    pub fn remove(&self, worktree: &Worktree, repository: &str, rules: &Rules) -> Result<()> {
        let list = self.list(repository)?;
        let same = |w: &&Worktree| w.path == worktree.path && w.head == worktree.head && w.branch == worktree.branch;
        let Some(current) = list.iter().find(same) else {
            return Err(Error::other("This worktree changed. Refresh and review it again."));
        };
        if let Some(reason) = self.check(current, rules)? {
            return Err(Error::other(reason));
        }
        // Git checks the worktree once more itself.
        let remove = ["worktree", "remove", "--", &current.path];
        self.run_unfiltered(repository, &current.path, &remove, Duration::from_secs(300)).map(drop)
    }

    /// Recognized build folders Git ignores, for cleaning a worktree that
    /// stays.
    pub fn build_folders(&self, worktree: &Worktree) -> Result<Vec<String>> {
        if worktree.is_locked || worktree.is_prunable {
            return Err(Error::other("Unlock or restore this worktree before cleaning its build files."));
        }
        self.settings(&worktree.path)?;
        let root = paths::canonical(&worktree.path);
        let listing = self.ignored(&worktree.path, Duration::from_secs(60))?;
        let folders = listing.split('\0').filter_map(|entry| folder_in(&root, entry));
        // A link among its parents could lead out of the worktree.
        let folders = folders.filter(|f| paths::canonical(f) == *f && is_inside(f, &root));
        Ok(folders.filter(|f| artifacts::is_project_artifact(f)).collect())
    }
}

/// Turns off the filters a repository's own config defines, since comparing
/// a changed file runs them. The person's global ones (Git LFS) stay. A file
/// that then compares as changed only blocks a removal. `listing` is scope
/// and name pairs, each ending in NUL.
fn filter_overrides(listing: &str) -> Result<Vec<String>> {
    let fields: Vec<&str> = listing.split('\0').collect();
    let mut drivers = BTreeSet::new();
    for [scope, name] in fields.as_chunks().0 {
        let is_own = matches!(*scope, "local" | "worktree") && name.starts_with("filter.");
        if let Some((driver, _)) = name.rsplit_once('.').filter(|_| is_own) {
            drivers.insert(driver);
        }
    }
    // `-c` ends the name at the first "=", so such a filter can't be turned off.
    if drivers.iter().any(|d| d.contains('=')) {
        return Err(Error::other(
            "This repository's Git config defines a filter Ballast can't turn off, so it wasn't checked.",
        ));
    }
    let off = |driver: &str| [".clean=", ".process=", ".required=false"].map(|end| format!("{driver}{end}"));
    Ok(drivers.into_iter().flat_map(off).flat_map(|setting| ["-c".to_owned(), setting]).collect())
}

/// Records end in two NULs, so paths with spaces, quotes and newlines
/// survive.
fn parse(text: &str) -> Vec<Worktree> {
    let records = text.split("\0\0").filter(|r| !r.is_empty()).enumerate();
    records
        .filter_map(|(index, record)| {
            let fields: Vec<&str> = record.split('\0').collect();
            let field = |name: &str| fields.iter().find_map(|f| f.strip_prefix(name));
            let has = |name: &str| {
                fields.iter().any(|f| f.strip_prefix(name).is_some_and(|r| r.is_empty() || r.starts_with(' ')))
            };
            Some(Worktree {
                path: fields.first()?.strip_prefix("worktree ")?.to_owned(),
                head: field("HEAD ").unwrap_or("").to_owned(),
                branch: field("branch ").map(str::to_owned),
                is_main: index == 0,
                is_locked: has("locked"),
                is_prunable: has("prunable"),
            })
        })
        .collect()
}

/// What needs no look inside.
fn refusal(worktree: &Worktree, rules: &Rules) -> Option<String> {
    if worktree.is_main {
        return Some("The main working tree stays in place. Clean its build folders to free space.".into());
    }
    let safety = rules.assess(&worktree.path, true);
    if safety.stops() {
        return Some(safety.reason);
    }
    if worktree.is_locked {
        return Some("Locked by Git. Unlock it in your terminal after reviewing why it was locked.".into());
    }
    if worktree.is_prunable {
        return Some("The directory is missing. Review and prune its registration with Git.".into());
    }
    None
}

const CHANGED: &str = "Contains changed or untracked files. Review them before removing this worktree.";

/// A file whose changes Git doesn't report: assumed unchanged (a lowercase
/// letter), or skipped (S) while it's there. `listing` is `ls-files -v`.
fn hidden_files<'a>(listing: &'a str, root: &str) -> Option<&'a str> {
    listing.split('\0').find_map(|line| {
        let (tag, name) = line.split_once(' ')?;
        let is_there = || !paths::is_exact(name) || !is_missing(&join(root, name));
        (tag.starts_with(|c: char| c.is_ascii_lowercase()) || (tag == "S" && is_there())).then_some(name)
    })
}

fn is_missing(path: &str) -> bool {
    std::fs::symlink_metadata(paths::native(path)).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// The decision about a worktree with nothing changed in it. Ignored files
/// block removal when they aren't build output, or hold someone's history.
fn verdict(worktree: &Worktree, ignored: &str, refs: Option<&str>) -> Option<String> {
    let kept = ignored_keepers(ignored, &worktree.path);
    if !kept.is_empty() {
        let more = if kept.len() > 3 { ", …" } else { "" };
        return Some(format!(
            "Contains ignored files that aren't build output ({}{more}). Review them before removing this worktree.",
            kept[..kept.len().min(3)].join(", ")
        ));
    }
    // Shared by all of them, so the look as a whole has an end.
    let mut left = MOST_ENTRIES;
    for folder in ignored.split('\0').filter_map(|e| folder_in(&worktree.path, e)) {
        let name = paths::name(&folder);
        match holds_history(&folder, &mut left) {
            Some(false) => {}
            Some(true) => {
                return Some(format!(
                    "Its {name} folder holds a repository or another worktree. Look inside before removing this worktree."
                ));
            }
            None => {
                return Some(format!(
                    "Its {name} folder is too big or locked to look through for repositories. Clean its build folders first, then check again."
                ));
            }
        }
    }
    if worktree.branch.is_none() && refs.is_none_or(|r| r.trim().is_empty()) {
        return Some("Detached commits have no branch or tag. Create a branch before removing this worktree.".into());
    }
    None
}

const MOST_ENTRIES: usize = 300_000;

/// Whether a repository, a checkout or the like is in `folder`, itself
/// included. Only names are read, up to `left` of them. None when that isn't
/// enough to tell.
fn holds_history(folder: &str, left: &mut usize) -> Option<bool> {
    let mut folders = vec![paths::native(folder)];
    while let Some(folder) = folders.pop() {
        // What makes a folder a repository without a work tree.
        let mut bare = 0;
        for entry in std::fs::read_dir(folder).ok()? {
            let entry = entry.ok()?;
            *left = left.checked_sub(1)?;
            let name = entry.file_name();
            if [".git", ".hg", ".svn", ".jj"].iter().any(|h| name.eq_ignore_ascii_case(h)) {
                return Some(true);
            }
            bare += usize::from(["HEAD", "objects", "refs"].iter().any(|part| name == *part));
            // Links aren't followed: what they lead to stays.
            if entry.file_type().ok()?.is_dir() {
                folders.push(entry.path());
            }
        }
        if bare == 3 {
            return Some(true);
        }
    }
    Some(false)
}

/// Ignored entries worth keeping: anything but recognized build folders and
/// Finder's .DS_Store.
fn ignored_keepers<'a>(listing: &'a str, root: &str) -> Vec<&'a str> {
    let is_kept = |entry: &&str| {
        entry.rsplit('/').next() != Some(".DS_Store")
            && !folder_in(root, entry).is_some_and(|f| artifacts::is_project_artifact(&f))
    };
    listing.split('\0').filter(|e| !e.is_empty()).filter(is_kept).collect()
}

/// The path of a folder ("web/node_modules/") Git listed inside `root`.
fn folder_in(root: &str, entry: &str) -> Option<String> {
    let relative = entry.strip_suffix('/')?;
    let is_plain = !relative.is_empty() && relative.split('/').all(|p| !matches!(p, "" | "." | ".."));
    (is_plain && paths::is_exact(relative)).then(|| join(root, relative))
}

// MARK: Repositories

/// Repositories in the disk index that look like the person's own, most
/// recently used first.
pub fn repositories(reader: &Reader) -> Result<Vec<String>> {
    let mut found = BTreeSet::new();
    for row in reader.db.rows_named([".git"])? {
        let Some(parent) = row.parent else { continue };
        let path = reader.db.path(parent)?;
        let path = if reader.is_startup() { paths::display(&path) } else { path };
        if is_candidate(&path, paths::home()) && is_repository(&path) {
            found.insert(path);
        }
    }
    let mut found: Vec<(i64, String)> = found.into_iter().map(|p| (last_activity(&p).unwrap_or(0), p)).collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    Ok(found.into_iter().map(|(_, path)| path).collect())
}

pub fn is_repository(path: &str) -> bool {
    paths::exists(&join(path, ".git"))
}

/// Linked worktrees Git has registered.
pub fn registered(repository: &str) -> usize {
    paths::names_in(&join(repository, ".git/worktrees")).iter().filter(|n| !n.starts_with('.')).count()
}

/// Whether a repository found on disk is worth listing: not Homebrew's taps,
/// a tool's install in a hidden folder, dependencies or caches.
fn is_candidate(path: &str, home: &str) -> bool {
    let own = ["Library", "AppData"].map(|f| join(home, f));
    let system = [
        "/Library",
        "/System",
        "/Applications",
        "/private",
        "/usr",
        "/opt/homebrew",
        "/home/linuxbrew",
        "/Volumes/Recovery",
        "C:/Program Files",
        "C:/Program Files (x86)",
        "C:/ProgramData",
        "C:/Windows",
    ];
    let excluded = own.iter().map(String::as_str).chain(system);
    if excluded.into_iter().any(|root| path == root || is_inside(path, root)) {
        return false;
    }
    let skipped =
        ["node_modules", "Pods", "Carthage", "vendor", "bower_components", "site-packages", "DerivedData", "Taps"];
    !path.split('/').any(|part| part.starts_with('.') || skipped.contains(&part))
}

/// When a repository was last worked in: commits, checkouts, staging. Unix
/// seconds.
pub fn last_activity(repository: &str) -> Option<i64> {
    let modified = |file: &str| {
        let info = std::fs::symlink_metadata(paths::native(&join(repository, file))).ok()?;
        let since = info.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(since.as_secs() as i64)
    };
    [".git/index", ".git/HEAD", ".git/logs/HEAD", ".git"].into_iter().filter_map(modified).max()
}
