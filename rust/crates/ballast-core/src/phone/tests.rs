use super::*;

/// Writes real files, so "is the copy complete" is checked for real.
#[derive(Default)]
struct FakePhone {
    sizes: BTreeMap<String, i64>,
    truncated: Vec<&'static str>,
    failing: Vec<&'static str>,
    refuses_delete: Vec<&'static str>,
    says_nothing: Vec<&'static str>,
    elsewhere: Option<String>,
    /// Names the copies get, when not their own.
    lands: BTreeMap<&'static str, &'static str>,
    deletes: Vec<Vec<String>>,
}

impl FakePhone {
    fn new(items: &[Item]) -> Self {
        Self { sizes: items.iter().map(|i| (i.id.clone(), i.bytes)).collect(), ..Self::default() }
    }
}

impl Device for FakePhone {
    fn copy(&mut self, id: &str, folder: &str) -> Result<String> {
        if self.failing.contains(&id) {
            return Err(Error::other("unplugged"));
        }
        let path = paths::join(self.elsewhere.as_deref().unwrap_or(folder), self.lands.get(id).unwrap_or(&id));
        let size = if self.truncated.contains(&id) { 1 } else { self.sizes[id] };
        std::fs::write(paths::native(&path), vec![0; size as usize])?;
        Ok(path)
    }
    fn delete(&mut self, ids: &[String]) -> Result<Deletion> {
        self.deletes.push(ids.to_vec());
        let is_one = |list: &[&str], id: &String| list.contains(&id.as_str());
        let unknown: HashSet<String> = ids.iter().filter(|i| is_one(&self.says_nothing, i)).cloned().collect();
        let gone = ids.iter().filter(|i| !is_one(&self.refuses_delete, i) && !unknown.contains(*i)).cloned().collect();
        let problem = (!unknown.is_empty()).then(|| "didn't say".to_owned());
        Ok(Deletion { gone, unknown, problem })
    }
}

fn item(id: &str) -> Item {
    Item { id: id.into(), name: id.into(), bytes: 1000, ..Item::default() }
}

fn folder() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = paths::from_native(dir.path()).unwrap();
    (dir, path)
}

/// The rule that keeps photos: only a full copy here lets the original go.
#[test]
fn deletes_only_what_was_copied_in_full() {
    let (_dir, folder) = folder();
    let items = ["good", "cut", "lost", "stuck"].map(item);
    let mut phone = FakePhone::new(&items);
    (phone.truncated, phone.failing, phone.refuses_delete) = (vec!["cut"], vec!["lost"], vec!["stuck"]);
    let outcome = transfer(&items, &mut phone, &folder, true, &CancelFlag::new(), |_| {});
    assert_eq!(phone.deletes, [["good", "stuck"]]);
    assert_eq!((outcome.copied, outcome.deleted, outcome.freed, outcome.kept), (2, 1, 1000, 3));
    assert!(outcome.problem.unwrap().contains("cut"));
}

/// What nobody knows is neither gone nor there, and matters most.
#[test]
fn an_unknown_end_is_counted_apart_and_said_first() {
    let (_dir, folder) = folder();
    let items = ["good", "cut", "quiet"].map(item);
    let mut phone = FakePhone::new(&items);
    (phone.truncated, phone.says_nothing) = (vec!["cut"], vec!["quiet"]);
    let outcome = transfer(&items, &mut phone, &folder, true, &CancelFlag::new(), |_| {});
    assert_eq!((outcome.copied, outcome.deleted, outcome.kept, outcome.unknown), (2, 1, 1, 1));
    assert_eq!(outcome.problem.as_deref(), Some("didn't say"));
}

/// Whoever stops it hears of what it never got to.
#[test]
fn what_was_not_reached_counts_as_kept() {
    let items = ["a", "b", "c", "d"].map(item);
    for (then_delete, kept) in [(false, 2), (true, 4)] {
        let (_dir, folder) = folder();
        let cancel = CancelFlag::new();
        let stop = |index| {
            if index == 1 {
                cancel.set();
            }
        };
        let outcome = transfer(&items, &mut FakePhone::new(&items), &folder, then_delete, &cancel, stop);
        assert_eq!((outcome.copied, outcome.deleted, outcome.kept, outcome.problem), (2, 0, kept, None));
    }
}

#[test]
fn a_copy_that_landed_elsewhere_deletes_nothing() {
    let ((_a, folder), (_b, other)) = (folder(), self::folder());
    let mut phone = FakePhone::new(&[item("a")]);
    phone.elsewhere = Some(other);
    let outcome = transfer(&[item("a")], &mut phone, &folder, true, &CancelFlag::new(), |_| {});
    assert_eq!((outcome.copied, outcome.kept, phone.deletes.len()), (0, 1, 0));
}

