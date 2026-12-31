use super::*;
use crate::safety::Safety;

/// A home folder of its own, on the real one's disk so the Trash works.
struct Sandbox {
    _dir: tempfile::TempDir,
    root: String,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("ballast-test-").tempdir().unwrap();
        let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
        std::fs::create_dir_all(paths::native(&join(&root, "work/cache"))).unwrap();
        Self { _dir: dir, root }
    }
    fn at(&self, path: &str) -> String {
        join(&self.root, path)
    }
    fn write(&self, path: &str, text: &str) -> String {
        let path = self.at(path);
        std::fs::create_dir_all(paths::native(paths::parent(&path).unwrap())).unwrap();
        std::fs::write(paths::native(&path), text).unwrap();
        path
    }
    fn has(&self, path: &str) -> bool {
        paths::exists(&self.at(path))
    }
    fn cleaner(&self, protected: &[&str]) -> Cleaner<'static> {
        let protected: Vec<String> = protected.iter().map(|p| self.at(p)).collect();
        let mut cleaner = Cleaner::new(Rules::new(System::CURRENT, &self.root, Inventory::default(), &protected));
        cleaner.permanently = true;
        // Not the temporary folder these are in, whose newest files stay.
        cleaner.rules.temporary = self.at("temporary");
        cleaner.staging = self.at("staging");
        cleaner
    }
    fn item(&self, path: &str, action: CleanAction, safety: Safety) -> PlanItem {
        let path = self.at(path);
        let reclaim = crate::reclaim::Reclaim::unmeasured(1, &action);
        PlanItem { name: "x".into(), path, bytes: 1, action, is_directory: true, safety, included: true, reclaim }
    }
    fn contents(&self) -> [PlanItem; 1] {
        [self.item("work/cache", CleanAction::Contents, Safety::safe("cache"))]
    }
}

fn first(cleaner: &mut Cleaner, items: &[PlanItem]) -> Outcome {
    cleaner.clean(items, |_, _| {}).remove(0)
}

#[test]
fn emptying_keeps_what_is_protected_or_listed_on_its_own() {
    let sandbox = Sandbox::new();
    for file in ["junk/a", "loose.tmp", "keep/a", "pip/http/a", "deep/keep/a", "repo/.git/HEAD"] {
        sandbox.write(&format!("work/cache/{file}"), "x");
    }
    let mut cleaner = sandbox.cleaner(&["work/cache/keep", "work/cache/deep/keep"]);
    cleaner.kept.push(sandbox.at("work/cache/pip"));
    let outcome = first(&mut cleaner, &sandbox.contents());
    assert!(outcome.succeeded(), "{outcome:?}");
    assert!(outcome.note.unwrap().contains("Kept 2 items protected"));
    assert!(!sandbox.has("work/cache/junk") && !sandbox.has("work/cache/loose.tmp"));
    assert!(
        sandbox.has("work/cache/keep/a")
            && sandbox.has("work/cache/pip/http/a")
            && sandbox.has("work/cache/deep/keep/a")
    );
    // The folder itself, protected now, isn't emptied at all.
    sandbox.write("work/cache/junk/a", "x");
    assert!(!first(&mut sandbox.cleaner(&["work"]), &sandbox.contents()).succeeded());
    assert!(sandbox.has("work/cache/junk/a"));
}

#[test]
fn an_open_apps_cache_stays() {
    let sandbox = Sandbox::new();
    for file in ["Google/Chrome/a", "com.example.editor/a", "other/a"] {
        sandbox.write(&format!("work/cache/{file}"), "x");
    }
    let app = |name: &str, id: &str| crate::apps::RunningApp {
        name: name.into(),
        id: id.into(),
        pid: 1,
        path: String::new(),
    };
    let mut cleaner = sandbox.cleaner(&[]);
    cleaner.rules.apps.running = vec![app("Chrome", "com.google.Chrome"), app("Editor", "com.example.editor")];
    let outcome = first(&mut cleaner, &sandbox.contents());
    let note = outcome.note.unwrap();
    assert!(note.contains("Kept caches of open apps") && note.contains("Chrome") && note.contains("Editor"), "{note}");
    assert!(
        sandbox.has("work/cache/Google/Chrome/a")
            && sandbox.has("work/cache/com.example.editor/a")
            && !sandbox.has("work/cache/other")
    );
}

