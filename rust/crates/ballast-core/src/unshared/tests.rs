use super::*;
use crate::reclaim::Reclaim;
use crate::sharing::tests::{clone_file, random};
use crate::system::System;

const SIZE: usize = 4 << 20;
const BYTES: i64 = SIZE as i64;

struct Folder {
    _dir: tempfile::TempDir,
    root: String,
}

impl Folder {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
        for name in ["a", "b"] {
            std::fs::create_dir(paths::native(&paths::join(&root, name))).unwrap();
        }
        Self { _dir: dir, root }
    }
    fn at(&self, path: &str) -> String {
        paths::join(&self.root, path)
    }
    fn write(&self, path: &str) {
        std::fs::write(paths::native(&self.at(path)), random(SIZE)).unwrap();
    }
    fn measure(&self, path: &str, excluding: &[&str]) -> i64 {
        let excluding: Vec<String> = excluding.iter().map(|p| self.at(p)).collect();
        let excluding = excluding.iter().map(String::as_str).collect();
        unshared(&[if path.is_empty() { self.root.clone() } else { self.at(path) }], &excluding, &CancelFlag::new())
            .unwrap()
    }
    /// Whether the temporary folder's disk says anything about sharing.
    fn can_tell(&self) -> bool {
        self.write("probe");
        let path = paths::native(&self.at("probe"));
        let known = Volume::holding(&path).sharing(&path, BYTES).is_some();
        std::fs::remove_file(path).unwrap();
        known
    }
}

#[test]
fn plain_files_are_unshared_and_excluded_folders_are_left_out() {
    let folder = Folder::new();
    if !folder.can_tell() {
        return;
    }
    folder.write("a/one");
    folder.write("b/two");
    assert!((BYTES..BYTES * 3 / 2).contains(&folder.measure("a", &[])));
    assert!((BYTES..BYTES * 3 / 2).contains(&folder.measure("a/one", &[])));
    assert!((BYTES * 2..BYTES * 3).contains(&folder.measure("", &[])));
    assert!((BYTES..BYTES * 3 / 2).contains(&folder.measure("", &["b"])));
}

#[test]
fn hard_links_come_back_only_together() {
    let folder = Folder::new();
    if !folder.can_tell() {
        return;
    }
    folder.write("a/one");
    std::fs::hard_link(paths::native(&folder.at("a/one")), paths::native(&folder.at("b/two"))).unwrap();
    assert_eq!((folder.measure("a", &[]), folder.measure("a/one", &[])), (0, 0));
    assert!((BYTES..BYTES * 3 / 2).contains(&folder.measure("", &[])));
    // Two halves of different files don't make a whole one.
    folder.write("a/other");
    std::fs::hard_link(paths::native(&folder.at("a/other")), paths::native(&folder.at("b/other"))).unwrap();
    let roots = [folder.at("a/one"), folder.at("a/other")];
    assert_eq!(unshared(&roots, &HashSet::new(), &CancelFlag::new()), Some(0));
}

/// Bun's node_modules and its cache: neither gives anything back alone.
#[test]
fn clones_come_back_only_together() {
    let folder = Folder::new();
    folder.write("a/one");
    if !clone_file(&folder.at("a/one"), &folder.at("b/one")) {
        return;
    }
    assert_eq!((folder.measure("a", &[]), folder.measure("b", &[])), (0, 0));
    let both = folder.measure("", &[]);
    if cfg!(target_os = "macos") {
        assert!((BYTES..BYTES * 3 / 2).contains(&both));
    } else {
        // Linux doesn't say how many share it, so it's never promised.
        assert_eq!(both, 0);
    }
    std::fs::remove_file(paths::native(&folder.at("b/one"))).unwrap();
    assert!(folder.measure("a", &[]) >= BYTES);
}

#[test]
fn nothing_readable_or_stopped_gives_no_figure() {
    let folder = Folder::new();
    let measure = |path: &str, cancel: &CancelFlag| unshared(&[folder.at(path)], &HashSet::new(), cancel);
    assert_eq!(measure("nope", &CancelFlag::new()), None);
    let stopped = CancelFlag::new();
    stopped.set();
    assert_eq!(measure("a", &stopped), None);
}

#[test]
fn an_action_says_what_is_measured() {
    let folder = Folder::new();
    if !folder.can_tell() {
        return;
    }
    folder.write("a/one");
    std::fs::create_dir(paths::native(&folder.at("a/_cacache"))).unwrap();
    folder.write("a/_cacache/two");
    let catalog = Catalog::new(System::Mac, &folder.root);
    let measure = |action: CleanAction| {
        let request = Request { path: folder.at("a"), action, excluding: Vec::new() };
        super::measure(&request, &catalog, &CancelFlag::new()).map(|b| (b + BYTES / 2) / BYTES)
    };
    let command = |line: &str| CleanAction::Command(line.into());
    assert_eq!(measure(CleanAction::Remove), Some(2));
    assert_eq!(measure(command("npm cache clean --force")), Some(1), "npm clears one folder");
    assert_eq!(measure(command("pnpm store prune")), None);
    assert_eq!(measure(CleanAction::Vacuum { owners: Vec::new(), requires_review: false }), None);
    folder.write("b/data");
    let uninstall = CleanAction::Uninstall { bundle_id: "x".into(), data: vec![folder.at("b")] };
    assert_eq!(measure(uninstall), Some(3));
}

#[test]
fn figures_are_capped_expire_and_share_the_apps_file() {
    let folder = Folder::new();
    let path = folder.at("unshared.json");
    let now = 1_798_711_200.0;
    let date = now - SINCE_2001;
    let text = format!(
        r#"{{"/x":{{"bytes":500,"date":{date}}},"/x/*":{{"bytes":7,"date":{}}},"/old":{{"bytes":10,"date":{}}}}}"#,
        date - 4000.0,
        date - LIFETIME - 1.0
    );
    std::fs::write(paths::native(&path), text).unwrap();
    let mut store = UnsharedStore::at(&path);
    let reclaim = |store: &UnsharedStore, path, action| store.reclaim(path, 100, &action, now);
    assert_eq!(reclaim(&store, "/x", CleanAction::Remove), Reclaim::exactly(100));
    assert_eq!(reclaim(&store, "/x", CleanAction::Contents).at_least, Some(7));
    assert_eq!(reclaim(&store, "/old", CleanAction::Remove).at_least, None);
    assert!(store.is_fresh("/x", &CleanAction::Remove, 3600.0, now));
    assert!(!store.is_fresh("/x", &CleanAction::Contents, 3600.0, now));

    // What someone else saved meanwhile stays; what's too old goes.
    let mut other = UnsharedStore::at(&path);
    other.set(1, "/y", &CleanAction::Remove, now);
    other.save(now).unwrap();
    store.set(2, "/z", &CleanAction::Remove, now);
    store.save(now).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(paths::native(&path)).unwrap()).unwrap();
    let keys: Vec<&String> = saved.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["/x", "/x/*", "/y", "/z"]);
    assert_eq!(saved["/z"], serde_json::json!({"bytes": 2, "date": date}));
}
