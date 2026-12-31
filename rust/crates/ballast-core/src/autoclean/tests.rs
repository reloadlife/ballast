//! The Swift app's `AutoCleanRuleTests` and settings tests, and whole runs
//! over folders of their own.

use super::*;
use crate::apps::{Inventory, RunningApp};
use crate::safety::Rules;
use crate::system::System;

const DAY: i64 = 86_400;

fn artifact(kind: ArtifactKind, idle_days: i64) -> Artifact {
    let path = format!("/Users/x/p/{}", kind.key());
    Artifact { path, kind, bytes: 1000, project_newest: unix_now() - idle_days * DAY }
}

fn on(kind: ArtifactKind, days: i64) -> Rule {
    Rule { enabled: true, days, permanent: true, ..Rule::new(kind) }
}

fn with_rule(rule: Rule) -> Settings {
    let mut settings = Settings::default();
    let kind = rule.kind;
    *settings.rule_mut(kind) = rule;
    settings
}

fn parsed(text: &str) -> Settings {
    Settings::from_map(serde_json::from_str(text).unwrap())
}

#[test]
fn due_only_when_enabled_and_idle_long_enough() {
    let settings = with_rule(on(ArtifactKind::Next, 3));
    let artifacts =
        [artifact(ArtifactKind::Next, 1), artifact(ArtifactKind::Next, 5), artifact(ArtifactKind::RustTarget, 50)];
    let due = due(&artifacts, &settings, unix_now());
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].0, &artifacts[1]);
}

#[test]
fn unknown_or_future_activity_is_never_stale() {
    let rule = on(ArtifactKind::Next, 1);
    let now = unix_now();
    assert!(!is_stale(0, &rule, now) && !is_stale(-5, &rule, now) && !is_stale(now + DAY, &rule, now));
    assert!(is_stale(now - DAY, &rule, now));
    // A hand-edited file can't make it "right away".
    for days in [0, -3] {
        assert!(!is_stale(now - 60, &on(ArtifactKind::Next, days), now));
    }
    assert!(!is_stale(1, &on(ArtifactKind::Next, i64::MAX), now));
}

#[test]
fn rules_start_off_and_new_kinds_get_one() {
    let settings = Settings::default();
    assert!(!settings.any_enabled() && !settings.background);
    assert_eq!(settings.rules.len(), ArtifactKind::ALL.len());
    let old =
        parsed(r#"{"background": true, "rules": [{"kind": "next", "enabled": true, "days": 3, "permanent": false}]}"#);
    assert_eq!(old.rules.len(), ArtifactKind::ALL.len());
    assert!(old.background && old.rule(ArtifactKind::Next).enabled);
    assert_eq!(old.rules.iter().filter(|r| r.enabled).count(), 1);
}

#[test]
fn tolerates_unknown_kinds_missing_keys_and_damage() {
    let settings = parsed(
        r#"{"rules": [
            {"kind": "nodeModules", "enabled": true},
            {"kind": "somethingNew", "enabled": true, "days": 3},
            {"kind": "nodeModules", "enabled": false},
            {"kind": "next", "enabled": "yes"},
            {"kind": "rustTarget", "days": 30, "permanent": true}, 7]}"#,
    );
    assert_eq!(settings.rules.len(), ArtifactKind::ALL.len());
    let node = settings.rule(ArtifactKind::NodeModules);
    assert_eq!((node.enabled, node.days, node.permanent), (true, 7, false));
    let rust = settings.rule(ArtifactKind::RustTarget);
    assert_eq!((rust.enabled, rust.days, rust.permanent), (false, 30, true));
    assert!(!settings.rule(ArtifactKind::Next).enabled, "unreadable is off");
}

#[test]
fn saving_keeps_what_it_does_not_know_and_an_unreadable_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = paths::from_native(&dir.path().join("autoclean.json")).unwrap();
    let text = r#"{"rules": [{"kind": "later", "enabled": true}, {"kind": "next", "why": "x"}], "new": 1}"#;
    std::fs::write(&path, text).unwrap();
    let saved = Settings::change_in(&path, |s| s.rule_mut(ArtifactKind::Next).enabled = true).unwrap();
    assert_eq!(Settings::load_from(&path).unwrap(), saved);
    let value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!((&value["new"], &value["background"]), (&1.into(), &false.into()));
    let rules = value["rules"].as_array().unwrap();
    assert_eq!(rules[0], serde_json::json!({"kind":"next","enabled":true,"days":7,"permanent":false,"why":"x"}));
    assert_eq!(rules.last().unwrap(), &serde_json::json!({"kind": "later", "enabled": true}));

    std::fs::write(&path, "not json").unwrap();
    assert!(Settings::load_from(&path).is_err());
    assert!(Settings::change_in(&path, |s| s.background = true).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
}

#[test]
fn a_run_is_written_as_the_app_reads_it() {
    let entry = |error: Option<&str>| Entry {
        path: "/p/.next".into(),
        kind: ArtifactKind::Next,
        bytes: 5,
        error: error.map(Into::into),
    };
    let run = Run {
        date: 1_798_307_200,
        dry_run: false,
        entries: vec![entry(None), entry(Some("no"))],
        skipped: 2,
        freed: 9,
    };
    let text = serde_json::to_string(&run).unwrap();
    assert!(
        text.starts_with(
            r#"{"date":820000000.0,"dryRun":false,"entries":[{"path":"/p/.next","kind":"next","bytes":5},"#
        )
    );
    assert_eq!(serde_json::from_str::<Run>(&text.replace("000.0", "000.75")).unwrap(), run);
    assert_eq!((run.cleaned().count(), run.cleaned_bytes()), (1, 5));
}

