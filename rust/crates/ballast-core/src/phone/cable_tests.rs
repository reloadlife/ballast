use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::super::transfer;
use super::*;

/// What a phone holds and was asked, seen from outside too.
#[derive(Default)]
struct Inside {
    folders: BTreeMap<&'static str, Vec<Entry>>,
    /// Contents, when not as many zeros as the phone says.
    contents: BTreeMap<&'static str, Vec<u8>>,
    changed: Vec<&'static str>,
    refuses: Vec<&'static str>,
    closed: Option<&'static str>,
    listed: Vec<String>,
    removed: Vec<String>,
}

#[derive(Default, Clone)]
struct Fake(Rc<RefCell<Inside>>);

impl Source for Fake {
    fn open(&mut self, cancel: &CancelFlag) -> std::result::Result<Vec<Entry>, Closed> {
        if let Some(reason) = self.0.borrow().closed {
            return Err(Closed::Because(reason.into()));
        }
        self.list("", cancel).map_err(Closed::Known)
    }
    fn list(&mut self, folder: &str, _: &CancelFlag) -> Result<Vec<Entry>> {
        let mut inside = self.0.borrow_mut();
        inside.listed.push(folder.into());
        Ok(inside.folders.get(folder).cloned().unwrap_or_default())
    }
    fn fetch(&mut self, entry: &Entry, to: &str, _: &CancelFlag) -> Result<()> {
        let zeros = vec![0; entry.bytes as usize];
        let contents = self.0.borrow().contents.get(entry.id.as_str()).cloned().unwrap_or(zeros);
        Ok(std::fs::write(paths::native(to), contents)?)
    }
    fn look(&mut self, entry: &Entry) -> Result<Entry> {
        let inside = self.0.borrow();
        if inside.removed.contains(&entry.id) {
            return Err(Error::other("not found"));
        }
        let bytes = entry.bytes + i64::from(inside.changed.contains(&entry.id.as_str()));
        Ok(Entry { bytes, ..entry.clone() })
    }
    fn remove(&mut self, entry: &Entry) -> Result<()> {
        if self.0.borrow().refuses.contains(&entry.id.as_str()) {
            return Err(Error::other("refused"));
        }
        self.0.borrow_mut().removed.push(entry.id.clone());
        Ok(())
    }
}

fn folder(id: &str, name: &str) -> Entry {
    Entry { id: id.into(), name: name.into(), is_folder: true, ..Entry::default() }
}

fn file(id: &str, name: &str) -> Entry {
    let date = Some(1_700_000_000);
    Entry { id: id.into(), name: name.into(), bytes: 100, date, can_delete: true, ..Entry::default() }
}

fn phone(kind: Kind, folders: &[(&'static str, Vec<Entry>)]) -> (CablePhone, Fake) {
    let fake = Fake::default();
    fake.0.borrow_mut().folders = folders.iter().cloned().collect();
    (CablePhone::new("Pixel".into(), kind, Box::new(fake.clone())), fake)
}

fn android(files: Vec<Entry>) -> (CablePhone, Fake) {
    phone(Kind::Android, &[("", vec![folder("s", "Internal")]), ("s", vec![folder("d", "DCIM")]), ("d", files)])
}

fn read(phone: &mut CablePhone) -> Result<Vec<Item>> {
    phone.read(Duration::ZERO, &CancelFlag::new(), |_| {})
}

fn here() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = paths::from_native(dir.path()).unwrap();
    (dir, path)
}

fn names(folder: &str) -> Vec<String> {
    let mut names = paths::names_in(folder);
    names.sort();
    names
}

/// A phone holds far more than photos, and reading it takes long.
#[test]
fn only_folders_with_photos_are_read_and_each_once() {
    let (mut phone, fake) = phone(
        Kind::Android,
        &[
            ("", vec![folder("s", "Internal")]),
            ("s", vec![folder("d", "DCIM"), folder("p", "pictures"), folder("a", "Android"), folder("m", "Music")]),
            ("d", vec![folder("c", "Camera"), folder("t", ".thumbnails"), file("x", "notes.txt")]),
            ("c", vec![file("1", "PXL_1.jpg"), file("2", "PXL_2.TS.mp4"), file("3", ".trashed-1-PXL_3.jpg")]),
            ("p", vec![folder("ps", "Screenshots"), file("4", "drawing.png")]),
            ("ps", vec![file("5", "today.jpg")]),
        ],
    );
    let mut percents = Vec::new();
    let items = phone.read(Duration::ZERO, &CancelFlag::new(), |r| percents.push(r)).unwrap();
    let found: BTreeMap<_, _> = items.iter().map(|i| (i.id.as_str(), (i.is_video, i.is_screenshot.unwrap()))).collect();
    assert_eq!(
        found,
        [("1", (false, false)), ("2", (true, false)), ("4", (false, false)), ("5", (false, true))].into()
    );
    let mut listed = fake.0.borrow().listed.clone();
    listed.sort();
    assert_eq!(listed, ["", "c", "d", "p", "ps", "s"]);
    assert_eq!(percents.last(), Some(&Reading::Percent(100)));
    let groups = super::super::Groups::new(items);
    assert_eq!(groups.screenshots.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["5"], "a drawing isn't one");
}

/// Newer iPhones have a folder for each month and no DCIM.
#[test]
fn an_iphone_is_read_whole_and_never_deleted_from() {
    let (mut phone, fake) = phone(
        Kind::Apple,
        &[
            ("", vec![folder("s", "Internal")]),
            ("s", vec![folder("m", "202601__")]),
            ("m", vec![file("1", "IMG_1.JPG")]),
        ],
    );
    let items = read(&mut phone).unwrap();
    assert_eq!((items.len(), items[0].is_screenshot), (1, None));
    assert!(!phone.can_delete());
    let (_dir, to) = here();
    let outcome = transfer(&items, &mut phone, &to, true, &CancelFlag::new(), |_| {});
    assert_eq!((outcome.copied, outcome.deleted, outcome.kept), (1, 0, 1));
    assert!(outcome.problem.unwrap().contains("converted"));
    assert!(fake.0.borrow().removed.is_empty());
}

#[test]
fn a_locked_phone_says_what_to_tap() {
    for (kind, word) in [(Kind::Apple, "Trust"), (Kind::Android, "File transfer"), (Kind::Camera, "Turn it on")] {
        let (mut phone, fake) = phone(kind, &[]);
        assert!(read(&mut phone).unwrap_err().to_string().contains(word));
        fake.0.borrow_mut().closed = Some("I/O problem");
        let error = read(&mut phone).unwrap_err().to_string();
        assert!(error.contains(word) && error.contains("I/O problem"), "{error}");
    }
}

#[test]
fn copies_keep_their_date_and_never_replace_anything() {
    let (mut phone, _) =
        android(vec![file("1", "a.jpg"), file("2", "A.JPG"), file("3", "b?.jpg"), file("4", "con.jpg")]);
    let items = read(&mut phone).unwrap();
    let (_dir, to) = here();
    std::fs::write(paths::native(&paths::join(&to, "a (2).jpg")), "mine").unwrap();
    let outcome = transfer(&items, &mut phone, &to, false, &CancelFlag::new(), |_| {});
    assert_eq!((outcome.copied, outcome.kept, outcome.problem), (4, 0, None));
    assert_eq!(names(&to), ["A (3).JPG", "Photo con.jpg", "a (2).jpg", "a.jpg", "b-.jpg"]);
    assert_eq!(std::fs::read(paths::native(&paths::join(&to, "a (2).jpg"))).unwrap(), b"mine");
    let info = std::fs::metadata(paths::native(&paths::join(&to, "a.jpg"))).unwrap();
    assert_eq!(info.modified().unwrap(), std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000));
}

