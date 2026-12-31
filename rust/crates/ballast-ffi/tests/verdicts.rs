//! Verdicts, reading and cleaning through the C interface.

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::Mutex;

use ballast_core::index::{IndexDb, Mode};
use ballast_core::{paths, walker::WalkNode};
use ballast_ffi::*;
use serde_json::{Value, json};

fn c(value: &Value) -> CString {
    CString::new(value.to_string()).unwrap()
}

/// Runs a call that answers in JSON.
fn ask(body: impl FnOnce(*mut *mut c_char, *mut *mut c_char) -> i32) -> Result<Value, (i32, String)> {
    let (mut answer, mut error) = (null_mut(), null_mut());
    let code = body(&mut answer, &mut error);
    // SAFETY: NULL, or text from the library that's freed once.
    unsafe {
        let text = |p: *mut c_char| {
            let text = (!p.is_null()).then(|| CStr::from_ptr(p).to_str().unwrap().to_owned());
            ballast_string_free(p);
            text
        };
        let (answer, error) = (text(answer), text(error));
        if code == 0 { Ok(serde_json::from_str(&answer.unwrap()).unwrap()) } else { Err((code, error.unwrap())) }
    }
}

/// A home folder of its own.
struct Home {
    _dir: tempfile::TempDir,
    path: String,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = paths::canonical(&paths::from_native(dir.path()).unwrap());
        Self { _dir: dir, path }
    }

    fn at(&self, path: &str) -> String {
        paths::join(&self.path, path)
    }

    fn write(&self, path: &str) {
        let path = paths::native(&self.at(path));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    }

    fn has(&self, path: &str) -> bool {
        paths::exists(&self.at(path))
    }

    fn facts(&self) -> CString {
        c(&json!({
            "home": self.path, "temporary": self.at("temporary"), "protected": [self.at("projects/keep")],
            "running": [{"name": "Editor", "id": "com.example.editor", "pid": 7, "path": self.at("tools/bin/Editor")}],
            "installed": [],
        }))
    }
}

#[test]
fn verdicts_come_with_their_reason_and_app() {
    let home = Home::new();
    let mut rules = null_mut();
    // SAFETY: every pointer outlives the calls, and the rules are freed once.
    unsafe {
        assert_eq!(ballast_rules_new(home.facts().as_ptr(), &mut rules, null_mut()), 0);
        let assess = |path: &str| {
            let path = CString::new(home.at(path)).unwrap();
            ask(|out, e| ballast_assess(rules, path.as_ptr(), true, out, e)).unwrap()
        };
        assert_eq!(assess("projects/app")["level"], "safe");
        let kept = assess("projects/keep/inside");
        assert_eq!((&kept["level"], &kept["reason"]), (&json!("blocked"), &json!("You protected keep in Settings.")));
        let open = assess("tools/bin");
        assert_eq!((&open["level"], &open["app"]["pid"]), (&json!("quitFirst"), &json!(7)));

        let act = |action: Value| {
            let (path, action) = (CString::new(home.at("db")).unwrap(), c(&action));
            ask(|out, e| ballast_assess_action(rules, path.as_ptr(), action.as_ptr(), out, e))
        };
        assert_eq!(act(json!({"type": "command", "command": "npm cache clean --force"})).unwrap()["level"], "safe");
        assert_eq!(act(json!({"type": "vacuum", "owners": [], "requiresReview": true})).unwrap()["level"], "caution");
        let owned = json!({"type": "vacuum", "owners": ["com.example.editor"], "requiresReview": false});
        assert_eq!(act(owned).unwrap()["level"], "quitFirst");
        assert_eq!(act(json!({"type": "explode"})).unwrap_err().0, Code::BadArgument as i32);
        assert_eq!(ask(|out, e| ballast_assess(null(), null(), true, out, e)).unwrap_err().0, 7);
        ballast_rules_free(rules);
    }
}

/// The app in these tests: refuses paths ending in "refused", and items
/// ending in "vetoed".
#[derive(Default)]
struct App(Mutex<Vec<String>>);

unsafe extern "C" fn next(context: *mut c_void, item: i64) {
    // SAFETY: the context is the test's `App`.
    unsafe { &*context.cast::<App>() }.0.lock().unwrap().push(format!("next {item}"));
}

unsafe extern "C" fn finished(context: *mut c_void, outcome: *const c_char) {
    // SAFETY: as above; the text is the library's.
    unsafe {
        let outcome: Value = serde_json::from_str(CStr::from_ptr(outcome).to_str().unwrap()).unwrap();
        (*context.cast::<App>()).0.lock().unwrap().push(format!("done {}", outcome["item"]));
    }
}

