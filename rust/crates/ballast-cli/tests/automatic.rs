//! The real binary's rules, settings and history against a home folder of
//! its own, with and without a person at a terminal. Linux only, as in
//! `clean.rs`. Nothing is scheduled: `BALLAST_DATA_DIR` makes it a trial.
#![cfg(target_os = "linux")]

mod common;

use std::fs::File;
use std::io::Write;
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use serde_json::Value;

/// One at a time: the folders of a test running beside it would be on the disk
/// each one scans.
struct Home(tempfile::TempDir, #[allow(dead_code)] MutexGuard<'static, ()>);

static ALONE: Mutex<()> = Mutex::new(());

fn terminal() -> (File, OwnedFd) {
    let (mut ours, mut theirs) = (0, 0);
    let null = std::ptr::null_mut();
    // SAFETY: both numbers outlive the call, and the rest is optional.
    let ok = unsafe { libc::openpty(&mut ours, &mut theirs, null, null.cast(), null.cast()) };
    assert_eq!(ok, 0);
    // SAFETY: just opened, and nobody else's.
    unsafe { (File::from_raw_fd(ours), OwnedFd::from_raw_fd(theirs)) }
}

impl Home {
    fn new() -> Self {
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let home = Self(tempfile::tempdir().unwrap(), alone);
        // These rules are real: nothing on this computer but the home folder
        // made here is even looked at.
        let others = common::everything_but(home.0.path());
        let settings = serde_json::json!({"excludedFolders": others, "menuBarShowsCPU": false});
        std::fs::create_dir(home.0.path().join("data")).unwrap();
        std::fs::write(home.0.path().join("data/settings.json"), settings.to_string()).unwrap();
        home
    }

    fn settings(&self) -> String {
        std::fs::read_to_string(self.0.path().join("data/settings.json")).unwrap()
    }

    fn command(&self, line: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ballast"));
        command.args(line).env("HOME", self.0.path()).env("BALLAST_DATA_DIR", self.0.path().join("data"));
        // Whoever runs these tests, the person in them isn't an agent.
        for agent in [
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CODEX_SANDBOX",
            "CODEX_CI",
            "CURSOR_AGENT",
            "GEMINI_CLI",
            "AI_AGENT",
        ] {
            command.env_remove(agent);
        }
        command.env_remove("XDG_DATA_HOME").env_remove("DBUS_SESSION_BUS_ADDRESS").env_remove("XDG_RUNTIME_DIR");
        command
    }

    /// Without a terminal, as an agent or a scheduler runs it.
    fn run(&self, line: &[&str]) -> (String, bool) {
        let output = self.command(line).stdin(Stdio::null()).output().unwrap();
        (String::from_utf8(output.stdout).unwrap() + &String::from_utf8_lossy(&output.stderr), output.status.success())
    }

    fn json(&self, line: &[&str]) -> Value {
        let (text, _) = self.run(&[&["--json"], line].concat());
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{line:?}: {e}: {text}"))
    }

    /// Typed at a terminal by someone who answers `answer`.
    fn person(&self, line: &[&str], answer: &str) -> (String, bool) {
        let (mut keyboard, screen) = terminal();
        keyboard.write_all(answer.as_bytes()).unwrap();
        let mut command = self.command(line);
        command.stdin(screen.try_clone().unwrap()).stderr(screen);
        let output = command.output().unwrap();
        (String::from_utf8(output.stdout).unwrap(), output.status.success())
    }

    /// A project last touched `days` ago; returns its node_modules.
    fn project(&self, name: &str, days: u64) -> PathBuf {
        let project = self.0.path().canonicalize().unwrap().join("projects").join(name);
        let modules = project.join("node_modules");
        std::fs::create_dir_all(&modules).unwrap();
        std::fs::write(modules.join("a.js"), vec![7; 3_000_000]).unwrap();
        std::fs::write(project.join("package.json"), "{}").unwrap();
        let then = SystemTime::now() - Duration::from_secs(days * 86_400);
        for path in [modules.join("a.js"), modules.clone(), project.join("package.json"), project] {
            File::open(path).unwrap().set_modified(then).unwrap();
        }
        modules
    }
}

#[test]
fn only_a_person_brings_back_what_they_put_off() {
    let home = Home::new();
    let put_off = home.0.path().join("data/finding-dismissals.json");
    let saved = r#"{"entries":{"ready":{"date":820510009.0,"weight":237268992.0}}}"#;
    std::fs::write(&put_off, saved).unwrap();

    let (text, ok) = home.run(&["next", "--bring-back"]);
    assert!(!ok && text.contains("person's decision"), "{text}");
    assert_eq!(std::fs::read_to_string(&put_off).unwrap(), saved);
    assert!(!home.person(&["next", "--bring-back", "--not-now", "ready"], "").1, "one or the other");
    assert_eq!(std::fs::read_to_string(&put_off).unwrap(), saved);

    assert!(home.person(&["next", "--bring-back"], "").1);
    let left: Value = serde_json::from_str(&std::fs::read_to_string(&put_off).unwrap()).unwrap();
    assert_eq!(left, serde_json::json!({"entries": {}}));
}

#[test]
fn rules_clean_what_is_unused_and_history_puts_it_back() {
    let home = Home::new();
    let (old, new) = (home.project("old", 60), home.project("new", 2));
    let (busy, kept) = (home.project("busy", 60), home.project("kept", 60));

    // Only a person changes rules and settings.
    let untouched = home.settings();
    for line in [
        &["auto-clean", "rules", "nodeModules", "--on"][..],
        &["auto-clean", "on"],
        &["check-space", "off"],
        &["settings", "protect", "projects"],
        &["settings", "set", "stale-months", "12"],
        &["put-back"],
        &["admin-scan"],
    ] {
        let (text, ok) = home.run(line);
        assert!(!ok && text.contains("person's decision"), "{line:?}: {text}");
    }
    assert_eq!(home.settings(), untouched);
    assert!(home.run(&["auto-clean", "run"]).0.contains("No auto-clean rules are on"));
    assert!(!home.person(&["auto-clean", "on"], "").1, "no rule is on yet");
    assert!(home.person(&["auto-clean", "rules", "node-modules", "--on", "--days", "30"], "").1);
    assert!(!home.person(&["auto-clean", "rules", "node-modules", "--days", "5"], "").1);
    let (text, ok) = home.person(&["settings", "protect", kept.parent().unwrap().to_str().unwrap()], "");
    assert!(ok && text.contains("~/projects/kept"), "{text}");

    // Not turned on, so the scheduler's command does nothing.
    let (text, ok) = home.run(&["--auto-clean"]);
    assert!(!ok && text.contains("isn't turned on"), "{text}");
    let dry = home.json(&["auto-clean", "run", "--dry-run"]);
    let mut due: Vec<&str> = dry["items"].as_array().unwrap().iter().map(|i| i["path"].as_str().unwrap()).collect();
    due.sort_unstable();
    assert_eq!(due, [busy.to_str().unwrap(), old.to_str().unwrap()]);
    assert_eq!(dry["not_eligible"], 1);

    // Someone works on it again. The index is from just now, but only the
    // disk knows.
    std::fs::write(busy.parent().unwrap().join("index.js"), "x").unwrap();
    let (text, ok) = home.person(&["auto-clean", "run"], "n\n");
    assert!(ok && text.contains("1 folder,") && text.contains("Nothing was changed"), "{text}");
    assert!(old.exists());

    assert!(home.person(&["auto-clean", "on"], "").0.contains("this is a trial"));
    // Rules somewhere else than the account's own never run by themselves.
    let (text, ok) = home.run(&["--auto-clean"]);
    assert!(!ok && text.contains("account's own") && old.exists(), "{text}");
    let (text, ok) = home.person(&["auto-clean", "run"], "y\n");
    assert!(ok && text.contains("Node modules: ") && text.contains("1 not eligible"), "{text}");
    assert!(!old.exists() && new.exists() && busy.exists() && kept.exists());
    // The index still thinks nobody touched "busy".
    let shown = home.json(&["auto-clean"]);
    assert_eq!((&shown["daily"], &shown["due"], &shown["scheduled"]), (&true.into(), &1.into(), &false.into()));
    assert!(shown["last_run_bytes"].as_i64().unwrap() >= 3_000_000);

    // An agent's undo leaves it alone; a person can put it back.
    assert!(!home.run(&["undo"]).1);
    let history = home.json(&["history"]);
    let cleanup = &history["cleanups"][0];
    assert_eq!((&cleanup["by"], &cleanup["can_put_back"]), (&"auto_clean".into(), &true.into()));
    let id = &cleanup["id"].as_str().unwrap()[..6];
    assert!(home.person(&["put-back", id], "\n").0.contains("Nothing was changed"));
    assert!(home.person(&["put-back", id], "y\n").1);
    assert!(old.join("a.js").exists());
    assert_eq!(home.json(&["history"])["cleanups"][0]["was_put_back"], true);
}

#[test]
fn settings_are_shown_and_changed() {
    let home = Home::new();
    assert_eq!(home.json(&["settings"])["stale_months"], 6);
    assert!(home.person(&["settings", "set", "stale-months", "12"], "").1);
    assert!(!home.person(&["settings", "set", "stale-months", "5"], "").1);
    assert!(home.person(&["check-space", "off"], "").1);
    let shown = home.json(&["settings"]);
    assert_eq!((&shown["stale_months"], &shown["low_space_alert"]), (&12.into(), &false.into()));
    assert!(home.settings().contains(r#""menuBarShowsCPU": false"#));
    // Off means the scheduler's command says nothing at all.
    assert_eq!(home.run(&["--check-space"]), (String::new(), true));
    assert!(!Path::new(&home.0.path().join("data/lowspace-notified.json")).exists());
    assert!(!home.0.path().join(".config").exists(), "nothing is scheduled");
}

/// Needs a drive to throw away, so only when one is given: a disk image
/// mounted in /mnt, named in `BALLAST_TEST_DRIVE`, with an identifier in
/// /dev/disk/by-uuid.
#[test]
fn a_drive_is_cleaned_into_its_own_trash_and_put_back() {
    let Ok(drive) = std::env::var("BALLAST_TEST_DRIVE") else { return };
    let home = Home::new();
    let project = |name: &str| {
        let modules = Path::new(&drive).join(name).join("node_modules");
        std::fs::create_dir_all(&modules).unwrap();
        std::fs::write(modules.join("a.js"), vec![7; 3_000_000]).unwrap();
        std::fs::write(modules.parent().unwrap().join("package.json"), "{}").unwrap();
        modules
    };
    let (one, two) = (project("one"), project("two"));
    let paths = |answer: &Value| {
        let mut paths: Vec<String> =
            answer["items"].as_array().unwrap().iter().map(|i| i["path"].as_str().unwrap().to_owned()).collect();
        paths.sort();
        paths
    };
    assert!(home.run(&["scan", "--drive", &drive]).1);
    let list = home.json(&["list", "--drive", &drive]);
    assert_eq!(paths(&list), [one.to_str().unwrap(), two.to_str().unwrap()]);
    assert_eq!(list["items"][0]["can_clean"], true);

    // A preview, and what isn't on the drive's list, change nothing.
    let preview = home.json(&["clean", "--drive", &drive, "one/node_modules", "one", "/etc"]);
    assert_eq!((paths(&preview).len(), preview["refused"].as_array().unwrap().len()), (1, 2), "{preview}");
    assert!(one.exists());

    let cleaned = home.json(&["clean", "--drive", &drive, "--yes", "one/node_modules"]);
    assert_eq!(paths(&cleaned), [one.to_str().unwrap()], "{cleaned}");
    assert!(!one.exists() && !home.0.path().join(".local/share/Trash/files/node_modules").exists());
    let log = std::fs::read_to_string(home.0.path().join("data/trash-log.json")).unwrap();
    assert!(log.contains(&format!("\"to\":\"{drive}/.Trash")), "{log}");
    assert_eq!(paths(&home.json(&["list", "--drive", &drive])), [two.to_str().unwrap()], "its index knows");
    assert_eq!(home.json(&["undo"])["restored"][0], one.to_str().unwrap());
    assert_eq!(paths(&home.json(&["list", "--drive", &drive])).len(), 2, "its index knows that too");

    // A person's own cleanup, and putting it back.
    let review = ["clean", "--drive", &drive, "--review", "two/node_modules"];
    assert!(home.run(&review).0.contains("person") && two.exists());
    assert!(home.person(&review, "y\n").1 && !two.exists());
    assert!(home.person(&["put-back"], "y\n").1 && two.join("a.js").exists());
}

fn touch(path: &Path, days_ago: i64) {
    let day = Duration::from_secs(86_400);
    let ago = day * u32::try_from(days_ago.abs()).unwrap();
    let then = if days_ago < 0 { SystemTime::now() + ago } else { SystemTime::now() - ago };
    File::open(path).unwrap().set_modified(then).unwrap();
}

impl Home {
    fn rule(&self, kinds: &[&str], more: &[&str]) {
        let line = [&["auto-clean", "rules"], kinds, &["--on", "--days", "30"], more].concat();
        let answers: String = kinds.iter().map(|k| format!("{k}\n")).collect();
        let (text, ok) = self.person(&line, &answers);
        assert!(ok, "{text}");
    }

    /// The first run scans the whole disk; the second picks from that index.
    fn auto_clean_twice(&self) -> String {
        let run = || self.person(&["auto-clean", "run"], "y\n").0;
        [run(), run()].concat()
    }
}

#[test]
fn a_project_with_any_sign_of_life_or_doubt_is_left_alone() {
    let home = Home::new();
    // A clock that was wrong: when it changed isn't known.
    let odd = home.project("odd", 60);
    touch(&odd.parent().unwrap().join("package.json"), -3);
    // Today's work, where the scanner was told not to look.
    let hidden = home.project("hidden", 60);
    let notes = hidden.parent().unwrap().join("notes");
    std::fs::create_dir(&notes).unwrap();
    std::fs::write(notes.join("today"), "x").unwrap();
    touch(hidden.parent().unwrap(), 60);
    let mut settings: Value = serde_json::from_str(&home.settings()).unwrap();
    settings["excludedFolders"].as_array_mut().unwrap().push(notes.to_str().unwrap().into());
    std::fs::write(home.0.path().join("data/settings.json"), settings.to_string()).unwrap();
    // A folder that can't be read may hold today's work too.
    let locked = home.project("locked", 60);
    let database = locked.parent().unwrap().join("database");
    std::fs::create_dir(&database).unwrap();
    std::fs::write(database.join("today"), "x").unwrap();
    touch(&database, 60);
    touch(locked.parent().unwrap(), 60);
    let access = |mode| {
        std::fs::set_permissions(&database, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    };
    access(0);
    let old = home.project("old", 60);

    home.rule(&["nodeModules"], &[]);
    let text = home.auto_clean_twice();
    access(0o700);
    assert!(!old.exists(), "{text}");
    for (name, kept) in [("odd", odd), ("hidden", hidden), ("locked", locked)] {
        assert!(kept.exists(), "{name}: {text}");
    }
}

#[test]
fn every_due_folder_of_an_unused_project_goes() {
    let home = Home::new();
    let project = |path: &str| {
        let modules = home.project(path, 60);
        let project = modules.parent().unwrap().to_owned();
        for name in [".next", ".turbo", ".vite"] {
            std::fs::create_dir(project.join(name)).unwrap();
            std::fs::write(project.join(name).join("a"), vec![7; 2_000_000]).unwrap();
            touch(&project.join(name).join("a"), 60);
            touch(&project.join(name), 60);
        }
        touch(&project, 60);
        project
    };
    // One inside the other: cleaning the inner one changes the outer one.
    let outer = project("app");
    let inner = project("app/packages/inner");
    for folder in [outer.join("packages"), outer.clone()] {
        touch(&folder, 60);
    }
    home.rule(&["nodeModules", "next", "turbo"], &[]);
    home.rule(&["vite"], &["--permanently"]);
    // From an index that's there already, so each project is looked at.
    assert!(home.run(&["scan"]).1);
    let (text, ok) = home.person(&["auto-clean", "run"], "delete\n");
    assert!(ok, "{text}");
    for project in [outer, inner] {
        for name in ["node_modules", ".next", ".turbo", ".vite"] {
            assert!(!project.join(name).exists(), "{name}: {text}");
        }
        assert!(project.join("package.json").exists());
    }
    assert_eq!(home.json(&["history"])["cleanups"].as_array().unwrap().len(), 2);
}

#[test]
fn a_yes_covers_what_was_shown_and_nothing_else() {
    use std::io::Read;
    let home = Home::new();
    let (shown, other) = (home.project("shown", 60), home.project("other", 20));
    home.rule(&["nodeModules"], &[]);
    let (mut keyboard, screen) = terminal();
    let mut command = home.command(&["auto-clean", "run"]);
    command.stdin(screen.try_clone().unwrap()).stderr(screen).stdout(Stdio::piped());
    let child = command.spawn().unwrap();
    drop(command);
    let (mut seen, mut buffer) = (String::new(), [0; 256]);
    while !seen.contains("[y/N]") {
        let count = keyboard.read(&mut buffer).unwrap();
        seen += &String::from_utf8_lossy(&buffer[..count]);
    }
    assert!(seen.contains("Move 1 folder to the Trash?"), "{seen}");
    // Meanwhile the rules change under it.
    let file = home.0.path().join("data/autoclean.json");
    let mut rules: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let rule = rules["rules"].as_array_mut().unwrap().iter_mut().find(|r| r["kind"] == "nodeModules").unwrap();
    (rule["days"], rule["permanent"]) = (7.into(), true.into());
    std::fs::write(&file, rules.to_string()).unwrap();
    keyboard.write_all(b"y\n").unwrap();
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(other.exists() && shown.exists(), "{text}");
    // Put back as it was, the same yes does what it said.
    assert!(home.person(&["auto-clean", "rules", "nodeModules", "--days", "30", "--to-trash"], "").1);
    assert!(home.person(&["auto-clean", "run"], "y\n").1);
    assert!(!shown.exists() && other.exists());
    assert_eq!(home.json(&["history"])["cleanups"][0]["can_put_back"], true);
}
