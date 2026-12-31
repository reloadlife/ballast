use super::*;
use crate::catalog::CleanAction;
use crate::cleaner::{Cleaner, Outcome, PlanItem};
use crate::history::{CleanupRecord, Origin};
use crate::paths::join;
use crate::safety::{Level, Rules, Safety};
use crate::system::System;

#[test]
fn folder_names_find_their_app() {
    for (key, name, id, expected) in [
        ("com.google.Chrome", "Google Chrome", "com.google.Chrome", true),
        ("com.google.Chrome.helper", "Google Chrome", "com.google.Chrome", true),
        ("Google", "Google Chrome", "com.google.Chrome", true),
        ("HUAQ24HBR6.dev.orbstack", "OrbStack", "dev.kdrag0n.MacVirt", true),
        ("group.com.apple.notes", "Mail", "com.apple.mail", false),
        ("google-chrome", "Google Chrome", "google-chrome", true),
        ("Code", "Visual Studio Code", "com.microsoft.VSCode", true),
        ("firefox", "Firefox", "org.mozilla.firefox", true),
        ("uv", "uv", "uv", false), // too short to mean anything
        ("Slack", "Discord", "discord", false),
        ("com.example.none", "", "", false),
    ] {
        let app = RunningApp { name: name.into(), id: id.into(), pid: 1, path: String::new() };
        let apps = Inventory { running: vec![app], installed: vec![] };
        assert_eq!(apps.running_owner(&[key]).is_some(), expected, "{key} {name}");
    }
}

#[test]
fn this_computer_can_be_asked() {
    let apps = Inventory::current();
    assert!(apps.running.iter().all(|a| a.pid != std::process::id() && !a.name.is_empty()));
}

/// A made-up Applications folder and Library.
struct Sandbox {
    _dir: tempfile::TempDir,
    root: String,
}

const FOO: &str = "com.example.Foo";

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("ballast-test-").tempdir().unwrap();
        let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
        std::fs::create_dir(paths::native(&join(&root, "Applications"))).unwrap();
        Self { _dir: dir, root }
    }
    fn locations(&self) -> Locations {
        Locations::of(&self.root)
    }
    fn folder(&self, path: &str) -> String {
        let path = join(&self.root, path);
        std::fs::create_dir_all(paths::native(&path)).unwrap();
        path
    }
    fn plist(&self, path: &str, key: &str, value: &str) {
        let text = format!("<plist version=\"1.0\"><dict><key>{key}</key><string>{value}</string></dict></plist>");
        std::fs::write(paths::native(path), text).unwrap();
    }
    fn app(&self, path: &str, id: &str) -> AppBundle {
        let path = self.folder(&format!("{path}.app"));
        std::fs::create_dir_all(paths::native(&join(&path, "Contents"))).unwrap();
        self.plist(&join(&path, "Contents/Info.plist"), "CFBundleIdentifier", id);
        AppBundle::read(&path, false).unwrap()
    }
    fn library(&self, path: &str) -> String {
        self.folder(&format!("Library/{path}"))
    }
    fn container(&self, path: &str, id: &str) -> String {
        let path = self.library(path);
        self.plist(&join(&path, ".com.apple.containermanagerd.metadata.plist"), "MCMMetadataIdentifier", id);
        path
    }
    fn settings(&self, name: &str) -> String {
        let path = join(&self.library("Preferences"), name);
        std::fs::write(paths::native(&path), "x").unwrap();
        path
    }
    fn data(&self, app: &AppBundle, others: &[AppBundle], containers: bool) -> Vec<String> {
        let mut found = data_folders(app, others, &self.locations(), containers);
        found.sort();
        found
    }
    fn rules(&self, running: &[(&str, &str, &str)], protected: &[String]) -> Rules<'static> {
        let app = |(name, id, path): &(&str, &str, &str)| RunningApp {
            name: (*name).into(),
            id: (*id).into(),
            pid: 1,
            path: (*path).into(),
        };
        let apps = Inventory { running: running.iter().map(app).collect(), installed: vec![] };
        Rules::new(System::Mac, &self.root, apps, protected)
    }
    fn verdict(&self, path: &str, data: &[String]) -> Safety {
        self.rules(&[], &[]).uninstall(path, FOO, data, &self.locations())
    }
}

