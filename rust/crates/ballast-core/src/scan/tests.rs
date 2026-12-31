//! The Swift app's `IndexEngineTests`, against the same expectations.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use super::update::{filter, plan};
use super::*;
use crate::changelog::{Change, Outcome, Request};
use crate::index::DirRow;

/// A temporary folder indexed as if it were a volume. It keeps the real
/// volume's identity, so the still-mounted check holds.
struct Drive {
    base: tempfile::TempDir,
    root: String,
}

impl Drive {
    fn new() -> Self {
        let base = tempfile::tempdir().unwrap();
        fs::create_dir(base.path().join("Drive")).unwrap();
        let root = paths::canonical(&paths::from_native(&base.path().join("Drive")).unwrap());
        Self { base, root }
    }

    fn target_at(&self, index: &str) -> IndexTarget {
        let device = walker::device(&self.root).unwrap();
        IndexTarget {
            index: paths::from_native(&self.base.path().join(index)).unwrap(),
            root: self.root.clone(),
            device,
            excluded: Exclusions::default(),
            volume: Some(MountedVolume {
                id: volumes::identifier(&self.root).unwrap_or_default(),
                name: "Test".into(),
                path: self.root.clone(),
                format: "APFS".into(),
                is_read_only: false,
                is_journaled: true,
                is_removable: true,
                total: 0,
                free: 0,
                device,
            }),
        }
    }

    fn target(&self) -> IndexTarget {
        self.target_at("index/index.sqlite")
    }

    fn path(&self, relative: &str) -> String {
        paths::join(&self.root, relative)
    }

    fn native(&self, relative: &str) -> PathBuf {
        paths::native(&self.path(relative))
    }

    fn write(&self, relative: &str, bytes: usize) {
        fs::create_dir_all(self.native(relative).parent().unwrap()).unwrap();
        fs::write(self.native(relative), vec![7; bytes]).unwrap();
    }

    fn link(&self, existing: &str, new: &str) {
        fs::hard_link(self.native(existing), self.native(new)).unwrap();
    }

    fn db(&self) -> IndexDb {
        IndexDb::open(&self.target().index, Mode::Read).unwrap()
    }

    fn row(&self, relative: &str) -> DirRow {
        self.db().find(&self.path(relative)).unwrap().unwrap_or_else(|| panic!("{relative} isn't indexed"))
    }

    fn totals(&self) -> (i64, i64) {
        let root = self.db().root().unwrap().unwrap();
        (root.total, root.files)
    }

    /// The index must say what a full scan of the drive as it is now says,
    /// folder by folder.
    fn check_against_fresh_scan(&self) {
        let fresh = self.target_at("fresh/index.sqlite");
        full_scan(&fresh, &Job::default()).unwrap();
        let rows = |db: IndexDb| {
            let mut rows: Vec<_> = db
                .rows_at_least(i64::MIN)
                .unwrap()
                .into_iter()
                .map(|r| (db.path(r.id).unwrap(), r.own, r.own_files, r.total, r.files, r.err))
                .collect();
            rows.sort();
            rows
        };
        assert_eq!(rows(self.db()), rows(IndexDb::open(&fresh.index, Mode::Read).unwrap()));
    }
}

/// A change log that replays `events` through the update's own filter.
fn replaying(events: Vec<(String, bool)>) -> impl FnMut(Request, &mut dyn FnMut(usize)) -> Outcome {
    move |mut request, progress| {
        for (path, recursive) in &events {
            request.accumulator.add(path, *recursive);
            if request.accumulator.is_full() {
                return Outcome::TooMany(request.accumulator.len());
            }
        }
        progress(request.accumulator.events());
        Outcome::Changes(request.accumulator.into_changes())
    }
}

fn no_wait() -> Job<'static> {
    Job { wait: false, ..Default::default() }
}