#[test]
fn windows_keeps_todays_temporary_files() {
    let sandbox = Sandbox::new();
    sandbox.write("work/cache/new.tmp", "x");
    let mut cleaner = sandbox.cleaner(&[]);
    cleaner.rules.temporary = sandbox.at("work/cache");
    let outcome = first(&mut cleaner, &sandbox.contents());
    assert_eq!(sandbox.has("work/cache/new.tmp"), cfg!(windows), "{outcome:?}");
}

#[test]
fn an_empty_folder_is_done_and_a_stopped_one_is_not() {
    let sandbox = Sandbox::new();
    assert!(first(&mut sandbox.cleaner(&[]), &sandbox.contents()).succeeded());
    sandbox.write("work/cache/a", "x");
    let mut cleaner = sandbox.cleaner(&[]);
    let cancel = cleaner.cancel.clone();
    let outcome = cleaner.clean(&sandbox.contents(), |_, _| cancel.set()).remove(0);
    assert!(outcome.error.unwrap().contains("Stopped") && sandbox.has("work/cache/a"));
}

#[test]
fn big_permanent_deletes_move_aside_and_leftovers_are_swept() {
    let sandbox = Sandbox::new();
    sandbox.write("work/cache/big/inner/blob", "x");
    sandbox.write("staging/leftover/a", "x");
    let mut cleaner = sandbox.cleaner(&[]);
    cleaner.staging_threshold = 0;
    let outcome = first(&mut cleaner, &[sandbox.item("work/cache/big", CleanAction::Remove, Safety::caution("x"))]);
    assert!(outcome.succeeded() && outcome.note.is_none(), "{outcome:?}");
    assert!(!sandbox.has("work/cache/big") && paths::names_in(&sandbox.at("staging")).is_empty());
}

#[test]
fn everything_is_checked_again_right_before() {
    let sandbox = Sandbox::new();
    sandbox.write("work/keep/a", "x");
    sandbox.write("work/repo/.git/HEAD", "x");
    let remove = |path: &str, safety: Safety| sandbox.item(path, CleanAction::Remove, safety);
    // Protected since it was added.
    assert!(!first(&mut sandbox.cleaner(&["work/keep"]), &[remove("work/keep", Safety::safe("earlier"))]).succeeded());
    // Safe when added, needs a look now.
    let repo = first(&mut sandbox.cleaner(&[]), &[remove("work/repo", Safety::safe("earlier"))]);
    assert!(repo.error.unwrap().contains("needs review"));
    assert!(
        first(&mut sandbox.cleaner(&[]), &[remove("work/gone", Safety::safe("earlier"))])
            .error
            .unwrap()
            .contains("no longer")
    );
    assert!(sandbox.has("work/keep/a") && sandbox.has("work/repo/.git/HEAD"));
    // Not ticked, open or blocked: never even tried.
    let mut unticked = remove("work/repo", Safety::caution("x"));
    unticked.included = false;
    assert!(sandbox.cleaner(&[]).clean(&[unticked, remove("work/keep", Safety::blocked("x"))], |_, _| {}).is_empty());
}