fn sorted<const N: usize>(mut paths: [String; N]) -> [String; N] {
    paths.sort();
    paths
}

#[test]
fn data_is_matched_by_exact_identity() {
    let sandbox = Sandbox::new();
    let app = sandbox.app("Applications/Foo", FOO);
    let expected = sorted([
        sandbox.library(&format!("Containers/{FOO}")),
        sandbox.library(&format!("Application Support/{FOO}")),
        sandbox.library("Application Support/Foo"),
        sandbox.library(&format!("Caches/{FOO}")),
        sandbox.settings(&format!("{FOO}.plist")),
        sandbox.library(&format!("Saved Application State/{FOO}.savedState")),
        sandbox.library(&format!("HTTPStorages/{FOO}")),
        sandbox.library(&format!("WebKit/{FOO}")),
    ]);
    for lookalike in [
        &format!("Containers/{FOO}.helper"),
        &format!("Caches/{FOO}Bar"),
        "Caches/com.example",
        "Application Support/Foo Helper",
        "Application Support/Fo",
        &format!("WebKit/{FOO}.extra"),
    ] {
        sandbox.library(lookalike);
    }
    sandbox.settings(&format!("{FOO}.extra.plist"));
    assert_eq!(sandbox.data(&app, std::slice::from_ref(&app), false), expected);
}

#[test]
fn containers_only_with_access_and_groups_only_when_not_shared() {
    let sandbox = Sandbox::new();
    let own = sandbox.container("Containers/1B4E28BA-2FA1-11D2-883F-0016D3CCA427", FOO);
    sandbox.container("Containers/2B4E28BA-2FA1-11D2-883F-0016D3CCA427", "com.example.Other");
    let group = sandbox.container("Group Containers/ABCDE12345.com.example.Foo", "ABCDE12345.com.example.Foo");
    // Bar declares it as well.
    sandbox.container("Group Containers/ABCDE12345.suite", "ABCDE12345.suite");
    // Its name says Foo, its metadata doesn't; and one without any.
    sandbox.container("Group Containers/ABCDE12345.com.example.Foo.x", "ABCDE12345.com.example.Else");
    sandbox.library("Group Containers/group.com.example.Foo");
    let mut foo = sandbox.app("Applications/Foo", FOO);
    foo.groups = ["ABCDE12345.com.example.Foo", "ABCDE12345.suite", "group.com.example.Foo"].map(String::from).into();
    let mut bar = sandbox.app("Applications/Bar", "com.example.Bar");
    bar.groups = vec!["ABCDE12345.suite".into()];
    let all = [foo.clone(), bar];
    assert_eq!(sandbox.data(&foo, &all, true), sorted([own, group]));
    assert!(sandbox.data(&foo, &all, false).is_empty());
}

#[test]
fn shared_names_other_copies_and_apples_apps_keep_their_data() {
    let sandbox = Sandbox::new();
    sandbox.library(&format!("Caches/{FOO}"));
    sandbox.library("Application Support/Notes");
    sandbox.library("Containers/com.apple.iWork.Pages");
    let app = sandbox.app("Applications/Foo", FOO);
    let copy = AppBundle { path: "/elsewhere/Foo.app".into(), ..app.clone() };
    assert!(sandbox.data(&app, &[app.clone(), copy], false).is_empty());
    let notes = sandbox.app("Applications/Notes", "com.example.Notes");
    let other = AppBundle { path: "/elsewhere/Notes.app".into(), id: "org.other.Notes".into(), ..notes.clone() };
    assert!(sandbox.data(&notes, &[notes.clone(), other], false).is_empty());
    let pages = sandbox.app("Applications/Pages", "com.apple.iWork.Pages");
    assert!(sandbox.data(&pages, std::slice::from_ref(&pages), false).is_empty());
}