/// Phones reuse names: two photos in one file are one photo.
#[test]
fn two_items_in_one_file_delete_neither() {
    for names in [["same", "same"], ["Same", "same"]] {
        let (_dir, folder) = folder();
        let items = [item("a"), item("b"), item("c")];
        let mut phone = FakePhone::new(&items);
        phone.lands = [("a", names[0]), ("b", names[1])].into();
        let outcome = transfer(&items, &mut phone, &folder, true, &CancelFlag::new(), |_| {});
        assert_eq!(phone.deletes, [["c"]], "{names:?}");
        assert_eq!((outcome.copied, outcome.kept), (1, 2));
    }
}

#[test]
fn a_file_that_was_there_before_is_no_copy() {
    let (_dir, folder) = folder();
    std::fs::write(paths::native(&paths::join(&folder, "A")), vec![1; 1000]).unwrap();
    let mut phone = FakePhone::new(&[item("a")]);
    phone.lands = [("a", "A")].into();
    let outcome = transfer(&[item("a")], &mut phone, &folder, true, &CancelFlag::new(), |_| {});
    assert_eq!((outcome.copied, outcome.kept, phone.deletes.len()), (0, 1, 0));
}

#[test]
fn an_unknown_size_is_never_complete() {
    let (_dir, folder) = folder();
    let empty = Item { bytes: 0, ..item("a") };
    let mut phone = FakePhone::new(std::slice::from_ref(&empty));
    transfer(&[empty], &mut phone, &folder, true, &CancelFlag::new(), |_| {});
    assert!(phone.deletes.is_empty());
}

#[test]
fn copying_alone_or_cancelled_deletes_nothing() {
    let (_dir, folder) = self::folder();
    let items = ["a", "b"].map(item);
    let mut phone = FakePhone::new(&items);
    let cancel = CancelFlag::new();
    assert_eq!(transfer(&items, &mut phone, &folder, false, &cancel, |_| {}).copied, 2);
    let (_other, folder) = self::folder();
    let stopped = transfer(&items, &mut phone, &folder, true, &cancel, |index| {
        if index == 1 {
            cancel.set();
        }
    });
    assert_eq!(stopped.copied, 2);
    assert_eq!(transfer(&items, &mut phone, &folder, true, &cancel, |_| {}).copied, 0);
    assert!(phone.deletes.is_empty());
}

/// Names come from the phone, so none may point outside the folder.
#[test]
fn names_stay_in_the_folder() {
    for (claimed, expected) in [
        (Some("IMG_0001.HEIC"), "IMG_0001.HEIC"),
        (Some("Été 2026.mov"), "Été 2026.mov"),
        (Some("../../.zshrc"), "Photo 1"),
        (Some(".."), "Photo 1"),
        (Some(".hidden"), "Photo 1"),
        (Some("/etc/hosts"), "-etc-hosts"),
        (Some("a/../b"), "a-..-b"),
        (Some("a\0b\x1b[2J"), "a-b-[2J"),
        (Some("  "), "Photo 1"),
        (None, "Photo 1"),
    ] {
        assert_eq!(file_name(claimed, "Photo 1"), expected, "{claimed:?}");
    }
    assert_eq!(file_name(Some(&"x".repeat(201)), "Photo 1"), "Photo 1");
    let (_dir, folder) = folder();
    for (copy, expected) in [("a.mov", true), ("../a.mov", false), ("sub/a.mov", false), ("", false)] {
        assert_eq!(is_inside(&paths::join(&folder, copy), &folder), expected, "{copy}");
    }
}

#[test]
fn copying_never_fills_the_disk() {
    let (_dir, folder) = folder();
    let huge = Item { bytes: i64::MAX / 2, ..item("a") };
    assert!(check_room(&[huge], &folder).unwrap_err().to_string().contains("won't fit"));
    assert!(check_room(&[], "/no/such/folder/anywhere").is_err(), "unknown isn't enough");
}

#[test]
fn every_item_is_in_one_group() {
    let video = |id: &str, bytes| Item { is_video: true, bytes, ..item(id) };
    let burst = |id: &str, burst: &str, is_burst_pick| Item { burst: Some(burst.into()), is_burst_pick, ..item(id) };
    let items = vec![
        video("small.MOV", 5),
        video("long.MOV", 900_000_000),
        video("longer.MOV", 2_000_000_000),
        item("IMG_1.PNG"),
        item("IMG_2.HEIC"),
        burst("b1", "x", false),
        burst("b2", "x", true),
        burst("b3", "x", false),
        burst("c1", "y", false),
        burst("c2", "y", false),
    ];
    let groups = Groups::new(items);
    let ids = |list: &[Item]| list.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&groups.videos), ["longer.MOV", "long.MOV"]);
    assert_eq!(ids(&groups.screenshots), ["IMG_1.PNG"]);
    assert_eq!(ids(&groups.burst_extras), ["b1", "b3"], "never a whole burst when no pick is known");
    let mut others = ids(&groups.others);
    others.sort();
    assert_eq!(others, ["IMG_2.HEIC", "b2", "c1", "c2", "small.MOV"]);
}