#[test]
fn worktrees_are_left_to_git() {
    let sandbox = Sandbox::new();
    std::fs::create_dir_all(paths::native(&sandbox.at("main/.git/worktrees/feature"))).unwrap();
    sandbox.write("work/trees/repo/feature/.git", &format!("gitdir: {}\n", sandbox.at("main/.git/worktrees/feature")));
    sandbox.write("work/trees/old/x/.git", "gitdir: /nowhere-ballast/.git/worktrees/x\n");
    let at = |path: &str| sandbox.at(path);
    assert_eq!(linked_worktree(&at("work/trees")).as_deref(), Some("repo/feature"));
    assert_eq!((linked_worktree(&at("work/trees/old")), linked_worktree(&at("work/trees/repo/feature"))), (None, None));
    assert_eq!(orphaned_checkout(&at("work/trees/old")).as_deref(), Some("x"));
    assert_eq!(orphaned_checkout(&at("work/trees/old/x")).as_deref(), Some("x"));
    assert_eq!(orphaned_checkout(&at("work/trees/repo")), None);
    let clean = |path: &str, safety: Safety| {
        first(&mut sandbox.cleaner(&[]), &[sandbox.item(path, CleanAction::Remove, safety)]).succeeded()
    };
    assert!(!clean("work/trees", Safety::caution("x")));
    // Unreviewed it stays; reviewed by hand it goes.
    assert!(!clean("work/trees/old", Safety::safe("x")) && sandbox.has("work/trees/old"));
    assert!(clean("work/trees/old", Safety::caution("x")) && !sandbox.has("work/trees/old"));
    assert!(sandbox.has("work/trees/repo/feature/.git"));
}

#[test]
fn what_goes_to_the_trash_comes_back() {
    let sandbox = Sandbox::new();
    sandbox.write("work/ballast round trip/file", "mine");
    let mut cleaner = sandbox.cleaner(&[]);
    cleaner.permanently = false;
    let outcome =
        first(&mut cleaner, &[sandbox.item("work/ballast round trip", CleanAction::Remove, Safety::caution("x"))]);
    assert!(outcome.succeeded() && outcome.moves.len() == 1 && !sandbox.has("work/ballast round trip"), "{outcome:?}");
    let mut record = crate::history::CleanupRecord::new(false, crate::history::Origin::Agent);
    assert!(record.add(&outcome) && record.can_put_back());
    let (restored, problems) = record.put_back();
    assert!(restored.len() == 1 && problems.is_empty() && sandbox.has("work/ballast round trip/file"), "{problems:?}");
}

#[test]
fn commands() {
    assert_eq!(first_token(" npm cache clean").as_deref(), Some("npm"));
    assert_eq!(first_token(r"'/a b/it'\''s' -x").as_deref(), Some("/a b/it's"));
    assert_eq!(first_token("'open"), None);
    let path = crate::command::environment::path();
    assert!(missing_tool("ballast-no-such-tool cleanup", path).unwrap().contains("isn't installed"));
    assert_eq!(missing_tool("true", path), None);
    assert!(
        commands::failure("docker system prune", 1, "x\nCannot connect to the Docker daemon at unix:///x")
            .contains("isn't running")
    );
    assert_eq!(commands::failure("npm x", 1, "a\nbroke\n\u{1b}[0m\n"), "`npm x` failed: broke");
    assert_eq!(commands::failure("npm x", 3, ""), "`npm x` failed: exit status 3");
    assert!(
        crate::docker::is_local_endpoint(" unix:///var/run/docker.sock\n")
            && !crate::docker::is_local_endpoint("ssh://me@server")
    );
}

#[cfg(unix)]
mod permissions {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Root ignores permissions.
    fn applies() -> bool {
        // SAFETY: takes no arguments and can't fail.
        unsafe { libc::geteuid() != 0 }
    }

    fn set(path: &str, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_few_protected_entries_are_a_note_and_nothing_else_a_failure() {
        if !applies() {
            return;
        }
        let sandbox = Sandbox::new();
        sandbox.write("work/cache/locked/file", "kept");
        sandbox.write("work/cache/junk", "x");
        let locked = sandbox.at("work/cache/locked");
        set(&locked, 0o555);
        let good = first(&mut sandbox.cleaner(&[]), &sandbox.contents());
        let failed = first(&mut sandbox.cleaner(&[]), &sandbox.contents());
        set(&locked, 0o755);
        assert!(good.succeeded() && good.note.as_deref().is_some_and(|n| n.contains("protects")), "{good:?}");
        assert!(failed.error.as_deref().is_some_and(|e| e.contains("protects everything")), "{failed:?}");
        assert!(sandbox.has("work/cache/locked/file") && !sandbox.has("work/cache/junk"));
    }
}