#[test]
fn apps_are_found_one_folder_deep_and_not_through_links() {
    let sandbox = Sandbox::new();
    let foo = sandbox.app("Applications/Foo", FOO);
    let bar = sandbox.app("Applications/Vendor/Bar", "com.example.Bar");
    sandbox.app("Applications/Vendor/Nested/Deep", "com.example.Deep");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&foo.path, join(&sandbox.root, "Applications/Alias.app")).unwrap();
    assert_eq!(bundles(&sandbox.locations().roots[1..], false), [foo, bar]);
}

#[test]
fn what_is_part_of_the_system_or_ballast_stays() {
    let sandbox = Sandbox::new();
    let device = crate::walker::device(&sandbox.root);
    let removable = |app: &AppBundle| unused::is_removable(app, device);
    let keynote = sandbox.app("Applications/Keynote", "com.apple.iWork.Keynote");
    sandbox.folder("Applications/Keynote.app/Contents/_MASReceipt");
    let foo = sandbox.app("Applications/Foo", FOO);
    assert!(removable(&keynote) && removable(&foo));
    assert!(!removable(&sandbox.app("Applications/Chess", "com.apple.Chess")));
    assert!(!removable(&AppBundle { id: "dev.mamad.Ballast".into(), ..foo.clone() }));
    assert!(!unused::is_removable(&foo, None) && !unused::is_removable(&foo, device.map(|d| d + 1)));
}

#[test]
fn unused_means_a_record_says_so_or_nothing_ever_read_it() {
    const DAY: i64 = 86_400;
    let now = 1_800_000_000;
    let (old, recent) = (Some(now - 300 * DAY), Some(now - 10 * DAY));
    for (last_used, accessed, installed, expected) in [
        (old, recent, old, true),
        (recent, None, old, false),
        (None, old, old, true),
        (None, recent, old, false),
        (None, None, recent, false),
        (None, None, None, false),
        // A zip's placeholder date from 1980 isn't a record.
        (Some(315_532_800), recent, old, false),
    ] {
        assert_eq!(unused::is_unused(last_used, accessed, installed, 6, now), expected, "{last_used:?} {accessed:?}");
    }
}

#[test]
fn uninstalling_takes_a_decision() {
    let sandbox = Sandbox::new();
    let path = sandbox.app("Applications/Foo", FOO).path;
    let cache = sandbox.library(&format!("Caches/{FOO}"));
    let safety = sandbox.verdict(&path, std::slice::from_ref(&cache));
    assert!(safety.level == Level::Caution && safety.reason.contains("Trash"), "{safety:?}");
    // Open, or a helper inside it is.
    let helper = format!("{path}/Contents/Library/LoginItems/Helper.app");
    for running in [("Foo", FOO, path.as_str()), ("Foo Helper", "com.example.Foo.helper", &helper)] {
        let verdict = sandbox.rules(&[running], &[]).uninstall(&path, FOO, &[], &sandbox.locations());
        assert_eq!(verdict.level, Level::QuitFirst);
    }
    // Data outside the Library, or protected in Settings.
    assert_eq!(sandbox.verdict(&path, &[sandbox.folder("Documents")]).level, Level::Blocked);
    let protected = sandbox.rules(&[], std::slice::from_ref(&cache));
    assert_eq!(protected.uninstall(&path, FOO, &[cache], &sandbox.locations()).level, Level::Blocked);
    // Not in an Applications folder, or another app by now.
    assert_eq!(sandbox.verdict(&sandbox.app("Downloads/Foo", FOO).path, &[]).level, Level::Blocked);
    sandbox.app("Applications/Foo", "com.example.Impostor");
    assert_eq!(sandbox.verdict(&path, &[]).level, Level::Blocked);
}

#[test]
fn uninstalling_says_what_else_matters() {
    let sandbox = Sandbox::new();
    let path = sandbox.app("Applications/Foo", FOO).path;
    sandbox.folder("Applications/Foo.app/Contents/_MASReceipt");
    assert!(sandbox.verdict(&path, &[]).reason.contains("App Store"));
    sandbox.folder("Applications/Foo.app/Contents/Library/SystemExtensions/com.example.Foo.ext");
    let safety = sandbox.verdict(&path, &[]);
    assert!(safety.level == Level::Caution && safety.reason.contains("system components"));
    for system in [System::Linux, System::Windows] {
        let rules = Rules::new(system, &sandbox.root, Inventory::default(), &[]);
        assert_eq!(rules.uninstall(&path, FOO, &[], &sandbox.locations()).level, Level::Blocked);
    }
}