unsafe extern "C" fn judge(
    context: *mut c_void,
    item: i64,
    path: *const c_char,
    _: bool,
    _: bool,
    verdict: *mut BallastVerdict,
) {
    // SAFETY: as above; the path and the verdict are the library's.
    unsafe {
        let path = CStr::from_ptr(path).to_str().unwrap();
        (*context.cast::<App>()).0.lock().unwrap().push(format!("{item} {}", paths::name(path)));
        match paths::name(path) {
            "silent" => {}
            "refused" => ballast_verdict_set(verdict, 3, c"The app says no.".as_ptr()),
            "vetoed" if item >= 0 => ballast_verdict_set(verdict, 1, c"The app waits.".as_ptr()),
            "looked" => ballast_verdict_set(verdict, 2, c"The app wants a look.".as_ptr()),
            _ => ballast_verdict_set(verdict, 0, c"Fine.".as_ptr()),
        }
    }
}

#[test]
fn the_stricter_engine_decides_what_goes() {
    let home = Home::new();
    let names = ["ok", "refused", "vetoed", "silent", "looked", "reviewed"];
    for name in names {
        home.write(&format!("projects/{name}/file"));
    }
    for name in ["plain", "refused", "keep"] {
        home.write(&format!("work/cache/{name}/file"));
    }
    let item = |path: &str, action: &str, level: &str, included: bool| {
        json!({"name": path, "path": home.at(path), "bytes": 1, "action": {"type": action}, "isDirectory": true,
               "level": level, "reason": "", "included": included})
    };
    let mut items: Vec<Value> =
        names[..5].iter().map(|n| item(&format!("projects/{n}"), "remove", "safe", true)).collect();
    items.push(item("projects/reviewed", "remove", "caution", false)); // nobody ticked it
    items.push(item("work/cache", "contents", "safe", true));
    let options = c(&json!({
        "permanently": true, "kept": [home.at("work/cache/keep")], "roots": [], "library": home.at("Library"),
        "staging": home.at("staging"), "stagingThreshold": 1 << 30, "waitSeconds": 10,
        "lookAgain": false, "log": null,
    }));
    let (facts, items) = (home.facts(), c(&Value::Array(items)));
    let app = App::default();
    let cleaning = BallastCleaning {
        context: (&raw const app).cast_mut().cast(),
        next: Some(next),
        finished: Some(finished),
        judge: Some(judge),
        cancel: null(),
    };
    // SAFETY: every pointer outlives the call.
    let done =
        ask(|out, e| unsafe { ballast_clean(facts.as_ptr(), items.as_ptr(), options.as_ptr(), &cleaning, out, e) })
            .unwrap();
    let done: Vec<(i64, &str)> = done["outcomes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| (o["item"].as_i64().unwrap(), o["error"].as_str().unwrap_or("")))
        .collect();
    assert_eq!(
        done,
        [
            (0, ""),
            (1, "The app says no."),
            (2, "The app waits."),
            (3, "Ballast's own rules gave no answer, so it stays."),
            (4, ballast_core::cleaner::NEEDS_REVIEW),
            (6, ""),
        ]
    );
    assert!(!home.has("projects/ok"));
    for name in &names[1..] {
        assert!(home.has(&format!("projects/{name}/file")), "{name}");
    }
    assert!(!home.has("work/cache/plain") && home.has("work/cache/refused/file") && home.has("work/cache/keep/file"));
    let heard = app.0.lock().unwrap();
    let at = |line: &str| heard.iter().position(|h| h == line).unwrap();
    assert!(at("next 0") < at("0 ok") && at("0 ok") < at("done 0") && at("done 0") < at("next 1"), "{heard:?}");
    assert!(heard.contains(&"done 6".into()) && !heard.contains(&"next 5".into()), "{heard:?}");

    // No rules of the app's, no cleaning.
    let deaf = BallastCleaning { judge: None, ..cleaning };
    // SAFETY: as above.
    let refused =
        ask(|out, e| unsafe { ballast_clean(facts.as_ptr(), items.as_ptr(), options.as_ptr(), &deaf, out, e) });
    assert_eq!(refused.unwrap_err().0, Code::BadArgument as i32);
}

#[test]
fn an_index_answers_questions() {
    let home = Home::new();
    let index = home.at("index.sqlite");
    let db = IndexDb::open(&index, Mode::Build).unwrap();
    let node = |total: i64, own: i64| WalkNode {
        local: 0,
        parent: -1,
        name: String::new(),
        own,
        own_files: 1,
        total,
        files: 1,
        err: 0,
        newest: 5,
        large: Vec::new(),
    };
    db.upsert(1, None, "/Volumes/X", &node(30 << 20, 0), true).unwrap();
    db.upsert(2, Some(1), "a", &node(30 << 20, 25 << 20), true).unwrap();
    db.upsert(3, Some(2), "b", &node(5 << 20, 5 << 20), true).unwrap();
    db.create_indexes().unwrap();
    db.set_meta("eventId", "12").unwrap();
    db.close().unwrap();

    let path = CString::new(index).unwrap();
    let mut reader = null_mut();
    // SAFETY: every pointer outlives the calls, and the reader is closed once.
    unsafe {
        assert_eq!(ballast_reader_open(path.as_ptr(), false, &mut reader, null_mut()), 0);
        let ask = |question: Value| {
            let question = c(&question);
            ask(|out, e| ballast_reader_ask(reader, question.as_ptr(), out, e)).unwrap()
        };
        assert_eq!(ask(json!({"ask": "meta", "key": "eventId"})), json!({"value": "12"}));
        assert_eq!(ask(json!({"ask": "overview"}))["top"][0]["name"], "a");
        let folder = ask(json!({"ask": "folder", "id": 2}));
        assert_eq!((&folder["trail"][1]["id"], &folder["children"][0]["name"]), (&json!(2), &json!("b")));
        assert_eq!(folder["files"], Value::Null);
        let found = ask(json!({"ask": "locate", "path": "/Volumes/X/a/none"}));
        assert_eq!((&found["row"]["id"], &found["isExact"]), (&json!(2), &json!(false)));
        assert_eq!(ask(json!({"ask": "search", "text": "B", "limit": 5}))[0]["path"], "/Volumes/X/a/b");
        // Drives are small: a folder counts as big from less than 10 MB.
        let spots = ask(json!({"ask": "hotspots", "limit": 9, "floor": 1 << 20}));
        assert_eq!(
            spots.as_array().unwrap().iter().map(|s| &s["path"]).collect::<Vec<_>>(),
            ["/Volumes/X/a", "/Volumes/X/a/b"]
        );
        assert_eq!(ask(json!({"ask": "largeFiles"})), Value::Null);
        assert_eq!(ask(json!({"ask": "locked", "permissionsOnly": false})), json!([]));
        ballast_reader_close(reader);
    }
}

#[test]
fn a_logged_cleanup_can_be_put_back() {
    let home = Home::new();
    // In no system's way: the real Trash gets it, and gives it back.
    home.write("projects/ballast ffi test/file");
    let items = c(&json!([{"name": "x", "path": home.at("projects/ballast ffi test"), "bytes": 1,
        "action": {"type": "remove"}, "isDirectory": true, "level": "safe", "reason": "", "included": true}]));
    let log = home.at("trash-log.json");
    let options = c(&json!({
        "permanently": false, "kept": [], "roots": [], "library": home.at("Library"), "staging": home.at("staging"),
        "stagingThreshold": 1 << 30, "waitSeconds": 1, "lookAgain": false, "log": {"path": log, "origin": "agent"},
    }));
    let app = App::default();
    let context = (&raw const app).cast_mut().cast();
    let cleaning = BallastCleaning { context, next: None, finished: None, judge: Some(judge), cancel: null() };
    let facts = home.facts();
    // SAFETY: every pointer outlives the calls.
    unsafe {
        let done =
            ask(|out, e| ballast_clean(facts.as_ptr(), items.as_ptr(), options.as_ptr(), &cleaning, out, e)).unwrap();
        assert_eq!((&done["outcomes"][0]["error"], &done["problem"]), (&Value::Null, &Value::Null));
        assert!(!home.has("projects/ballast ffi test"));
        let (log, record) = (CString::new(log).unwrap(), CString::new(done["record"].as_str().unwrap()).unwrap());
        let back = ask(|out, e| ballast_put_back(log.as_ptr(), record.as_ptr(), out, e)).unwrap();
        assert_eq!((back["restored"].as_array().unwrap().len(), &back["problems"]), (1, &json!([])));
        assert!(home.has("projects/ballast ffi test/file"));
        // Noted in the log: there's nothing left to put back.
        let again = ask(|out, e| ballast_put_back(log.as_ptr(), record.as_ptr(), out, e)).unwrap();
        assert_eq!(again["restored"], json!([]));
        assert!(ask(|out, e| ballast_put_back(log.as_ptr(), c"none".as_ptr(), out, e)).is_err());
    }
}
