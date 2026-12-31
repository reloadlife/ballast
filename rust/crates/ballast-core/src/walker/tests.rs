use std::fs;

use super::*;

struct Tree(tempfile::TempDir, String);

impl Tree {
    fn new(files: &[(&str, usize)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::on_volume(&paths::canonical(&paths::from_native(dir.path()).unwrap()));
        for (path, size) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![1u8; *size]).unwrap();
        }
        Self(dir, root)
    }
    fn walk(&self, options: &WalkOptions) -> Vec<WalkNode> {
        let mut nodes = Vec::new();
        walk(&self.1, options, |n| {
            nodes.push(n);
            Ok(())
        })
        .unwrap();
        nodes
    }
}

#[test]
fn measures_a_small_tree_like_du() {
    let tree = Tree::new(&[("a/one.bin", 100_000), ("a/b/two.bin", 50_000), ("c/three.bin", 10_000)]);
    // A hard link must be counted once.
    fs::hard_link(tree.0.path().join("a/one.bin"), tree.0.path().join("c/link.bin")).unwrap();
    let nodes = tree.walk(&WalkOptions::default());
    let names: Vec<_> = nodes.iter().skip(1).map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["a", "b", "c"]); // path order, root first
    let root = &nodes[0];
    assert_eq!((root.local, root.parent, root.name.as_str()), (0, -1, tree.1.as_str()));
    assert_eq!(root.files, 3); // the link is skipped
    assert!((160_000..400_000).contains(&root.total), "{}", root.total);
    assert_eq!(root.total, nodes.iter().map(|n| n.own).sum::<i64>());
    assert_eq!((nodes[2].parent, nodes[3].parent), (1, 0));
}

#[test]
fn leaves_excluded_folders_out() {
    let tree = Tree::new(&[("keep/a.bin", 10_000), ("skip/inner/b.bin", 500_000)]);
    let skip = Exclusions::from_fingerprint(&paths::join(&tree.1, "skip"));
    let nodes = tree.walk(&WalkOptions { skip: &skip, ..Default::default() });
    assert_eq!(nodes.len(), 2);
    assert_eq!((nodes[1].name.as_str(), nodes[0].files), ("keep", 1));
    assert!(nodes[0].total < 500_000);
}

/// Whoever lists a folder first, the answer is the same: also for files
/// with several names spread over many folders.
#[test]
fn threads_do_not_change_the_result() {
    let names: Vec<String> = (0..600).map(|i| format!("d{}/s{}/f{i}", i % 40, i % 7)).collect();
    let tree = Tree::new(&names.iter().map(|n| (n.as_str(), 3000)).collect::<Vec<_>>());
    for (i, name) in names.iter().enumerate().take(200) {
        let from = tree.0.path().join(name);
        fs::hard_link(from, tree.0.path().join(format!("d{}/link{i}", (i * 7) % 40))).unwrap();
    }
    let one = tree.walk(&WalkOptions { threads: Threads::Exactly(1), ..Default::default() });
    assert_eq!(one[0].files, 600);
    for _ in 0..8 {
        let many = tree.walk(&WalkOptions { threads: Threads::Exactly(6), ..Default::default() });
        if cfg!(windows) {
            // Which name counts isn't fixed there; the sum is.
            assert_eq!((many[0].total, many[0].files), (one[0].total, one[0].files));
        } else {
            assert_eq!(many, one);
        }
    }
}

/// More folders than one block of the table holds, and threads that leave
/// theirs partly empty.
#[test]
fn every_folder_is_there_once_however_many() {
    let tree = Tree::new(&[]);
    for i in 0..2 * BLOCK + 100 {
        fs::create_dir_all(tree.0.path().join(format!("d{}/s{i}", i % 90))).unwrap();
    }
    fs::write(tree.0.path().join("d7/s7/a"), [1; 3000]).unwrap();
    fs::hard_link(tree.0.path().join("d7/s7/a"), tree.0.path().join("d8/s8/b")).unwrap();
    let one = tree.walk(&WalkOptions { threads: Threads::Exactly(1), ..Default::default() });
    assert_eq!((one.len(), one[0].files), (1 + 90 + 2 * BLOCK + 100, 1));
    let is_ordered = |n: &WalkNode| n.local == 0 || n.parent < n.local;
    assert!(one.iter().enumerate().all(|(at, n)| n.local == at as i64 && is_ordered(n)));
    let many = tree.walk(&WalkOptions { threads: Threads::Exactly(5), ..Default::default() });
    let tell = |n: &WalkNode| (n.local, n.parent, n.name.clone());
    assert!(one.iter().map(tell).eq(many.iter().map(tell)));
    assert_eq!(many[0].total, one[0].total);
}

#[test]
fn lists_large_files_and_still_counts_them() {
    let tree = Tree::new(&[("a/big.mov", 300_000), ("a/small", 1000), ("big2", 200_000)]);
    let nodes = tree.walk(&WalkOptions { large_files: 100_000, ..Default::default() });
    let large: Vec<_> = nodes.iter().map(|n| n.large.iter().map(|f| f.name.as_str()).collect::<Vec<_>>()).collect();
    assert_eq!(large, [vec!["big2"], vec!["big.mov"]]);
    assert_eq!(nodes[1].large[0].size, 300_000);
    assert_eq!(nodes[1].own_files, 2);
    assert!(nodes[1].large[0].modified > 1_600_000_000);
}