#[cfg(unix)]
#[test]
fn an_app_only_an_administrator_can_remove_stays() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: takes no arguments and can't fail. Root ignores permissions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let sandbox = Sandbox::new();
    let path = sandbox.app("Applications/Foo", FOO).path;
    let set = |mode| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    set(0o555);
    let safety = sandbox.verdict(&path, &[]);
    set(0o755);
    assert!(safety.level == Level::Blocked && safety.reason.contains("administrator"), "{safety:?}");
}

#[test]
fn app_data_outside_an_uninstall_stays_protected() {
    let apps = Inventory { running: vec![], installed: vec![InstalledApp { name: "Foo".into(), id: FOO.into() }] };
    let rules = Rules::new(System::Mac, "/Users/me", apps, &[]);
    for path in [
        &format!("Containers/{FOO}"),
        "Application Support/Foo",
        &format!("Application Support/{FOO}"),
        &format!("Preferences/{FOO}.plist"),
    ] {
        assert_eq!(rules.assess(&format!("/Users/me/Library/{path}"), true).level, Level::Blocked, "{path}");
    }
}

fn uninstall(sandbox: &Sandbox, path: &str, data: Vec<String>, running: &[(&str, &str, &str)]) -> Outcome {
    let action = CleanAction::Uninstall { bundle_id: FOO.into(), data };
    let item = PlanItem {
        name: "Uninstall Foo".into(),
        path: path.into(),
        bytes: 3,
        reclaim: crate::reclaim::Reclaim::unmeasured(3, &action),
        action,
        is_directory: true,
        safety: Safety::caution("added while closed"),
        included: true,
    };
    let mut cleaner = Cleaner::new(sandbox.rules(running, &[]));
    // Even then, an app goes to the Trash.
    cleaner.permanently = true;
    cleaner.staging = join(&sandbox.root, "staging");
    cleaner.locations.roots.remove(0);
    cleaner.clean(&[item], |_, _| {}).remove(0)
}

#[test]
fn an_app_and_its_own_data_go_to_the_trash_and_come_back() {
    let sandbox = Sandbox::new();
    let path = sandbox.app("Applications/Foo", FOO).path;
    let cache = sandbox.library(&format!("Caches/{FOO}"));
    let settings = sandbox.settings(&format!("{FOO}.plist"));
    // Matched when it was listed; now it's also another app's name.
    let support = sandbox.library("Application Support/Foo");
    sandbox.app("Applications/Other/Foo", "org.other.Foo");
    let outcome = uninstall(&sandbox, &path, vec![cache.clone(), settings.clone(), support.clone()], &[]);
    assert!(outcome.succeeded() && outcome.note.as_ref().is_some_and(|n| n.contains("Kept 1")), "{outcome:?}");
    let moved: Vec<&str> = outcome.moves.iter().map(|m| m.from.as_str()).collect();
    assert_eq!(moved, [&path, &cache, &settings]);
    assert!(!paths::exists(&path) && paths::exists(&support));
    let mut record = CleanupRecord::new(true, Origin::Person);
    assert!(record.add(&outcome));
    let (restored, problems) = record.put_back();
    assert!(restored.len() == 3 && problems.is_empty(), "{problems:?}");
    assert!(paths::exists(&join(&path, "Contents/Info.plist")) && paths::exists(&settings) && !record.can_put_back());
}

#[test]
fn an_open_app_is_left_alone() {
    let sandbox = Sandbox::new();
    let path = sandbox.app("Applications/Foo", FOO).path;
    let outcome = uninstall(&sandbox, &path, Vec::new(), &[("Foo", FOO, &path)]);
    assert!(!outcome.succeeded() && outcome.moves.is_empty() && paths::exists(&path));
}
