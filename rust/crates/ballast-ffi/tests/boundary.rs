//! Calls the library the way Swift does: C strings, raw pointers, callbacks.

use std::collections::BTreeSet;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Mutex;

use ballast_core::index::{IndexDb, Mode};
use ballast_core::{paths, volumes, walker};
use ballast_ffi::*;

fn c(text: &str) -> CString {
    CString::new(text).unwrap()
}

/// Runs one call and returns its code and message.
fn run(body: impl FnOnce(*mut *mut c_char) -> i32) -> (i32, String) {
    let mut error = null_mut();
    let code = body(&mut error);
    // SAFETY: NULL, or text from the library that's freed once.
    let message = unsafe {
        let text = if error.is_null() { String::new() } else { CStr::from_ptr(error).to_str().unwrap().to_owned() };
        ballast_string_free(error);
        text
    };
    (code, message)
}

const OK: (i32, String) = (0, String::new());

struct Drive {
    base: tempfile::TempDir,
    root: String,
}

impl Drive {
    fn new(files: &[(&str, usize)]) -> Self {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("Drive");
        for (path, bytes) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![7; *bytes]).unwrap();
        }
        let root = paths::canonical(&paths::from_native(&root).unwrap());
        Self { base, root }
    }

    fn index(&self) -> String {
        paths::from_native(&self.base.path().join("index/index.sqlite")).unwrap()
    }

    fn target(&self) -> CString {
        let target = serde_json::json!({
            "index": self.index(), "root": self.root, "device": walker::device(&self.root).unwrap() as i64,
            "excluded": [paths::join(&self.root, "skipped")],
            "volume": {
                "id": volumes::identifier(&self.root).unwrap_or_default(), "name": "Test", "path": self.root,
                "format": "APFS", "isReadOnly": false, "isJournaled": true, "isRemovable": true, "total": 1, "free": 0,
            },
        });
        c(&target.to_string())
    }

    fn names(&self) -> BTreeSet<String> {
        let db = IndexDb::open(&self.index(), Mode::Read).unwrap();
        let root = db.root().unwrap().unwrap();
        db.children(root.id).unwrap().into_iter().map(|r| r.name).collect()
    }
}

#[derive(Default)]
struct Heard(Mutex<Vec<(String, Option<String>)>>);

unsafe extern "C" fn listen(context: *mut c_void, progress: *const BallastProgress) {
    // SAFETY: the context is the test's `Heard`, and the strings outlive the call.
    unsafe {
        let progress = &*progress;
        let text = |p: *const c_char| CStr::from_ptr(p).to_str().unwrap().to_owned();
        let path = (!progress.path.is_null()).then(|| text(progress.path));
        assert_eq!(progress.is_walking, path.is_some());
        (*context.cast::<Heard>()).0.lock().unwrap().push((text(progress.title), path));
    }
}

