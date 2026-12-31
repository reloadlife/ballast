use std::process::Command;

use super::*;
use crate::apps::Inventory;
use crate::system::System;

/// A repository with one commit, in a folder of its own, made with plain
/// Git that knows no settings but its own.
pub(crate) struct Repository {
    _dir: tempfile::TempDir,
    root: String,
    pub main: String,
}

impl Repository {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
        let main = join(&root, "main");
        std::fs::create_dir(&main).unwrap();
        let repository = Self { _dir: dir, root, main };
        repository.git(&repository.main, &["init", "-q", "--initial-branch=main"]);
        repository.write("main/tracked", "same\n");
        repository.write("main/.gitignore", "ignored\nnode_modules/\nsecrets/\n");
        repository.write("main/package.json", "{}");
        repository.commit(&repository.main);
        repository
    }

    pub fn path(&self, name: &str) -> String {
        join(&self.root, name)
    }

    pub fn git(&self, folder: &str, arguments: &[&str]) -> String {
        let mut command = Command::new("git");
        command.args(["-C", folder, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]);
        command.args(["-c", "core.autocrlf=false"]).args(arguments);
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" });
        let output = command.output().unwrap();
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.path(path);
        std::fs::create_dir_all(paths::parent(&path).unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// What Git keeps while it's in the middle of something.
    fn leave(&self, folder: &str, file: &str) {
        let git = self.git(folder, &["rev-parse", "--absolute-git-dir"]);
        let path = join(&git, file);
        std::fs::create_dir_all(paths::parent(&path).unwrap()).unwrap();
        std::fs::write(path, "x\n").unwrap();
    }

    fn commit(&self, folder: &str) {
        self.git(folder, &["add", "."]);
        self.git(folder, &["commit", "-q", "--allow-empty", "-m", "x"]);
    }

    fn worktree(&self, name: &str) -> Worktree {
        let path = self.path(name);
        Git::default().list(&self.main).unwrap().into_iter().find(|w| w.path == path).expect("listed")
    }
}

/// As if the temporary folder were an ordinary one in a home folder.
fn rules(repository: &Repository) -> Rules<'static> {
    Rules::new(System::CURRENT, &repository.root, Inventory::default(), &[])
}

#[test]
fn porcelain_keeps_unusual_paths() {
    let records = "worktree /tmp/main\0HEAD abc\0branch refs/heads/main\0\0worktree /tmp/a\nb \"c\"\0HEAD def\0detached\0locked reason\0\0worktree /tmp/gone\0HEAD ghi\0prunable gone\0\0";
    let trees = parse(records);
    assert_eq!(trees.len(), 3);
    assert!(trees[0].is_main && trees[0].label() == "main");
    assert_eq!(trees[1].path, "/tmp/a\nb \"c\"");
    assert!(trees[1].is_locked && trees[1].branch.is_none() && !trees[1].is_main);
    assert!(trees[2].is_prunable && !trees[2].is_locked);
}

#[test]
fn a_worktree_goes_only_when_nothing_in_it_would_be_lost() {
    let test = Repository::new();
    let (git, rules) = (Git::default(), rules(&test));
    let folder = test.path("work/feature");
    test.git(&test.main, &["worktree", "add", "-q", "-b", "feature", &folder]);
    let tree = test.worktree("work/feature");
    assert_eq!(git.check(&tree, &rules).unwrap(), None);
    assert!(git.remove(&test.worktree("main"), &test.main, &rules).is_err(), "the main one stays");

    // Build output doesn't hold it up; anything else does, even when the row
    // on screen was clean.
    test.write("work/feature/node_modules/a", "x");
    assert_eq!(git.check(&tree, &rules).unwrap(), None);
    for name in ["untracked", "ignored", "secrets/key", "tracked"] {
        test.write(&format!("work/feature/{name}"), "changed\n");
        assert!(git.check(&tree, &rules).unwrap().is_some(), "{name}");
        assert!(git.remove(&tree, &test.main, &rules).is_err(), "{name}");
        assert!(paths::exists(&join(&folder, name)));
        test.git(&folder, &["clean", "-fdxq"]);
        test.git(&folder, &["restore", "."]);
    }
    test.git(&test.main, &["worktree", "lock", &folder]);
    assert!(git.remove(&tree, &test.main, &rules).unwrap_err().to_string().contains("Locked"));
    test.git(&test.main, &["worktree", "unlock", &folder]);
    let protected = Rules::new(System::CURRENT, &test.root, Inventory::default(), std::slice::from_ref(&folder));
    assert!(git.remove(&tree, &test.main, &protected).unwrap_err().to_string().contains("protected"));

    // A commit since it was listed: look again. Then it goes, and its branch
    // and commit stay.
    test.commit(&folder);
    assert!(git.remove(&tree, &test.main, &rules).unwrap_err().to_string().contains("changed"));
    let tree = test.worktree("work/feature");
    assert_eq!(git.pushed(&tree), Pushed::No(2));
    git.remove(&tree, &test.main, &rules).unwrap();
    assert!(!paths::exists(&folder));
    assert_eq!(test.git(&test.main, &["rev-parse", "feature"]), tree.head);
}