#[test]
fn many_repeated_events_are_an_update_not_a_full_scan() {
    let drive = Drive::new();
    for i in 0..40 {
        drive.write(&format!("projects/p{i}/build/out.o"), 20_000);
    }
    let target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    for i in (0..40).step_by(2) {
        drive.write(&format!("projects/p{i}/build/more.o"), 50_000);
    }
    fs::remove_dir_all(drive.native("projects/p1")).unwrap();

    let mut events = Vec::new();
    for round in 0..2_500 {
        events.extend((0..40).map(|i| (drive.path(&format!("projects/p{i}/build/")), false)));
        events.push((format!("/private/var/elsewhere/{}/", round % 7), false));
    }
    events.push((drive.path("projects/"), false));

    let titles = Mutex::new(0);
    let job = Job { report: &|_| *titles.lock().unwrap() += 1, ..Default::default() };
    assert_eq!(update_with(&target, &job, &mut replaying(events)).unwrap(), 41);
    assert!(*titles.lock().unwrap() < 41); // throttled
    drive.check_against_fresh_scan();
    assert_eq!(drive.db().locate(&drive.path("projects/p1")).unwrap().pop().unwrap().path, drive.path("projects"));
}

#[test]
fn too_many_distinct_folders_ask_for_a_full_scan() {
    let drive = Drive::new();
    drive.write("a/one.bin", 10_000);
    let target = drive.target();
    let missing = update_with(&target, &Job::default(), &mut replaying(vec![]));
    assert!(matches!(missing, Err(Error::NeedsFullScan(FullScanReason::NoIndex))));
    full_scan(&target, &Job::default()).unwrap();
    let events = (0..=REPLAY_LIMIT).map(|i| (drive.path(&format!("a/{i}")), false)).collect();
    let result = update_with(&target, &Job::default(), &mut replaying(events));
    assert!(matches!(result, Err(Error::NeedsFullScan(FullScanReason::TooManyChanges))));
    let lost = update_with(&target, &Job::default(), &mut |_, _| Outcome::HistoryLost);
    assert!(matches!(lost, Err(Error::NeedsFullScan(FullScanReason::HistoryLost))));
}

#[test]
fn a_recursive_event_at_the_root_rechecks_top_level_folders_in_place() {
    let drive = Drive::new();
    drive.write("a/one.bin", 30_000);
    drive.write("b/c/two.bin", 30_000);
    let target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    drive.write("b/c/three.bin", 80_000);
    drive.write("new/four.bin", 10_000);
    fs::remove_dir_all(drive.native("a")).unwrap();
    let events = vec![(format!("{}/", drive.root), true)];
    assert_eq!(update_with(&target, &Job::default(), &mut replaying(events)).unwrap(), 3);
    drive.check_against_fresh_scan();
    assert_eq!(drive.row("new").files, 1);
}

#[test]
fn shallow_updates_count_hard_links_once() {
    let drive = Drive::new();
    drive.write("a/keep.bin", 10_000);
    let target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    drive.write("a/data.bin", 200_000);
    drive.link("a/data.bin", "a/data-1.bin");
    drive.link("a/data.bin", "a/data-2.bin");
    // A path that's gone: its parent is re-listed, not rewalked.
    rescan(&target, &[drive.path("a/gone")], "", &Job::default()).unwrap();
    assert_eq!(drive.row("a").own_files, 2);
    drive.check_against_fresh_scan();
}

#[test]
fn a_folder_reached_twice_in_one_update_keeps_its_hard_links() {
    let drive = Drive::new();
    drive.write("p/data.bin", 200_000);
    drive.link("p/data.bin", "p/data-1.bin");
    let target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    // A new folder found by re-listing p, with links of its own and an
    // event of its own, and p itself.
    drive.write("p/new/x.bin", 30_000);
    drive.link("p/new/x.bin", "p/new/y.bin");
    for (p, new) in [(false, true), (false, false)] {
        let events = vec![(drive.path("p"), p), (drive.path("p/new"), new)];
        update_with(&target, &Job::default(), &mut replaying(events)).unwrap();
        assert_eq!((drive.row("p").own_files, drive.row("p/new").own_files), (1, 1));
        drive.check_against_fresh_scan();
    }
    rescan(&target, &[drive.path("p/new"), drive.path("p")], "", &Job::default()).unwrap();
    drive.check_against_fresh_scan();
}

