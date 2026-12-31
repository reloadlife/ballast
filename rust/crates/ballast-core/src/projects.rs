//! Projects: each repository, or folder with build output outside one, with
//! everything in it that a build makes again.

use std::collections::{BTreeMap, HashMap};

use crate::catalog::Found;
use crate::cleaner::can_remove;
use crate::paths::{self, join};
use crate::reader::Reader;
use crate::reclaim::Reclaim;
use crate::safety::Rules;
use crate::text::natural;
use crate::{Result, suggestions, worktrees};

#[derive(Debug, Clone)]
pub struct Project {
    /// Display path of its root.
    pub path: String,
    pub is_repository: bool,
    /// Its build folders, largest first; those in its linked worktrees too.
    pub folders: Vec<Found>,
    /// Linked worktrees Git has registered, the main one left out.
    pub worktrees: usize,
    /// The last change anywhere in it, or the last commit, checkout or
    /// staging. Unix seconds.
    pub changed: Option<i64>,
}

impl Project {
    pub fn name(&self) -> &str {
        paths::name(&self.path)
    }

    pub fn reclaim(&self) -> Reclaim {
        Reclaim::total(self.folders.iter().map(Found::reclaim))
    }

    /// Nothing has changed in it for `days`. Unknown isn't idle.
    pub fn is_idle(&self, days: i64, now: i64) -> bool {
        self.changed.is_some_and(|changed| now - changed > days * 86_400)
    }
}

/// What `.git` is inside a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitLink {
    Folder,
    /// A linked worktree or submodule: a file that says where the repository
    /// is ("gitdir: …").
    File(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// What surely comes back first.
    Reclaim,
    /// Longest unused first.
    Changed,
    Name,
}

/// How `group` learns about repositories; from the disk outside tests.
struct Lookup<'a> {
    home: &'a str,
    worktrees: &'a dyn Fn(&str) -> usize,
    last_activity: &'a dyn Fn(&str) -> Option<i64>,
    git: &'a dyn Fn(&str) -> Option<GitLink>,
}

/// Every project in an index. `rules` needn't know what's running.
pub fn all(reader: &Reader, rules: &Rules) -> Result<Vec<Project>> {
    let mut folders = suggestions::build_folders(reader, &rules.home)?;
    // Installed software (/opt, /usr/lib) isn't anyone's project.
    folders.retain(|f| paths::is_inside(&f.target.path, &rules.home) || can_remove(rules, &f.target.path));
    Ok(on_disk(folders, &worktrees::repositories(reader)?))
}

fn on_disk(folders: Vec<Found>, repositories: &[String]) -> Vec<Project> {
    let lookup = Lookup {
        home: paths::home(),
        worktrees: &worktrees::registered,
        last_activity: &worktrees::last_activity,
        git: &link,
    };
    group(folders, repositories, &lookup)
}

/// One project for each root. Repositories without build output come along,
/// so their worktrees can still be reached.
fn group(folders: Vec<Found>, repositories: &[String], lookup: &Lookup) -> Vec<Project> {
    let links = std::cell::RefCell::new(HashMap::new());
    let link = |folder: &str| -> Option<GitLink> {
        links.borrow_mut().entry(folder.to_owned()).or_insert_with(|| (lookup.git)(folder)).clone()
    };
    let mut projects: BTreeMap<String, (bool, Vec<Found>)> = BTreeMap::new();
    for found in folders {
        let holder = holder(&found);
        let root = root(&holder, lookup.home, &link);
        let is_repository = root.is_some();
        projects.entry(root.unwrap_or(holder)).or_insert((is_repository, Vec::new())).1.push(found);
    }
    for path in repositories {
        // A linked worktree picked by hand belongs to its repository.
        if !projects.contains_key(path) && link(path) == Some(GitLink::Folder) {
            projects.insert(path.clone(), (true, Vec::new()));
        }
    }
    projects
        .into_iter()
        .map(|(path, (is_repository, mut folders))| {
            folders.sort_by_key(|f| std::cmp::Reverse(f.reclaim().most()));
            let newest = folders.iter().map(|f| f.project_newest).max().filter(|n| *n > 0);
            let activity = if is_repository { (lookup.last_activity)(&path) } else { None };
            let worktrees = if is_repository { (lookup.worktrees)(&path) } else { 0 };
            Project { is_repository, folders, worktrees, changed: newest.max(activity), path }
        })
        .collect()
}