#[test]
fn detached_commits_need_a_branch_first() {
    let test = Repository::new();
    let (git, rules) = (Git::default(), rules(&test));
    test.git(&test.main, &["worktree", "add", "-q", "--detach", &test.path("work/loose")]);
    test.commit(&test.path("work/loose"));
    let tree = test.worktree("work/loose");
    assert!(git.remove(&tree, &test.main, &rules).unwrap_err().to_string().contains("no branch or tag"));
    test.git(&tree.path, &["branch", "saved"]);
    git.remove(&tree, &test.main, &rules).unwrap();
}

#[test]
fn says_what_is_on_no_remote() {
    let test = Repository::new();
    test.git(&test.main, &["worktree", "add", "-q", "-b", "side", &test.path("side")]);
    let head = test.git(&test.main, &["rev-parse", "HEAD"]);
    test.git(&test.main, &["update-ref", "refs/remotes/origin/main", &head]);
    let git = Git::default();
    assert_eq!(git.pushed(&test.worktree("side")), Pushed::Yes);
    test.commit(&test.path("side"));
    assert_eq!(git.pushed(&test.worktree("side")), Pushed::No(1));
    let gone = Worktree { path: test.path("gone"), ..test.worktree("side") };
    assert_eq!(git.pushed(&gone), Pushed::Unknown);
    assert!(Pushed::Unknown.note().is_some() && Pushed::Yes.note().is_none());
}

#[test]
fn only_ignored_build_folders_are_offered() {
    let test = Repository::new();
    test.write("main/node_modules/file", "x");
    test.write("main/secrets/file", "x");
    let main = test.worktree("main");
    assert_eq!(Git::default().build_folders(&main).unwrap(), [test.path("main/node_modules")]);
    let locked = Worktree { is_locked: true, ..main };
    assert!(Git::default().build_folders(&locked).is_err());
}

/// Looking at a repository never runs commands its own config names.
#[test]
fn a_repositorys_config_never_runs_commands() {
    let test = Repository::new();
    let marker = test.path("ran");
    test.write("main/.gitattributes", "tracked filter=evil diff=evil\n");
    test.commit(&test.main);
    test.git(&test.main, &["worktree", "add", "-q", "-b", "side", &test.path("work/side")]);
    let touch = format!("touch '{marker}'");
    test.write("hooks/post-checkout", &format!("#!/bin/sh\n{touch}\n"));
    for (name, value) in [
        ("core.fsmonitor", format!("{touch}; false")),
        ("core.hooksPath", test.path("hooks")),
        ("core.pager", touch.clone()),
        ("core.sshCommand", touch.clone()),
        ("core.alternateRefsCommand", touch.clone()),
        ("diff.evil.textconv", touch.clone()),
        ("diff.external", touch.clone()),
        ("filter.evil.clean", format!("{touch}; cat")),
        ("filter.evil.required", "true".into()),
    ] {
        test.git(&test.main, &["config", name, &value]);
    }
    // The same length and a new date: Git has to read the file to compare it.
    let redate = || {
        let file = std::fs::File::options().write(true).open(test.path("work/side/tracked")).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(90)).unwrap();
    };
    redate();
    test.git(&test.path("work/side"), &["--no-optional-locks", "status", "--porcelain"]);
    assert!(paths::exists(&marker), "the trap itself must work");
    std::fs::remove_file(&marker).unwrap();

    let (git, rules) = (Git::default(), rules(&test));
    let tree = test.worktree("work/side");
    assert_eq!(git.check(&tree, &rules).unwrap(), None);
    git.pushed(&tree);
    git.build_folders(&tree).unwrap();
    git.remove(&tree, &test.main, &rules).unwrap();
    assert!(!paths::exists(&tree.path));
    assert!(!paths::exists(&marker), "something in the repository's config ran");
}

