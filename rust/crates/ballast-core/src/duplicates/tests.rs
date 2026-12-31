//! The Swift app's `DuplicateTests` and `DuplicateChunkTests`, and removing.

use super::*;
use crate::apps::Inventory;
use crate::catalog::CleanAction;
use crate::files::WalkFile;
use crate::index::FileRow;
use crate::safety::Safety;
use crate::sharing::Identity;
use crate::sharing::tests::{clone_file, random};

struct Folder {
    _dir: tempfile::TempDir,
    root: String,
}

impl Folder {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("ballast-test-").tempdir().unwrap();
        let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
        std::fs::create_dir(paths::native(&paths::join(&root, "work"))).unwrap();
        Self { _dir: dir, root }
    }
    fn at(&self, name: &str) -> String {
        paths::join(&self.root, &format!("work/{name}"))
    }
    fn write(&self, name: &str, bytes: &[u8]) {
        let path = paths::native(&self.at(name));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    /// Other contents of the same size, with the date set back.
    fn edit(&self, name: &str) {
        let path = paths::native(&self.at(name));
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        // Later than the clock's last tick.
        std::thread::sleep(std::time::Duration::from_millis(50));
        self.write(name, &random(100_000));
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(before).unwrap();
    }
    fn has(&self, name: &str) -> bool {
        paths::exists(&self.at(name))
    }
    fn files(&self, names: &[&str]) -> Vec<BigFile> {
        let file = |name: &&str| {
            let path = self.at(name);
            let info = std::fs::metadata(paths::native(&path)).unwrap();
            let bytes = crate::walker::measure(&path).unwrap();
            let file = WalkFile { name: (*name).into(), bytes, size: info.len() as i64, modified: 5, inode: 0 };
            BigFile { row: FileRow { id: 1, dir: 1, file }, path }
        };
        names.iter().map(file).collect()
    }
    fn find(&self, names: &[&str]) -> Report {
        find(&self.files(names), |_| false, |p| p.contains("/cache/"), &self.root, &CancelFlag::new(), |_| {}).unwrap()
    }
}

fn names(group: &Group) -> Vec<&str> {
    let mut names: Vec<&str> = group.copies.iter().map(|c| paths::name(&c.path)).collect();
    names.sort();
    names
}

#[test]
fn the_same_contents_are_a_duplicate_the_same_size_alone_is_not() {
    let folder = Folder::new();
    let content = random(700_000);
    for (name, changed) in
        [("a", None), ("b", None), ("quarter", Some(180_000)), ("start", Some(0)), ("middle", Some(350_000))]
    {
        let mut content = content.clone();
        if let Some(at) = changed {
            content[at] ^= 0xFF;
        }
        folder.write(name, &content);
    }
    std::fs::hard_link(paths::native(&folder.at("a")), paths::native(&folder.at("link"))).unwrap();
    let report = folder.find(&["a", "b", "quarter", "start", "middle", "link"]);
    assert_eq!(report.groups.len(), 1);
    assert_eq!(names(&report.groups[0]), ["a", "b"]);
    assert_eq!((report.hard_links, report.checked), (1, 6));
    // The first has another name, so removing it gives nothing back.
    let freed = report.groups[0].freed(&folder.at("b"));
    assert_eq!(freed[folder.at("a").as_str()], 0);
}

#[test]
fn protected_and_missing_files_are_left_out() {
    let folder = Folder::new();
    let content = random(100_000);
    for name in ["a", "Photos.photoslibrary/b", "gone"] {
        folder.write(name, &content);
    }
    let files = folder.files(&["a", "Photos.photoslibrary/b", "gone"]);
    std::fs::remove_file(paths::native(&folder.at("gone"))).unwrap();
    let is_protected = |path: &str| path.contains(".photoslibrary");
    let report = find(&files, is_protected, |_| false, &folder.root, &CancelFlag::new(), |_| {}).unwrap();
    assert_eq!((report.groups.len(), report.protected_files), (0, 1));
    assert!(report.notes()[0].contains("it wasn't compared"));
    let stopped = CancelFlag::new();
    stopped.set();
    let files = [folder.files(&["a"]), folder.files(&["Photos.photoslibrary/b"])].concat();
    assert!(matches!(find(&files, |_| false, |_| false, "/", &stopped, |_| {}), Err(Error::Cancelled)));
}

#[test]
fn files_that_differ_early_are_dropped_without_reading_them_whole() {
    let folder = Folder::new();
    let size = 8 << 20;
    let mut content = random(size);
    folder.write("a", &content);
    folder.write("b", &content);
    content[200_000] ^= 0xFF;
    folder.write("c", &content);
    let paths: Vec<String> = ["a", "b", "c"].iter().map(|n| folder.at(n)).collect();
    let stamps: Vec<Stamp> = paths.iter().map(|p| Stamp::of(p).unwrap()).collect();
    let files: Vec<(&str, &Stamp)> = paths.iter().map(String::as_str).zip(&stamps).collect();
    let mut read = 0;
    let sets = contents::compare(&files, contents::PIECE, &CancelFlag::new(), |bytes| read += bytes).unwrap();
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].1, [0, 1]);
    // `c` stopped after its first megabyte.
    assert_eq!(read, (2 * size + contents::PIECE) as i64);
    // The size of the pieces changes nothing.
    let other = contents::compare(&files, 3_000_000, &CancelFlag::new(), |_| {}).unwrap();
    assert_eq!(other, sets);
}