pub fn sort(projects: &mut [Project], order: Sort) {
    projects.sort_by(|a, b| {
        let first = match order {
            Sort::Reclaim => {
                let (x, y) = (a.reclaim(), b.reclaim());
                y.certain().cmp(&x.certain()).then_with(|| y.most().cmp(&x.most()))
            }
            Sort::Changed => a.changed.unwrap_or(i64::MAX).cmp(&b.changed.unwrap_or(i64::MAX)),
            Sort::Name => std::cmp::Ordering::Equal,
        };
        first.then_with(|| natural(a.name(), b.name())).then_with(|| a.path.cmp(&b.path))
    });
}

/// The folder that holds a build folder: "app" for "app/node_modules".
fn holder(found: &Found) -> String {
    let depth = found.kind.map_or(1, |k| k.depth());
    (0..depth).fold(found.target.path.as_str(), |path, _| paths::parent(path).unwrap_or(path)).to_owned()
}

/// The nearest repository around `folder`, itself included. A linked
/// worktree leads to the repository it belongs to, a submodule to the one
/// it's in. A home folder kept in Git doesn't swallow everything.
fn root(folder: &str, home: &str, git: &dyn Fn(&str) -> Option<GitLink>) -> Option<String> {
    let mut folder = folder;
    while folder != home {
        // Not the top of a disk either.
        let parent = paths::parent(folder)?;
        match git(folder) {
            Some(GitLink::Folder) => return Some(folder.to_owned()),
            Some(GitLink::File(text)) => {
                let Some((_, target)) = text.split_once("gitdir:") else { return Some(folder.to_owned()) };
                let path = paths::display(&resolve(folder, target.trim()));
                // A bare repository's worktree stands for itself.
                return Some(path.rfind("/.git/").map_or(folder, |inside| &path[..inside]).to_owned());
            }
            None => folder = parent,
        }
    }
    None
}

/// Worked out as text: the system would also respell /private/var.
fn resolve(folder: &str, target: &str) -> String {
    let target = paths::normalize_separators(target);
    let has_drive = |path: &str| path.as_bytes().get(1..3) == Some(b":/");
    let is_absolute = target.starts_with('/') || has_drive(&target);
    let mut parts: Vec<&str> =
        if is_absolute { Vec::new() } else { folder.split('/').filter(|p| !p.is_empty()).collect() };
    for part in target.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            parts.pop();
        } else {
            parts.push(part);
        }
    }
    let start = if has_drive(if is_absolute { &target } else { folder }) { "" } else { "/" };
    format!("{start}{}", parts.join("/"))
}

