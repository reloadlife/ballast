use super::*;
use crate::apps::Inventory;
use crate::exclusions::Exclusions;
use crate::index;
use crate::scan::{IndexTarget, Job, full_scan};

/// A disk of its own: a home folder that's scanned for real.
pub(crate) struct Disk {
    _dir: tempfile::TempDir,
    pub root: String,
}

impl Disk {
    pub fn new(files: &[(&str, usize)]) -> Self {
        // Not Linux's /tmp: macOS's rules read that as "/private/tmp".
        let place = paths::from_native(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap() + "/../../target";
        let place = if cfg!(target_os = "linux") { place.into() } else { std::env::temp_dir() };
        std::fs::create_dir_all(&place).unwrap();
        let dir = tempfile::Builder::new().prefix("ballast-test-").tempdir_in(place).unwrap();
        let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
        for (file, size) in files {
            let path = paths::join(&root, file);
            std::fs::create_dir_all(paths::native(paths::parent(&path).unwrap())).unwrap();
            std::fs::write(paths::native(&path), vec![7; *size]).unwrap();
        }
        Self { _dir: dir, root }
    }

    /// Scans it. Returns the index's path.
    pub fn index(&self) -> String {
        let target = IndexTarget {
            index: paths::join(&self.root, "x.sqlite"),
            root: self.root.clone(),
            device: crate::walker::device(&self.root).unwrap(),
            volume: None,
            excluded: Exclusions::default(),
        };
        full_scan(&target, &Job::default()).unwrap();
        target.index
    }

    pub fn reader(&self) -> Reader {
        // Paths in it are real ones, whatever the system.
        Reader::new(index::open_existing(&self.index()).unwrap(), false)
    }

    fn list(&self, system: System) -> Vec<Suggestion> {
        let rules = Rules::new(system, &self.root, Inventory::default(), &[]);
        current(&self.reader(), &Preferences::default(), &rules, false).unwrap()
    }
}

const MB: usize = 1 << 20;

#[test]
fn lists_known_places_and_build_folders_once() {
    let (system, tool) =
        if cfg!(windows) { (System::Windows, "AppData/Local/pip/cache") } else { (System::Linux, ".cache/uv") };
    let cached = format!("{tool}/a");
    let disk = Disk::new(&[
        ("projects/app/package.json", 10),
        ("projects/app/node_modules/x/a", 3 * MB),
        ("projects/app/node_modules/x/node_modules/a", MB),
        (&cached, 2 * MB),
        (".cache/other/a", 2 * MB),
        ("Documents/letter", 4 * MB),
    ]);
    let list = disk.list(system);
    let row = |path: &str| list.iter().find(|s| s.item.path == paths::join(&disk.root, path));
    let build = row("projects/app/node_modules").expect("the build folder is listed");
    assert_eq!((build.item.name.as_str(), build.can_clean()), ("app/node_modules", true), "{:?}", build.item.safety);
    assert!(row("projects/app/node_modules/x/node_modules").is_none() && row("Documents").is_none());
    assert!(row(tool).is_some(), "{:?}", list.iter().map(|s| &s.item.path).collect::<Vec<_>>());
    if let Some(cache) = row(".cache") {
        assert!(cache.item.bytes < 3 * MB as i64, "uv's cache has its own row");
    }
    // Each byte once, whether or not the rest of .cache is known here.
    let total: i64 = safe(&list, &Catalog::new(system, &disk.root)).iter().map(|s| s.item.bytes).sum();
    let expected = if row(".cache").is_some() { 8 } else { 6 } * MB as i64;
    assert!((expected..expected + MB as i64).contains(&total), "{total}");
}

/// Never "0 to clean" beside a list of safe things: unmeasured, it's the most
/// they can give back.
#[test]
fn safe_items_always_add_up_to_something() {
    let disk = Disk::new(&[("projects/app/package.json", 10), ("projects/app/node_modules/a", 3 * MB)]);
    let mut list = disk.list(System::CURRENT);
    let catalog = Catalog::new(System::CURRENT, &disk.root);
    let build = paths::join(&disk.root, "projects/app/node_modules");
    let safe = crate::status::safe_to_clean(&list, &catalog);
    assert!(safe.certain() == 0 && safe.most() >= 3 * MB as i64, "{safe:?}");
    assert!(safe.phrase().unwrap().starts_with("up to"));
    let mut store = UnsharedStore::at(&paths::join(&disk.root, "unshared.json"));
    store.set(2 * MB as i64, &build, &CleanAction::Remove, crate::sync::unix_now_f64());
    store.attach(&mut list);
    assert_eq!(crate::status::safe_to_clean(&list, &catalog).certain(), 2 * MB as i64);
}

#[test]
fn answers_questions_about_the_index() {
    let disk = Disk::new(&[("a/big/file", 12 * MB), ("a/small/file", MB), ("b_1/file", 11 * MB)]);
    let reader = disk.reader();
    assert_eq!(reader.overview().unwrap().top.len(), 2);
    assert_eq!(reader.child_names(&paths::join(&disk.root, "a")).unwrap(), ["big", "small"]);
    assert_eq!(reader.size(&paths::join(&disk.root, "nope")), None);
    assert_eq!(reader.search("B_", 10).unwrap()[0].path, paths::join(&disk.root, "b_1"));
    let hot = |floor| -> Vec<String> { reader.hotspots(10, floor).unwrap().into_iter().map(|f| f.path).collect() };
    let at = |path: &str| paths::join(&disk.root, path);
    assert_eq!(hot(10 * MB as i64), [at("a/big"), at("b_1")]);
    // On a small drive less counts too.
    assert_eq!(hot(1), [at("a/big"), at("b_1"), at("a/small")]);
}