#[test]
fn scans_reports_and_rescans() {
    let drive = Drive::new(&[("a/one", 10_000), ("b/two", 10_000), ("skipped/x", 10_000)]);
    let target = drive.target();
    let heard = Heard::default();
    let context = (&raw const heard).cast_mut().cast();
    let job = BallastJob { context, report: Some(listen), cancel: null(), wait_seconds: 0.0 };
    let mut folders = 0;
    // SAFETY: every pointer is to something that outlives the calls.
    unsafe {
        assert_eq!(run(|e| ballast_full_scan(target.as_ptr(), &job, &mut folders, e)), OK);
        assert_eq!(folders, 3); // the drive, a and b
        assert_eq!(drive.names(), ["a", "b"].map(String::from).into());
        let titles: Vec<String> = heard.0.lock().unwrap().iter().map(|h| h.0.clone()).collect();
        assert!(titles.contains(&"Scanning Test".into()) && titles.contains(&"Saving index".into()), "{titles:?}");

        std::fs::remove_dir_all(Path::new(&drive.root).join("b")).unwrap();
        let gone = c(&serde_json::json!([paths::join(&drive.root, "b")]).to_string());
        let title = c("Measuring");
        assert_eq!(run(|e| ballast_rescan(target.as_ptr(), gone.as_ptr(), title.as_ptr(), &job, e)), OK);
        assert_eq!(drive.names(), ["a".to_owned()].into());

        // What the scan running as root sends back, in Swift's field names.
        let nodes = serde_json::json!([{"path": paths::join(&drive.root, "a"), "nodes": [
            {"local": 0, "parent": -1, "name": "a", "own": 5, "ownFiles": 1, "total": 12, "files": 2, "err": 0,
             "newest": 9, "large": []},
            {"local": 1, "parent": 0, "name": "locked", "own": 7, "ownFiles": 1, "total": 7, "files": 1, "err": 0,
             "newest": 9, "large": []},
        ]}]);
        let nodes = c(&nodes.to_string());
        assert_eq!(run(|e| ballast_graft(target.as_ptr(), nodes.as_ptr(), null(), e)), OK);
        let db = IndexDb::open(&drive.index(), Mode::Read).unwrap();
        assert_eq!(db.find(&paths::join(&drive.root, "a/locked")).unwrap().unwrap().total, 7);
    }
}

#[test]
fn says_why_it_stopped() {
    let drive = Drive::new(&[("a/one", 10)]);
    let target = drive.target();
    // SAFETY: as above; the cancel handle is freed once, at the end.
    unsafe {
        let (code, reason) = run(|e| ballast_update(target.as_ptr(), null(), null_mut(), e));
        assert_eq!((code, reason.as_str()), (Code::NeedsFullScan as i32, "there is no index yet"));

        let cancel = ballast_cancel_new();
        ballast_cancel_set(cancel);
        let job = BallastJob { context: null_mut(), report: None, cancel, wait_seconds: f64::NAN };
        assert_eq!(run(|e| ballast_full_scan(target.as_ptr(), &job, null_mut(), e)).0, Code::Cancelled as i32);
        assert!(!Path::new(&drive.index()).exists());
        ballast_cancel_free(cancel);

        for broken in [c("{"), c("[]"), c("{}")] {
            let (code, message) = run(|e| ballast_full_scan(broken.as_ptr(), null(), null_mut(), e));
            assert_eq!(code, Code::BadArgument as i32, "{message}");
        }
        assert_eq!(run(|e| ballast_full_scan(null(), null(), null_mut(), e)).0, Code::BadArgument as i32);
        // Nobody has to listen.
        assert_eq!(ballast_full_scan(null(), null(), null_mut(), null_mut()), Code::BadArgument as i32);
    }
}

#[test]
fn a_locked_index_is_busy() {
    let drive = Drive::new(&[("a/one", 10)]);
    let target = drive.target();
    let _held = ballast_core::scan::IndexLock::acquire(&drive.index(), &Default::default()).unwrap();
    let job = BallastJob { context: null_mut(), report: None, cancel: null(), wait_seconds: 0.0 };
    // SAFETY: as above.
    let (code, _) = run(|e| unsafe { ballast_full_scan(target.as_ptr(), &job, null_mut(), e) });
    assert_eq!(code, Code::Busy as i32);
}

#[test]
fn the_header_lists_exactly_what_the_library_has() {
    let names = |text: &str, before: &str| -> BTreeSet<String> {
        text.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .filter_map(|l| l.split_once('(').map(|(start, _)| start))
            .filter(|start| start.contains(before))
            .filter_map(|start| {
                start.rsplit([' ', '*']).next().filter(|n| n.starts_with("ballast_")).map(str::to_owned)
            })
            .collect()
    };
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let header = std::fs::read_to_string(here.join("include/ballast.h")).unwrap();
    let mut library = BTreeSet::new();
    for file in std::fs::read_dir(here.join("src")).unwrap().flatten() {
        library.extend(names(&std::fs::read_to_string(file.path()).unwrap(), "extern \"C\" fn "));
    }
    assert_eq!(names(&header, "ballast_"), library);
}