fn link(folder: &str) -> Option<GitLink> {
    let path = join(folder, ".git");
    let info = std::fs::symlink_metadata(paths::native(&path)).ok()?;
    if !info.is_file() {
        return Some(GitLink::Folder);
    }
    // One short line; anything big isn't Git's.
    let text = if info.len() < 4096 { std::fs::read_to_string(paths::native(&path)).ok() } else { None };
    text.map(GitLink::File)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifacts::ArtifactKind;
    use crate::catalog::{Category, CleanAction, Target};

    fn folder(path: &str, bytes: i64, newest: i64) -> Found {
        let mut found = Found::new(Target::new(path, path, Category::Artifacts, Some(CleanAction::Remove)), bytes);
        (found.kind, found.project_newest) = (Some(ArtifactKind::NodeModules), newest);
        found.measured = Some(Reclaim::exactly(bytes));
        found
    }

    fn project(path: &str, folder: Found) -> Project {
        Project { path: path.into(), is_repository: true, folders: vec![folder], worktrees: 0, changed: None }
    }

    #[test]
    fn a_monorepo_its_worktrees_and_submodules_are_one_project() {
        let links = HashMap::from([
            ("/r/mono", GitLink::Folder),
            // Outside the repository, and inside it.
            ("/r/mono-fix", GitLink::File("gitdir: /r/mono/.git/worktrees/mono-fix\n".into())),
            ("/r/mono/.worktrees/a", GitLink::File("gitdir: /r/mono/.git/worktrees/a\n".into())),
            ("/r/mono/libs/sub", GitLink::File("gitdir: ../../.git/modules/libs/sub\n".into())),
            ("/r/quiet", GitLink::Folder),
        ]);
        let folders = vec![
            folder("/r/mono/node_modules", 10, 100),
            folder("/r/mono/packages/web/node_modules", 20, 300),
            folder("/r/mono-fix/node_modules", 5, 0),
            folder("/r/mono/.worktrees/a/node_modules", 6, 0),
            folder("/r/mono/libs/sub/node_modules", 7, 0),
            folder("/r/loose/node_modules", 9, 0),
        ];
        let lookup = Lookup {
            home: "/Users/x",
            worktrees: &|p| if p == "/r/mono" { 2 } else { 0 },
            last_activity: &|p| (p == "/r/quiet").then_some(50),
            git: &|p| links.get(p).cloned(),
        };
        let projects = group(folders, &["/r/mono", "/r/quiet", "/r/mono-fix"].map(String::from), &lookup);
        assert_eq!(projects.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["/r/loose", "/r/mono", "/r/quiet"]);
        let [loose, mono, quiet] = projects.as_slice() else { panic!() };
        assert_eq!(mono.folders.iter().map(|f| f.bytes).collect::<Vec<_>>(), [20, 10, 7, 6, 5]);
        assert_eq!((mono.worktrees, mono.changed), (2, Some(300)));
        assert!(!loose.is_repository && quiet.folders.is_empty());
        let now = crate::sync::unix_now();
        assert!(quiet.is_idle(90, now) && !loose.is_idle(90, now), "unknown isn't idle");
    }

    #[test]
    fn roots_are_found_on_every_system() {
        let at = |place: &'static str| move |p: &str| (p == place).then_some(GitLink::Folder);
        assert_eq!(root("/Users/x/a", "/Users/x", &at("/Users/x")), None, "a home folder in Git");
        assert_eq!(root("C:/code/a/b", "C:/Users/x", &at("C:/code/a")).as_deref(), Some("C:/code/a"));
        assert_eq!(root("C:/a", "C:/Users/x", &at("C:/")), None);
        assert_eq!(resolve("C:/code/a/sub", "../.git/modules/sub"), "C:/code/a/.git/modules/sub");
        assert_eq!(resolve("/x", "D:/r/.git/worktrees/a"), "D:/r/.git/worktrees/a");
        let bare = |_: &str| Some(GitLink::File("gitdir: /r/bare.git/worktrees/a".into()));
        assert_eq!(root("/r/a", "/h", &bare).as_deref(), Some("/r/a"));
    }

    #[test]
    fn what_surely_comes_back_leads() {
        let mut shared = folder("/a/n", 900, 0);
        shared.measured = Some(Reclaim::new(Some(0), Some(900)));
        let mut projects = [project("/a", shared), project("/b", folder("/b/n", 100, 0))];
        sort(&mut projects, Sort::Reclaim);
        assert_eq!(projects[0].path, "/b");
        sort(&mut projects, Sort::Name);
        assert_eq!(projects[0].path, "/a");
    }

    /// Real Git: a linked worktree's build folder belongs to the repository.
    #[test]
    fn reads_linked_worktrees_from_disk() {
        let test = worktrees::tests::Repository::new();
        test.git(&test.main, &["worktree", "add", "-q", "-b", "side", &test.path("side")]);
        let folders =
            vec![folder(&test.path("side/node_modules"), 5, 0), folder(&test.path("main/node_modules"), 9, 0)];
        let projects = on_disk(folders, &[]);
        assert_eq!(projects.len(), 1);
        assert_eq!(
            (projects[0].path.as_str(), projects[0].worktrees, projects[0].folders.len()),
            (test.main.as_str(), 1, 2)
        );
    }
}