/// Work Git's own answers leave out, each on its own.
#[test]
fn work_that_looks_like_nothing_keeps_a_worktree() {
    type Lay = fn(&Repository, &str);
    let cases: [(&str, Lay); 13] = [
        ("a repository in a build folder", |t, side| {
            t.write("work/side/node_modules/pages/file", "x");
            t.git(&join(side, "node_modules/pages"), &["init", "-q"]);
        }),
        ("another worktree as the build folder", |t, side| {
            let pages = join(side, "node_modules");
            t.git(&t.main, &["worktree", "add", "-q", "-b", "pages", &pages]);
        }),
        ("a bare repository in a build folder", |t, side| {
            t.git(side, &["init", "-q", "--bare", "node_modules/a/b/c/d/store"]);
        }),
        ("skip-worktree", |t, side| {
            t.git(side, &["update-index", "--skip-worktree", "tracked"]);
            t.write("work/side/tracked", "changed\n");
        }),
        ("assume-unchanged", |t, side| {
            t.git(side, &["update-index", "--assume-unchanged", "tracked"]);
            t.write("work/side/tracked", "changed\n");
        }),
        ("a stopped rebase", |t, side| t.leave(side, "rebase-merge/autostash")),
        ("a stopped am", |t, side| t.leave(side, "rebase-apply/next")),
        ("a merge", |t, side| t.leave(side, "MERGE_HEAD")),
        ("a merge's autostash", |t, side| t.leave(side, "MERGE_AUTOSTASH")),
        ("a cherry-pick", |t, side| t.leave(side, "CHERRY_PICK_HEAD")),
        ("a revert", |t, side| t.leave(side, "REVERT_HEAD")),
        ("a bisect", |t, side| t.leave(side, "BISECT_LOG")),
        ("checks pointed elsewhere", |t, side| {
            t.git(&t.main, &["config", "extensions.worktreeConfig", "true"]);
            t.git(side, &["config", "--worktree", "core.worktree", &t.main]);
            t.write("work/side/untracked", "x");
        }),
    ];
    let mut lost = Vec::new();
    for (what, lay) in cases {
        let test = Repository::new();
        let side = test.path("work/side");
        test.git(&test.main, &["worktree", "add", "-q", "-b", "side", &side]);
        let (git, rules, tree) = (Git::default(), rules(&test), test.worktree("work/side"));
        assert_eq!(git.check(&tree, &rules).unwrap(), None, "{what}: before");
        lay(&test, &side);
        let is_called_clean = matches!(git.check(&tree, &rules), Ok(None));
        if is_called_clean || git.remove(&tree, &test.main, &rules).is_ok() || !paths::exists(&side) {
            lost.push(what);
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

/// Sparse checkouts skip files that aren't there: nothing to lose.
#[test]
fn a_skipped_file_that_is_not_there_holds_nothing_up() {
    let test = Repository::new();
    let side = test.path("work/side");
    test.git(&test.main, &["worktree", "add", "-q", "-b", "side", &side]);
    test.git(&side, &["update-index", "--skip-worktree", "tracked"]);
    std::fs::remove_file(join(&side, "tracked")).unwrap();
    let tree = test.worktree("work/side");
    assert_eq!(Git::default().check(&tree, &rules(&test)).unwrap(), None);
}

/// The same however the repository spells it.
#[test]
fn no_way_of_writing_a_config_gets_a_command_run() {
    let ways: [(&str, &str); 5] = [
        ("config", "[filter \"evil\"]\n\tprocess = CMD\n\trequired = true\n"),
        ("config", "[FILTER.evil]\n\tclean = CMD\n\trequired\n[credential]\n\thelper = !CMD\n"),
        ("config", "[include]\n\tpath = more\n"),
        ("config.worktree", "[filter \"evil\"]\n\tclean = CMD\n"),
        ("config.worktree", "[core]\n\tfsmonitor = CMD\n\thooksPath = ../../../../hooks\n"),
    ];
    for (file, text) in ways {
        let test = Repository::new();
        let (marker, side) = (test.path("ran"), test.path("work/side"));
        test.write("main/.gitattributes", "tracked filter=evil\n");
        test.commit(&test.main);
        test.git(&test.main, &["worktree", "add", "-q", "-b", "side", &side]);
        test.git(&test.main, &["config", "extensions.worktreeConfig", "true"]);
        let command = format!("\"touch '{marker}'; cat\"");
        let text = text.replace("!CMD", &format!("\"!touch '{marker}'\"")).replace("CMD", &command);
        test.write("main/.git/more", &format!("[filter \"evil\"]\n\tclean = {command}\n"));
        let place = if file == "config" { "main/.git/config" } else { "main/.git/worktrees/side/config.worktree" };
        let old = std::fs::read_to_string(test.path(place)).unwrap_or_default();
        test.write(place, &format!("{old}\n{text}"));
        let file = std::fs::File::options().write(true).open(join(&side, "tracked")).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(90)).unwrap();
        drop(file);
        // It may fail: only whether the command ran matters.
        Command::new("git").args(["-C", &side, "--no-optional-locks", "status"]).output().unwrap();
        assert!(paths::exists(&marker), "the trap itself must work: {text}");
        std::fs::remove_file(&marker).unwrap();

        let (git, rules) = (Git::default(), rules(&test));
        let tree = test.worktree("work/side");
        let verdict = git.check(&tree, &rules);
        git.pushed(&tree);
        let _ = git.build_folders(&tree);
        if matches!(verdict, Ok(None)) {
            git.remove(&tree, &test.main, &rules).unwrap();
        }
        assert!(!paths::exists(&marker), "ran: {text}");
    }
}

/// A missing object makes Git ask a partial clone's remote for it, over
/// whatever command the repository names for ssh.
#[test]
fn a_missing_object_is_never_fetched() {
    let test = Repository::new();
    let (marker, side) = (test.path("ran"), test.path("work/side"));
    test.git(&test.main, &["worktree", "add", "-q", "-b", "side", &side]);
    test.write("work/side/new", "new\n");
    test.commit(&side);
    let missing = test.git(&side, &["rev-parse", "HEAD^{tree}"]);
    // Something staged, so Git compares with that tree.
    test.write("work/side/staged", "x\n");
    test.git(&side, &["add", "."]);
    for (name, value) in [
        ("core.repositoryFormatVersion", "1"),
        ("extensions.partialClone", "origin"),
        ("remote.origin.promisor", "true"),
        ("remote.origin.url", "ssh://ballast.invalid/x"),
        ("protocol.ssh.allow", "always"),
        ("core.sshCommand", &format!("touch '{marker}'; false")),
    ] {
        test.git(&test.main, &["config", name, value]);
    }
    let object = test.path(&format!("main/.git/objects/{}/{}", &missing[..2], &missing[2..]));
    let mut permissions = std::fs::metadata(&object).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&object, permissions).unwrap();
    std::fs::remove_file(&object).unwrap();
    Command::new("git").args(["-C", &side, "status", "--porcelain"]).output().unwrap();
    assert!(paths::exists(&marker), "the trap itself must work");
    std::fs::remove_file(&marker).unwrap();

    let git = Git::default();
    let tree = test.worktree("work/side");
    git.pushed(&tree);
    let verdict = git.check(&tree, &rules(&test));
    assert!(!matches!(verdict, Ok(None)), "what can't be read isn't clean");
    assert!(!paths::exists(&marker), "something was fetched");
}

#[test]
fn only_the_repositorys_own_filters_are_turned_off() {
    assert!(filter_overrides("global\0filter.lfs.clean\0local\0core.bare\0").unwrap().is_empty());
    assert_eq!(
        filter_overrides("local\0filter.a.b.clean\0worktree\0filter.a.b.process\0").unwrap(),
        ["-c", "filter.a.b.clean=", "-c", "filter.a.b.process=", "-c", "filter.a.b.required=false"]
    );
    assert!(filter_overrides("local\0filter.a=b.clean\0").is_err());
}

#[test]
fn lists_only_repositories_people_work_in() {
    for (path, expected) in [
        ("/Users/x/code/app", true),
        ("/Users/x/Library/app", false),
        ("/Users/x/.oh-my-zsh", false),
        ("/Users/x/app/node_modules/dep", false),
        ("/opt/homebrew", false),
        ("/opt/homebrew-mine", true),
        ("/srv/site", true),
        ("C:/Users/x/AppData/Local/tool", false),
        ("D:/code/app", true),
    ] {
        let home = if path.starts_with("C:") { "C:/Users/x" } else { "/Users/x" };
        assert_eq!(is_candidate(path, home), expected, "{path}");
    }
}

#[test]
fn ignored_names_cannot_lead_out() {
    for bad in ["../a/", "a/../../b/", "/", "a//b/", "file"] {
        assert_eq!(folder_in("/r", bad), None, "{bad}");
    }
    assert_eq!(folder_in("/r", "a/b/").as_deref(), Some("/r/a/b"));
}