#[test]
fn the_hash_is_sha_256() {
    let folder = Folder::new();
    folder.write("a", b"abc");
    folder.write("b", b"abc");
    let hash = &folder.find(&["a", "b"]).groups[0].hash;
    assert_eq!(hash, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

#[test]
fn clones_are_detected_and_free_nothing() {
    let folder = Folder::new();
    let content = random(1 << 20);
    folder.write("a", &content);
    folder.write("copy", &content);
    if !clone_file(&folder.at("a"), &folder.at("clone")) {
        return;
    }
    let report = folder.find(&["a", "clone", "copy"]);
    let group = &report.groups[0];
    assert_eq!(group.copies.len(), 3);
    let bytes = group.copies.iter().find(|c| c.path.ends_with("copy")).unwrap().bytes;
    assert_eq!(group.reclaimable(&folder.at("a")), bytes);
    assert_eq!(group.freed(&folder.at("a"))[folder.at("clone").as_str()], 0);
    // Both clones go and free their storage once, where the system says that
    // nothing else uses it.
    let both = if cfg!(target_os = "macos") { bytes } else { 0 };
    assert_eq!(group.reclaimable(&folder.at("copy")), both);
    let clones = folder.find(&["a", "clone"]);
    assert_eq!((clones.groups.len(), clones.cloned.len()), (0, 1));
}

fn copy(path: &str, modified: i64, sharing: Option<Sharing>) -> Copy {
    let identity = Identity { device: 1, inode: 1, links: 1 };
    Copy {
        path: path.into(),
        bytes: 100,
        modified,
        sharing,
        may_be_cleaned: false,
        stamp: Stamp { identity, size: 90, modified: None, changed: None },
    }
}

#[test]
fn only_a_copys_own_storage_counts() {
    let group = |sharing: [Option<Sharing>; 3]| {
        let copies = ["/x/a", "/x/b", "/x/c"].iter().zip(sharing).map(|(p, s)| copy(p, 1, s)).collect();
        Group::new(copies, 90, "h".into(), "/home/me")
    };
    assert_eq!(group([None; 3]).reclaimable("/x/a"), 200);
    let clone = |count| Some(Sharing { private_bytes: 0, clone_id: Some(7), clone_count: count, shares_all: true });
    // Something outside the group uses the storage too, or may.
    assert_eq!(group([None, clone(Some(3)), clone(Some(3))]).reclaimable("/x/a"), 0);
    assert_eq!(group([None, clone(None), clone(None)]).reclaimable("/x/a"), 0);
    assert_eq!(group([None, clone(Some(2)), clone(Some(2))]).reclaimable("/x/a"), 100);
    // Blocks changed since cloning are the copy's own.
    let edited = Some(Sharing { private_bytes: 30, clone_id: Some(8), clone_count: Some(1), shares_all: false });
    assert_eq!(group([None, edited, None]).reclaimable("/x/a"), 130);
}

#[test]
fn keeps_the_oldest_copy_that_is_somewhere_on_purpose() {
    let home = "/home/me";
    let paths = [("Downloads/m", 1), ("Movies/new/m", 30), ("Movies/m", 20), (".Trash/m", 2), ("Desktop/m", 3)];
    let copies = paths.iter().map(|(p, modified)| copy(&format!("{home}/{p}"), *modified, None)).collect();
    assert_eq!(Group::new(copies, 1, "h".into(), home).suggested_keep(), Some("/home/me/Movies/m"));
    assert!(is_in_trash("/media/x/.Trash-1000/files/m") && is_in_trash("D:/$RECYCLE.BIN/S-1/m"));
    assert!(is_in_trash(&paths::join(&trash::home(), "m")) && !is_in_trash("/home/me/Trashed/m"));
}

// MARK: Removing

fn item(path: &str) -> PlanItem {
    let action = CleanAction::Remove;
    PlanItem {
        name: "x".into(),
        path: path.into(),
        bytes: 1,
        reclaim: crate::reclaim::Reclaim::unmeasured(1, &action),
        action,
        is_directory: false,
        safety: Safety::caution("yours"),
        included: true,
    }
}

fn remove(folder: &Folder, group: &Group, kept: &str, chosen: &[&str]) -> Vec<Option<String>> {
    let cleaner = Cleaner::new(Rules::new(System::CURRENT, &folder.root, Inventory::default(), &[]));
    let log = TrashLog::at(&paths::join(&folder.root, "trash-log.json"));
    let before = log.load().len();
    let remove = chosen.iter().map(|n| item(&folder.at(n))).collect();
    let choices = [Choice { group, kept: &folder.at(kept), remove }];
    let (outcomes, problem) = super::remove(&choices, cleaner, &log, |_, _| {});
    assert_eq!((outcomes.len(), problem), (chosen.len(), None));
    let moved = outcomes.iter().any(|o| !o.moves.is_empty());
    assert_eq!(log.load().len(), before + usize::from(moved), "one entry however many went");
    // Nothing this leaves in the real Trash.
    for moved in outcomes.iter().flat_map(|o| &o.moves) {
        trash::restore(&moved.to, &format!("{}.trashed", moved.from)).unwrap();
    }
    outcomes.into_iter().map(|o| o.error).collect()
}

#[test]
fn removing_never_takes_the_last_copy() {
    let folder = Folder::new();
    let content = random(100_000);
    let all = ["a", "b", "c", "d"];
    for name in all {
        folder.write(name, &content);
    }
    folder.write("other", &content);
    let group = &folder.find(&all).groups[0];
    // Every one of them asked for: the one to keep stays, and nothing that
    // wasn't compared goes.
    let errors = remove(&folder, group, "a", &["b", "a", "other"]);
    assert!(errors[0].is_none(), "{errors:?}");
    assert!(errors[1].as_ref().unwrap().contains("to keep") && errors[2].as_ref().unwrap().contains("isn't one"));
    assert!(folder.has("a") && !folder.has("b") && folder.has("other"));
    assert!(remove(&folder, group, "other", &["c"])[0].is_some() && folder.has("c"));

    // The copy to remove was edited since, or the kept one was.
    folder.edit("c");
    assert!(remove(&folder, group, "a", &["c"])[0].as_ref().unwrap().contains("changed"));
    folder.edit("a");
    assert!(remove(&folder, group, "a", &["d"])[0].as_ref().unwrap().contains("to keep changed"));
    std::fs::remove_file(paths::native(&folder.at("a"))).unwrap();
    assert!(remove(&folder, group, "a", &["d"])[0].is_some());
    assert!(folder.has("c") && folder.has("d"));
}

#[test]
fn a_copy_in_the_trash_is_not_a_copy_to_keep() {
    let folder = Folder::new();
    let content = random(100_000);
    for name in ["a", ".Trash/a"] {
        folder.write(name, &content);
    }
    let group = &folder.find(&["a", ".Trash/a"]).groups[0];
    assert_eq!(group.suggested_keep(), Some(folder.at("a").as_str()));
    assert!(remove(&folder, group, ".Trash/a", &["a"])[0].is_some() && folder.has("a"));
    let errors = remove(&folder, group, "a", &[".Trash/a"]);
    assert!(errors[0].as_ref().unwrap().contains("already in the Trash"));
}

/// The kept copy would be the last one, and go with the next cleanup.
#[test]
fn a_copy_cleaning_would_take_is_kept_only_if_all_are() {
    let folder = Folder::new();
    let content = random(100_000);
    for name in ["cache/a", "cache/b", "mine"] {
        folder.write(name, &content);
    }
    let group = &folder.find(&["cache/a", "cache/b", "mine"]).groups[0];
    assert_eq!(group.suggested_keep(), Some(folder.at("mine").as_str()));
    let errors = remove(&folder, group, "cache/a", &["mine", "cache/b"]);
    assert!(errors[0].as_ref().unwrap().contains("would be the last") && folder.has("mine"));
    assert!(errors[1].is_none(), "one of two in a cache may go: {errors:?}");
    let cached = &folder.find(&["cache/a", "cache/b.trashed"]).groups[0];
    assert_eq!((cached.suggested_keep(), cached.suggested_saving()), (None, 0));
}

#[test]
fn places_that_get_cleaned_are_known_on_every_system() {
    for (system, home, cached) in [
        (System::Mac, "/Users/me", "Library/Caches/com.example/film.mov"),
        (System::Linux, "/home/me", ".cache/foo/film.mov"),
        (System::Windows, "C:/Users/me", "AppData/Local/Temp/film.mov"),
    ] {
        let rules = Rules::new(system, home, Inventory::default(), &[]);
        let catalog = Catalog::new(system, home);
        let target = crate::catalog::Target::new("x", format!("{home}/Old"), crate::catalog::Category::Stale, None);
        let listed = PlanItem { path: format!("{home}/Old"), ..item("x") };
        let list = [Suggestion { found: crate::catalog::Found::new(target, 1), item: listed }];
        let is_cleaned = cleaned_places(&rules, &catalog, &list);
        for path in [cached, "Old/film.mov"] {
            assert!(is_cleaned(&format!("{home}/{path}")), "{system:?} {path}");
        }
        for path in ["Downloads/film.mov", "Movies/film.mov", "Older/film.mov", "work/film.mov"] {
            assert!(!is_cleaned(&format!("{home}/{path}")), "{system:?} {path}");
        }
        assert!(is_cleaned(&paths::join(&rules.temporary, "film.mov")));
    }
}
