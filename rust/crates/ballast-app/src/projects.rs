//! Repositories and other projects, and the extra Git worktrees they still
//! have: what both apps say about them, and what's asked first.

use ballast_core::dates;
use ballast_core::projects::{self, Project, Sort};

use super::cleanup::View;
use super::text::{self, plural};
use super::tools::Tree;

pub const NOTE: &str =
    "Builds, dependencies and caches come back with the next build. Extra worktrees are whole checkouts.";
pub const READING: &str = "Looking for projects…";
pub const FILTER: &str = "Filter projects";
pub const ASKING: &str = "Asking Git…";
/// On what shows a project's build folders in Clean Up.
pub const CLEAN: &str = "Clean…";
pub const CLEAN_HINT: &str = "Shows its build folders in Clean Up";
pub const REMOVE: &str = "Remove…";
pub const REMOVING: &str = "Removing a worktree";

pub const SORTS: [(Sort, &str); 3] =
    [(Sort::Reclaim, "Biggest Builds"), (Sort::Changed, "Longest Unused"), (Sort::Name, "Name")];

/// Which of them match what was typed, by where they are. Found in the path
/// as it's shown, too.
pub fn matching(all: &[Project], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let matches = |path: &str| path.to_lowercase().contains(&query);
    (0..all.len()).filter(|&i| matches(&all[i].path) || matches(&text::path(&all[i].path))).collect()
}

/// In this order, and which of them match.
pub fn arrange(all: &mut [Project], sort: Sort, query: &str) -> Vec<usize> {
    projects::sort(all, sort);
    matching(all, query)
}

/// An icon, a title and a note for a list with nothing in it.
pub fn nothing(has_any: bool) -> (&'static str, &'static str, &'static str) {
    if has_any {
        ("search", "No project matches", "Try part of its name or its folder.")
    } else {
        ("git-branch", "No projects found", "Repositories and build folders are listed here.")
    }
}

pub fn icon(project: &Project) -> &'static str {
    if project.is_repository { "git-branch" } else { "folder" }
}

/// "3 build folders · changed 2 months ago"
pub fn note(project: &Project) -> String {
    let changed = project.changed.and_then(text::known);
    let changed = changed.map_or("last change not known".to_owned(), |c| format!("changed {}", dates::ago(c)));
    if project.folders.is_empty() {
        return changed;
    }
    format!("{} · {changed}", plural(project.folders.len(), "build folder"))
}

/// What its builds take up, where it has some.
pub fn size(project: &Project) -> Option<String> {
    if project.folders.is_empty() { None } else { project.reclaim().phrase() }
}

/// What opens the list of them.
pub fn worktrees(project: &Project) -> String {
    plural(project.worktrees, "worktree")
}

/// Clean Up with this project's build folders: it lists them too, with what
/// may go and why.
pub fn builds(path: &str) -> View {
    View { query: format!("{path}/"), ..View::default() }
}

/// Why a worktree can't be removed, or that it can.
pub fn verdict(tree: &Tree) -> &str {
    tree.blocked.as_deref().unwrap_or("Nothing in it would be lost. Its branch stays.")
}

/// What's asked before one is removed, what that means, and what the button
/// that says yes is called.
pub fn question(tree: &Tree) -> (String, Vec<String>, String) {
    let mut lines = vec![
        format!("Git deletes the folder {}. It doesn't go to the Trash.", text::path(&tree.tree.path)),
        "Nothing in it is changed, untracked or ignored, besides build output. Its branch and commits stay in the repository."
            .into(),
    ];
    lines.extend(tree.unpushed.clone());
    (format!("Remove the worktree {}?", tree.tree.label()), lines, "Remove Worktree".into())
}

#[cfg(test)]
mod tests {
    use ballast_core::worktrees::Worktree;

    use super::*;

    fn project(path: &str, changed: Option<i64>) -> Project {
        Project { path: path.into(), is_repository: true, folders: Vec::new(), worktrees: 2, changed }
    }

    #[test]
    fn they_are_found_by_where_they_are() {
        let home = ballast_core::paths::home();
        let mut all = vec![project(&format!("{home}/Work/b10"), None), project("/srv/Web/b2", None)];
        assert_eq!(arrange(&mut all, Sort::Name, ""), [0, 1]);
        assert_eq!((all[0].name(), all[1].name()), ("b2", "b10"));
        assert_eq!(matching(&all, " web "), [0]);
        // As it's shown, and as it is.
        assert_eq!((matching(&all, &text::path(&all[1].path)), matching(&all, home)), (vec![1], vec![1]));
        assert!(matching(&all, "zzz").is_empty());
    }

    #[test]
    fn what_is_not_known_is_said() {
        assert_eq!(note(&project("/a", None)), "last change not known");
        // A clock that was never set.
        assert_eq!(note(&project("/a", Some(12))), "last change not known");
        assert!(note(&project("/a", Some(1_700_000_000))).starts_with("changed "));
        assert_eq!((size(&project("/a", None)), worktrees(&project("/a", None))), (None, "2 worktrees".into()));
        assert_eq!(builds("/a").query, "/a/");
    }

    #[test]
    fn removing_a_worktree_says_what_stays() {
        let tree = Worktree {
            path: "/srv/app-fix".into(),
            head: "1".into(),
            branch: Some("refs/heads/fix".into()),
            is_main: false,
            is_locked: false,
            is_prunable: false,
        };
        let mut tree =
            Tree { tree, bytes: None, blocked: None, unpushed: Some("1 commit isn't on any remote.".into()) };
        let (title, texts, _) = question(&tree);
        assert!(title == "Remove the worktree fix?" && texts[1].contains("branch and commits stay"));
        assert_eq!(texts[2], "1 commit isn't on any remote.");
        assert!(verdict(&tree).starts_with("Nothing in it would be lost"));
        tree.blocked = Some("It has changes.".into());
        assert_eq!(verdict(&tree), "It has changes.");
    }
}