/// Big ones are listed by name, so which name it is has to be settled too.
#[cfg(unix)]
#[test]
fn a_large_linked_file_is_listed_where_it_counts() {
    let tree = Tree::new(&[("b/z", 300_000), ("a/x/keep", 10), ("c/small", 3000)]);
    let at = |path: &str| tree.0.path().join(path);
    for name in ["a/x/two", "a/x/one", "c/last"] {
        fs::hard_link(at("b/z"), at(name)).unwrap();
    }
    fs::hard_link(at("c/small"), at("b/small")).unwrap();
    for threads in [1, 4] {
        let nodes =
            tree.walk(&WalkOptions { large_files: 100_000, threads: Threads::Exactly(threads), ..Default::default() });
        let tell =
            |n: &WalkNode| (n.name.clone(), n.own_files, n.large.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
        let found: Vec<_> = nodes[1..].iter().map(tell).collect();
        let none = Vec::new();
        assert_eq!(
            found,
            [
                ("a".into(), 0, none.clone()),
                ("x".into(), 2, vec!["one".to_owned()]),
                ("b".into(), 1, none.clone()),
                ("c".into(), 0, none),
            ]
        );
        assert_eq!((nodes[0].files, nodes[0].total), (3, nodes.iter().map(|n| n.own).sum()));
    }
}

/// Dates before 1970 and errors survive the small records.
#[cfg(unix)]
#[test]
fn old_dates_count_as_none() {
    let tree = Tree::new(&[("a/f", 10)]);
    let old = std::time::UNIX_EPOCH - std::time::Duration::from_secs(86_400);
    for path in ["a/f", "a"] {
        fs::File::open(tree.0.path().join(path)).unwrap().set_modified(old).unwrap();
    }
    assert_eq!(tree.walk(&WalkOptions::default())[1].newest, 0);
}

#[test]
fn links_are_shared_between_walks() {
    let tree = Tree::new(&[("a/f", 50_000)]);
    fs::hard_link(tree.0.path().join("a/f"), tree.0.path().join("g")).unwrap();
    let links = HardLinks::default();
    let options = WalkOptions { links: Some(&links), ..Default::default() };
    assert_eq!(tree.walk(&options)[0].files, 1);
    assert_eq!(tree.walk(&options)[0].files, 0);
}

#[test]
fn cancelling_stops_and_reports_it() {
    let tree = Tree::new(&[("a/f", 1), ("b/f", 1)]);
    let options = WalkOptions { cancelled: &|| true, ..Default::default() };
    assert!(matches!(walk(&tree.1, &options, |_| Ok(())), Err(Error::Cancelled)));
}

#[test]
fn measure_takes_files_folders_and_nothing() {
    let tree = Tree::new(&[("a/f", 50_000)]);
    assert!(measure(&paths::join(&tree.1, "a/f")).unwrap() >= 50_000);
    assert!(measure(&paths::join(&tree.1, "a")).unwrap() >= 50_000);
    assert_eq!(measure(&paths::join(&tree.1, "none")), None);
}

#[cfg(unix)]
#[test]
fn links_to_folders_are_not_followed_and_bad_names_survive() {
    use std::os::unix::ffi::OsStrExt;
    let tree = Tree::new(&[("a/f", 50_000)]);
    std::os::unix::fs::symlink(tree.0.path().join("a"), tree.0.path().join("z")).unwrap();
    assert_eq!(tree.walk(&WalkOptions::default()).len(), 2);
    // APFS refuses such names; Linux file systems take any bytes.
    if fs::create_dir(tree.0.path().join(std::ffi::OsStr::from_bytes(b"b\xff"))).is_ok() {
        let bad = tree.walk(&WalkOptions::default()).pop().unwrap().name;
        assert_eq!(bad, "b\u{FFFD}");
        assert!(!paths::is_exact(&bad));
    }
}

#[cfg(unix)]
#[test]
fn a_locked_folder_keeps_its_errno() {
    use std::os::unix::fs::PermissionsExt;
    let tree = Tree::new(&[("a/f", 50_000)]);
    let locked = tree.0.path().join("a");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let nodes = tree.walk(&WalkOptions::default());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: no arguments. Root reads everything.
    if unsafe { libc::getuid() } != 0 {
        assert_eq!((nodes[1].err, nodes[1].files), (platform::EACCES, 0));
    }
}

/// The kernel's bulk answer against `lstat`, entry by entry, on real folders:
/// compressed system files, resource forks, sockets and links included.
#[cfg(target_os = "macos")]
#[test]
fn bulk_listing_agrees_with_lstat() {
    use std::os::unix::fs::MetadataExt;
    for folder in ["/usr/bin", "/usr/lib", "/Applications", "/private/etc", "/System/Library/CoreServices", "/dev"] {
        let mut expected = (0i64, 0i64);
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let meta = fs::symlink_metadata(entry.path()).unwrap();
            if !meta.is_dir() && !(meta.is_file() && meta.nlink() > 1) {
                expected.0 += meta.blocks() as i64 * 512;
                expected.1 += 1;
            }
        }
        let options = WalkOptions::default();
        let walk = Walk::new(&options, device(folder).unwrap(), options.links.unwrap_or(Box::leak(Box::default())));
        let mut found = (0i64, 0i64);
        system::with_buffer(|buffer| {
            system::list(Path::new(folder), None, &walk, buffer, &mut |entry| {
                if let EntryKind::File { bytes, link: None, .. } = entry.kind {
                    found.0 += bytes;
                    found.1 += 1;
                }
            })
        });
        assert_eq!(found, expected, "{folder}");
    }
}