/// Neither a cut copy nor a converted one counts, and neither is left there.
#[test]
fn only_a_whole_copy_lets_the_original_go() {
    let (mut phone, fake) =
        android(vec![file("1", "good.jpg"), file("2", "cut.jpg"), file("3", "made.heic"), file("4", "real.heic")]);
    let mut heic = vec![0; 100];
    heic[4..12].copy_from_slice(b"ftypheic");
    fake.0.borrow_mut().contents = [("2", vec![0; 99]), ("4", heic)].into();
    let items = read(&mut phone).unwrap();
    let (_dir, to) = here();
    let outcome = transfer(&items, &mut phone, &to, true, &CancelFlag::new(), |_| {});
    assert_eq!((outcome.copied, outcome.deleted, outcome.kept), (2, 2, 2));
    assert_eq!(fake.0.borrow().removed, ["1", "4"]);
    assert_eq!(names(&to), ["good.jpg", "real.heic"]);
}

#[test]
fn what_changed_or_is_protected_or_unclear_stays() {
    let protected = Entry { can_delete: false, ..file("4", "4.jpg") };
    let twins = [file("5", "5.jpg"), file("5", "5.jpg")];
    let (mut phone, fake) =
        android([vec![file("1", "1.jpg"), file("2", "2.jpg"), file("3", "3.jpg"), protected], twins.to_vec()].concat());
    (fake.0.borrow_mut().changed, fake.0.borrow_mut().refuses) = (vec!["2"], vec!["3"]);
    let items = read(&mut phone).unwrap();
    assert!(phone.can_delete());
    let outcome = super::super::delete(&items, &mut phone);
    assert_eq!((outcome.deleted, outcome.kept), (1, 5));
    assert!(outcome.problem.unwrap().contains("changed"));
    assert_eq!(fake.0.borrow().removed, ["1"]);
    let (_dir, to) = here();
    assert!(phone.copy("5", &to).unwrap_err().to_string().contains("same name"));
    assert!(phone.copy("1", &to).unwrap_err().to_string().contains("no longer"));
}

#[test]
fn a_phone_that_allows_nothing_says_so() {
    let (mut phone, _) = android(vec![Entry { can_delete: false, ..file("1", "1.jpg") }]);
    read(&mut phone).unwrap();
    assert_eq!(phone.why_not_delete().as_deref(), Some(super::super::ONLY_COPIES));
}

#[test]
fn stopping_deletes_no_more() {
    let (mut phone, fake) = android(vec![file("1", "1.jpg")]);
    let cancel = CancelFlag::new();
    let items = phone.read(Duration::ZERO, &cancel, |_| {}).unwrap();
    cancel.set();
    assert_eq!(super::super::delete(&items, &mut phone).kept, 1);
    assert!(fake.0.borrow().removed.is_empty());
}

/// Stopped once, a phone that was read doesn't have to be read again.
#[test]
fn a_new_flag_goes_on_after_a_stop() {
    let (mut phone, fake) = android(vec![file("1", "A.JPG")]);
    let stop = CancelFlag::new();
    let items = phone.read(Duration::ZERO, &stop, |_| {}).unwrap();
    stop.set();
    assert_eq!(super::super::delete(&items, &mut phone).deleted, 0);
    phone.stop_with(&CancelFlag::new());
    assert_eq!(super::super::delete(&items, &mut phone).deleted, 1);
    assert_eq!(fake.0.borrow().removed, ["1"]);
}
