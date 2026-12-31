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
    // An old folder with something new deep inside.
    sandbox.write("work/cache/job/deep/fresh", "x");
    let old = std::time::SystemTime::now() - Duration::from_secs(3 * 86_400);
    let aged = |path: &str| {
        #[cfg(unix)]
        std::fs::File::open(sandbox.at(path)).unwrap().set_modified(old).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const BACKUP_SEMANTICS: u32 = 0x0200_0000;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).custom_flags(BACKUP_SEMANTICS);
            options.open(paths::native(&sandbox.at(path))).unwrap().set_modified(old).unwrap();
        }
    };
    for path in ["work/cache/job/deep", "work/cache/job"] {
        aged(path);
    }
    sandbox.write("work/cache/old", "x");
    aged("work/cache/old");
    let outcome = first(&mut cleaner, &sandbox.contents());
    assert_eq!(sandbox.has("work/cache/new.tmp"), cfg!(windows), "{outcome:?}");
    assert_eq!(sandbox.has("work/cache/job/deep/fresh"), cfg!(windows), "{outcome:?}");
    assert!(!sandbox.has("work/cache/old"), "{outcome:?}");
}

#[test]
fn emptying_leaves_what_needs_a_look() {
    let sandbox = Sandbox::new();
    for file in
        ["JetBrains/PyCharm2025.1/LocalHistory/changes", "JetBrains/PyCharm2025.1/caches/a", "repo/.git/HEAD", "junk"]
    {
        sandbox.write(&format!("work/cache/{file}"), "x");
    }
    let outcome = first(&mut sandbox.cleaner(&[]), &sandbox.contents());
    assert!(outcome.note.as_deref().is_some_and(|n| n.contains("Kept 2 items to look at first")), "{outcome:?}");
    assert!(sandbox.has("work/cache/JetBrains/PyCharm2025.1/LocalHistory/changes") && !sandbox.has("work/cache/junk"));
    assert!(sandbox.has("work/cache/repo/.git/HEAD"));
    // Not even inside something reviewed by hand by its own path.
    let history =
        sandbox.item("work/cache/JetBrains/PyCharm2025.1/LocalHistory", CleanAction::Remove, Safety::caution("x"));
    assert!(!first(&mut sandbox.cleaner(&[]), &[history]).succeeded());
}