#[test]
fn excluding_and_including_a_folder_needs_no_full_scan() {
    let drive = Drive::new();
    drive.write("keep/a.bin", 10_000);
    drive.write("vms/deep/b.bin", 500_000);
    let mut target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    let before = drive.totals();
    target.excluded = Exclusions::on_drive(&drive.root, [drive.path("vms")]);
    update_with(&target, &Job::default(), &mut replaying(vec![])).unwrap();
    assert!(drive.totals().0 <= before.0 - 500_000);
    target.excluded = Exclusions::default();
    update_with(&target, &Job::default(), &mut replaying(vec![])).unwrap();
    assert_eq!(drive.totals(), before);
}

/// Quiet disks mustn't cost writes: an event for a folder that ends up as
/// it was changes no row but the checkpoint.
#[test]
fn an_event_for_an_unchanged_folder_writes_no_rows() {
    let drive = Drive::new();
    for i in 0..50 {
        drive.write(&format!("d{i}/deep/f"), 5_000);
    }
    let target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    let db = IndexDb::open(&target.index, Mode::Write).unwrap();
    db.exec(
        "CREATE TABLE writes(n); CREATE TRIGGER w AFTER UPDATE ON dirs BEGIN INSERT INTO writes VALUES (1); END;
         CREATE TRIGGER i AFTER INSERT ON dirs BEGIN INSERT INTO writes VALUES (1); END;",
    )
    .unwrap();
    let events = (0..50).map(|i| (drive.path(&format!("d{i}/deep")), false)).collect();
    assert_eq!(update_with(&target, &Job::default(), &mut replaying(events)).unwrap(), 50);
    let writes: i64 = db.connection().query_row("SELECT count(*) FROM writes", [], |r| r.get(0)).unwrap();
    assert_eq!(writes, 0);
}