/// Projects in a home folder of their own.
struct Home {
    dir: tempfile::TempDir,
    root: String,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
        Self { dir, root }
    }

    fn write(&self, path: &str) {
        let path = paths::native(&join(&self.root, path));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    }

    fn has(&self, path: &str) -> bool {
        paths::exists(&join(&self.root, path))
    }

    /// A Rust project's `target`, as an index would list it.
    fn target(&self, project: &str, idle_days: i64) -> Artifact {
        self.write(&format!("{project}/target/a"));
        self.write(&format!("{project}/Cargo.toml"));
        let path = join(&self.root, &format!("{project}/target"));
        Artifact { path, ..artifact(ArtifactKind::RustTarget, idle_days) }
    }

    fn log(&self) -> TrashLog {
        TrashLog::at(&join(&self.root, "log.json"))
    }

    fn cleaner(&self, protected: &str) -> Cleaner<'static> {
        let rules = Rules::new(System::CURRENT, &self.root, Inventory::default(), &[join(&self.root, protected)]);
        let mut cleaner = Cleaner::new(rules);
        cleaner.staging = join(&self.root, "staging");
        cleaner
    }

    fn run(&self, cleaner: Cleaner, dry_run: bool, artifacts: &[Artifact], newest: Option<i64>) -> Run {
        let settings = with_rule(on(ArtifactKind::RustTarget, 7));
        let job = Job::default();
        let last_change = Box::new(move |_: &str| newest);
        let mut cleaning = Cleaning { cleaner, log: self.log(), dry_run, job: &job, last_change };
        let (run, _, problem) = cleaning.clean(&due(artifacts, &settings, unix_now()));
        assert!(problem.is_none());
        run
    }
}

#[test]
fn only_unused_safe_and_proven_folders_go() {
    let home = Home::new();
    let artifacts = [
        home.target("old", 30),
        home.target("new", 1),
        Artifact { project_newest: 0, ..home.target("unknown", 1) },
        home.target("kept/deep", 30),
        home.target("renamed", 30),
    ];
    std::fs::remove_file(paths::native(&join(&home.root, "renamed/Cargo.toml"))).unwrap();
    let dry = home.run(home.cleaner("kept"), true, &artifacts, None);
    assert_eq!((dry.cleaned().count(), dry.skipped), (1, 1));
    assert!(home.has("old/target") && home.log().load().is_empty(), "a dry run changes nothing");

    let run = home.run(home.cleaner("kept"), false, &artifacts, None);
    assert_eq!(run.cleaned().map(|e| e.path.as_str()).collect::<Vec<_>>(), [artifacts[0].path.as_str()]);
    assert_eq!(run.entries[1].error.as_deref(), Some("No longer looks like build output"));
    assert!(!home.has("old/target") && home.has("old/Cargo.toml"));
    for kept in ["new", "unknown", "kept/deep", "renamed"] {
        assert!(home.has(&format!("{kept}/target/a")), "{kept}");
    }
    let log = home.log().load();
    assert_eq!((log.len(), log[0].auto, log[0].agent, log[0].permanent), (1, true, false, true));
}

#[test]
fn what_the_disk_says_now_beats_an_older_index() {
    let home = Home::new();
    let artifacts = [home.target("app", 30)];
    let now = unix_now();
    assert_eq!(home.run(home.cleaner("none"), false, &artifacts, Some(now - DAY)).entries, []);
    let unknown = home.run(home.cleaner("none"), false, &artifacts, Some(0));
    assert_eq!((unknown.entries.len(), unknown.skipped), (0, 1));
    assert!(home.has("app/target/a"));
    assert_eq!(home.run(home.cleaner("none"), false, &artifacts, Some(now - 8 * DAY)).entries.len(), 1);

    let excluded = crate::exclusions::Exclusions::default();
    let found = last_change(&join(&home.root, "app"), &excluded, &Job::default());
    assert!((now - 60..=unix_now() + 5).contains(&found), "{found}");
    assert_eq!(last_change(&join(&home.root, "nowhere"), &excluded, &Job::default()), 0);
    assert!(home.dir.path().exists());
}

#[test]
fn an_open_app_or_a_cancel_stops_it() {
    let home = Home::new();
    let artifacts = [home.target("app", 30)];
    let mut cleaner = home.cleaner("none");
    let path = join(&artifacts[0].path, "app");
    cleaner.rules.apps.running = vec![RunningApp { name: "Mine".into(), id: "mine".into(), pid: 1, path }];
    assert_eq!(home.run(cleaner, false, &artifacts, None).skipped, 1);

    let settings = with_rule(on(ArtifactKind::RustTarget, 7));
    let job = Job::default();
    job.cancel.set();
    let mut cleaning = Cleaning {
        cleaner: home.cleaner("none"),
        log: home.log(),
        dry_run: false,
        job: &job,
        last_change: Box::new(|_| None),
    };
    assert_eq!(cleaning.clean(&due(&artifacts, &settings, unix_now())).0.entries, []);
    assert!(home.has("app/target/a"));
}

#[test]
fn it_stops_when_a_cleanup_cannot_be_logged() {
    let home = Home::new();
    let artifacts = [home.target("a", 30), home.target("b", 30)];
    home.write("file");
    let settings = with_rule(on(ArtifactKind::RustTarget, 7));
    let job = Job::default();
    let mut cleaning = Cleaning {
        cleaner: home.cleaner("none"),
        log: TrashLog::at(&join(&home.root, "file/log.json")),
        dry_run: false,
        job: &job,
        last_change: Box::new(|_| None),
    };
    let (run, _, problem) = cleaning.clean(&due(&artifacts, &settings, unix_now()));
    assert_eq!(run.entries.len(), 1);
    assert!(problem.is_some() && home.has("b/target/a"));
}