#[test]
fn moves_are_told_as_they_happen_and_a_log_that_fails_stops_it() {
    let sandbox = Sandbox::new();
    for file in ["a", "b", "c"] {
        sandbox.write(&format!("work/cache/ballast log test {file}"), "x");
    }
    let mut cleaner = sandbox.cleaner(&[]);
    cleaner.permanently = false;
    let counts = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = counts.clone();
    cleaner.moved = Some(Box::new(move |_, moves| {
        seen.borrow_mut().push(moves.len());
        if moves.len() == 2 { Err(crate::Error::other("disk full")) } else { Ok(()) }
    }));
    let outcome = first(&mut cleaner, &sandbox.contents());
    assert_eq!((counts.borrow().as_slice(), outcome.moves.len()), (&[1, 2][..], 2), "{outcome:?}");
    assert!(outcome.error.as_deref().is_some_and(|e| e.contains("disk full")) && cleaner.cancel.is_set());
    assert_eq!(paths::names_in(&sandbox.at("work/cache")).len(), 1);
    let mut record = crate::history::CleanupRecord::new(false, crate::history::Origin::Agent);
    record.add(&outcome);
    assert_eq!(record.put_back().0.len(), 2);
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
fn a_repository_in_build_output_is_not_build_output() {
    let sandbox = Sandbox::new();
    let folders = ["own", "inside", "deep", "worktree", "bare", "fetched", "plain"];
    for app in folders {
        sandbox.write(&format!("work/{app}/Cargo.toml"), "x");
        sandbox.write(&format!("work/{app}/target/a/b/c/index.js"), "x");
    }
    sandbox.write("work/own/target/.git/HEAD", "ref: refs/heads/x");
    sandbox.write("work/inside/target/site/.git/HEAD", "ref: refs/heads/x");
    sandbox.write("work/deep/target/a/b/c/.git/HEAD", "ref: refs/heads/x");
    sandbox.write("work/worktree/target/a/b/c/.git", "gitdir: /elsewhere/.git/worktrees/c");
    for part in ["HEAD", "objects/x", "refs/x"] {
        sandbox.write(&format!("work/bare/target/a/b/{part}"), "x");
    }
    sandbox.write("work/fetched/target/_deps/zlib-src/.git/HEAD", "ref: refs/heads/x");
    let clean = |app: &str, permanently: bool| {
        let item = sandbox.item(&format!("work/{app}/target"), CleanAction::Remove, Safety::safe("Build output"));
        let mut cleaner = sandbox.cleaner(&[]);
        cleaner.permanently = permanently;
        first(&mut cleaner, &[item]).error
    };
    for permanently in [false, true] {
        for app in &folders[..5] {
            let error = clean(app, permanently);
            assert!(error.is_some() && sandbox.has(&format!("work/{app}/target/a/b/c/index.js")), "{app}");
        }
    }
    // Someone who looked knew about the first, but not about the second.
    let reviewed = |app: &str| {
        let item = sandbox.item(&format!("work/{app}/target"), CleanAction::Remove, Safety::caution("A repository"));
        first(&mut sandbox.cleaner(&[]), &[item]).error
    };
    assert!(reviewed("own").is_none() && reviewed("inside").unwrap().contains("site"));
    assert_eq!((clean("fetched", true), clean("plain", true)), (None, None));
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

#[test]
fn the_log_knows_what_moved_before_the_folder_is_done() {
    let sandbox = Sandbox::new();
    for file in ["a", "b"] {
        sandbox.write(&format!("work/cache/ballast log test {file}"), "x");
    }
    let log = TrashLog::at(&sandbox.at("trash-log.json"));
    let mut cleaner = sandbox.cleaner(&[]);
    cleaner.permanently = false;
    let mut recorder = Recorder::new(log.clone(), false, Origin::Agent);
    let half = log.clone();
    cleaner.moved = Some(Box::new(move |item, moves| {
        recorder.moved(item, moves)?;
        assert!(half.load()[0].can_put_back(), "the first is written down at once");
        Ok(())
    }));
    let outcome = first(&mut cleaner, &sandbox.contents());
    // The whole way: one record with everything.
    sandbox.write("work/cache/ballast log test c", "x");
    let (_, problem) = cleaner.clean_logged(&sandbox.contents(), Origin::Agent, &log, |_, _| {});
    let mut records = log.load();
    assert_eq!((problem, records.len(), records[1].items.len()), (None, 2, 1));
    assert_eq!(records[1].put_back().0.len(), 1);
    // Leaves nothing in the real Trash.
    records[0].items[0].moves = outcome.moves;
    assert_eq!(records[0].put_back().0.len(), 2);
}

/// Both have to agree: a run's own check doesn't replace the other engine.
#[test]
fn a_second_opinion_holds_beside_a_check() {
    let sandbox = Sandbox::new();
    for file in ["ok/a", "no/a", "checked/a"] {
        sandbox.write(&format!("work/{file}"), "x");
    }
    let mut cleaner = sandbox.cleaner(&[]);
    cleaner.rules.second_opinion = Some(Box::new(|path, _, _| match paths::name(path) {
        "no" => Safety::blocked("the other engine says no"),
        _ => Safety::safe(""),
    }));
    cleaner.check = Some(Box::new(|item| if item.path.ends_with("checked") { Err("changed".into()) } else { Ok(()) }));
    let items =
        ["ok", "no", "checked"].map(|n| sandbox.item(&format!("work/{n}"), CleanAction::Remove, Safety::safe("")));
    let errors: Vec<_> = cleaner.clean(&items, |_, _| {}).into_iter().map(|o| o.error).collect();
    assert_eq!(errors, [None, Some("the other engine says no".to_owned()), Some("changed".to_owned())]);
    assert!(!sandbox.has("work/ok") && sandbox.has("work/no/a") && sandbox.has("work/checked/a"));
}