#[test]
fn a_full_scan_leaves_no_leftovers_and_can_be_updated() {
    let drive = Drive::new();
    drive.write("a/one.bin", 100_000);
    let target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    rescan(&target, &[drive.path("a")], "", &Job::default()).unwrap();
    let before = drive.totals().0;
    drive.write("b/two.bin", 400_000);
    fs::write(format!("{}.building-1", target.index), "abandoned").unwrap();
    full_scan(&target, &Job::default()).unwrap();
    assert!(drive.totals().0 >= before + 400_000);
    let names: Vec<_> = fs::read_dir(drive.base.path().join("index"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains(".building") || n.ends_with("-wal"))
        .collect();
    assert_eq!(names, Vec::<String>::new());
    rescan(&target, &[drive.path("b")], "", &Job::default()).unwrap();
    drive.check_against_fresh_scan();
}

#[test]
fn another_writer_is_reported_not_raced() {
    let drive = Drive::new();
    drive.write("a/one.bin", 10_000);
    let target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    let saved = fs::read(&target.index).unwrap();
    let held = IndexLock::acquire(&target.index, &no_wait()).unwrap();
    assert!(matches!(full_scan(&target, &no_wait()), Err(Error::Busy)));
    assert!(matches!(rescan(&target, &[drive.path("a")], "", &no_wait()), Err(Error::Busy)));
    let job = Job::default();
    job.cancel.set();
    assert!(matches!(update_with(&target, &job, &mut replaying(vec![])), Err(Error::Cancelled)));
    assert_eq!(fs::read(&target.index).unwrap(), saved);
    drop(held);
    full_scan(&target, &no_wait()).unwrap();
}

#[test]
fn cancelling_a_scan_keeps_the_last_index() {
    let drive = Drive::new();
    drive.write("a/one.bin", 10_000);
    let target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    let saved = fs::read(&target.index).unwrap();
    let job = Job::default();
    job.cancel.set();
    assert!(matches!(full_scan(&target, &job), Err(Error::Cancelled)));
    assert_eq!(fs::read(&target.index).unwrap(), saved);
}

#[test]
fn a_volume_swapped_for_another_is_not_saved() {
    let drive = Drive::new();
    drive.write("a/one.bin", 10_000);
    let mut target = drive.target();
    target.device += 1;
    assert!(matches!(full_scan(&target, &Job::default()), Err(Error::VolumeGone(_))));
    assert!(!std::path::Path::new(&target.index).exists());
}

#[test]
fn a_renamed_volume_keeps_its_index() {
    let drive = Drive::new();
    drive.write("a/one.bin", 10_000);
    full_scan(&drive.target(), &Job::default()).unwrap();
    let mut renamed = drive.target();
    renamed.root = drive.path("../Drive 1");
    adopt(&renamed).unwrap();
    assert_eq!(drive.db().root().unwrap().unwrap().name, renamed.root);
    assert_eq!(drive.db().meta("mountPath").unwrap(), Some(renamed.root));
}

#[test]
fn readers_cannot_write_or_create() {
    let drive = Drive::new();
    drive.write("a/node_modules/x.js", 1_000);
    full_scan(&drive.target(), &Job::default()).unwrap();
    assert!(drive.db().set_meta("x", "y").is_err());
    let none = paths::from_native(&drive.base.path().join("none.sqlite")).unwrap();
    assert!(IndexDb::open(&none, Mode::Read).is_err());
    assert!(!std::path::Path::new(&none).exists());
    assert_eq!(drive.db().rows_named(["node_modules"]).unwrap().len(), 1);
    assert_eq!(drive.db().search("DE_mod", 10).unwrap().len(), 1);
    assert_eq!(drive.db().search("%", 10).unwrap().len(), 0);
}

#[test]
fn a_corrupt_index_asks_for_a_full_scan() {
    let drive = Drive::new();
    let target = drive.target();
    fs::create_dir_all(drive.base.path().join("index")).unwrap();
    fs::write(&target.index, "not a valid sqlite database").unwrap();
    let result = update_with(&target, &Job::default(), &mut replaying(vec![]));
    assert!(matches!(result, Err(Error::NeedsFullScan(FullScanReason::CorruptIndex))), "{result:?}");
}

#[test]
fn grafted_subtrees_replace_what_was_there() {
    let drive = Drive::new();
    drive.write("a/b/one.bin", 10_000);
    drive.write("c/two.bin", 10_000);
    let target = drive.target();
    full_scan(&target, &Job::default()).unwrap();
    drive.write("a/b/more.bin", 90_000);
    let mut nodes = Vec::new();
    let path = drive.path("a");
    walk(&path, &WalkOptions::default(), |n| {
        nodes.push(n);
        Ok(())
    })
    .unwrap();
    graft(&target, &[(path, nodes)], &Job::default()).unwrap();
    drive.check_against_fresh_scan();
}

#[test]
fn plans_drop_what_a_recursive_recheck_covers() {
    let drive = Drive::new();
    let mut target = drive.target();
    target.excluded = Exclusions::on_drive(&drive.root, [drive.path("skip")]);
    let change = |p: &str, recursive| Change { path: drive.path(p), recursive };
    let changes =
        [change("a", true), change("a/b", true), change("a/b/c", false), change("ab", false), change("skip/x", false)];
    assert_eq!(plan(&changes, &target), (vec![drive.path("a")], vec![drive.path("ab")]));
    assert_eq!(filter(&target, "/elsewhere"), None);
}

#[test]
fn updates_wait_for_age_or_a_big_change() {
    let (minute, gb) = (60, 1 << 30);
    for (age, change, expected) in
        [(1, 10 * gb, false), (10, gb / 10, false), (10, -2 * gb, true), (10, 2 * gb, true), (45, 0, true)]
    {
        assert_eq!(is_update_due(age * minute, change), expected, "{age} {change}");
    }
}
