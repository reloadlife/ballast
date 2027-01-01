//! Removing things, with the app's own rules asked at every step.

use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use ballast_core::Error;
use ballast_core::apps::Locations;
use ballast_core::cleaner::{self, Cleaner, PlanItem};
use ballast_core::history::{Origin, TrashLog};
use ballast_core::reclaim::Reclaim;
use ballast_core::safety::{Level, Safety};
use serde::{Deserialize, Serialize};

use crate::boundary::{bad_argument, ballast_string_free, call, give, json, put, text};
use crate::job::BallastCancel;
use crate::rules::{Action, Facts};

pub struct BallastVerdict(Option<Safety>);

impl BallastVerdict {
    pub(crate) fn new() -> Self {
        Self(None)
    }
    /// No answer is a no.
    pub(crate) fn answer(self) -> Safety {
        self.0.unwrap_or_else(|| Safety::blocked("Ballast's own rules gave no answer, so it stays."))
    }
}

/// # Safety
/// `verdict` is what the callback was handed, and `reason` is NULL or
/// NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_verdict_set(verdict: *mut BallastVerdict, level: i32, reason: *const c_char) {
    // SAFETY: as the caller promises.
    let (Some(verdict), Ok(reason)) = (unsafe { (verdict.as_mut(), crate::boundary::text(reason, "reason")) }) else {
        return;
    };
    let level = match level {
        0 => Level::Safe,
        1 => Level::QuitFirst,
        2 => Level::Caution,
        _ => Level::Blocked,
    };
    verdict.0 = Some(Safety { level, reason: reason.to_owned(), app: None });
}

#[repr(C)]
pub struct BallastCleaning {
    pub context: *mut c_void,
    pub next: Option<unsafe extern "C" fn(*mut c_void, i64)>,
    pub finished: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
    pub judge: Option<unsafe extern "C" fn(*mut c_void, i64, *const c_char, bool, bool, *mut BallastVerdict)>,
    pub cancel: *const BallastCancel,
}

/// The app's side of a cleanup, which the header says may be used from any
/// thread.
#[derive(Clone, Copy)]
struct App {
    context: *mut c_void,
    judge: unsafe extern "C" fn(*mut c_void, i64, *const c_char, bool, bool, *mut BallastVerdict),
}
// SAFETY: the header makes the caller promise it.
unsafe impl Send for App {}
// SAFETY: as above.
unsafe impl Sync for App {}

impl App {
    fn judge(&self, item: i64, path: &str, is_directory: bool, minds_protection: bool) -> Safety {
        let mut verdict = BallastVerdict::new();
        if let Ok(path) = CString::new(path) {
            // SAFETY: both live until the callback returns.
            unsafe {
                (self.judge)(self.context, item, path.as_ptr(), is_directory, minds_protection, &mut verdict);
            }
        }
        verdict.answer()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    name: String,
    path: String,
    bytes: i64,
    action: Action,
    is_directory: bool,
    level: Level,
    reason: String,
    included: bool,
}

impl From<Item> for PlanItem {
    fn from(item: Item) -> Self {
        Self {
            name: item.name,
            path: item.path,
            bytes: item.bytes,
            action: item.action.into(),
            is_directory: item.is_directory,
            safety: Safety { level: item.level, reason: item.reason, app: None },
            included: item.included,
            reclaim: Reclaim::UNKNOWN,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Options {
    permanently: bool,
    /// What emptying a folder leaves in place.
    kept: Vec<String>,
    /// Folders holding apps, and the Library their data is in.
    roots: Vec<String>,
    library: String,
    staging: String,
    staging_threshold: i64,
    /// For deletes going on in the background.
    wait_seconds: f64,
    /// Look for open apps again before each item.
    look_again: bool,
    /// Where to write it down as it happens; None when the app does.
    log: Option<Log>,
}

#[derive(Deserialize)]
struct Log {
    path: String,
    origin: By,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum By {
    Person,
    Auto,
    Agent,
}

impl From<By> for Origin {
    fn from(by: By) -> Self {
        match by {
            By::Person => Self::Person,
            By::Auto => Self::Auto,
            By::Agent => Self::Agent,
        }
    }
}

#[derive(Serialize)]
struct Moved<'a> {
    from: &'a str,
    to: &'a str,
}

#[derive(Serialize)]
struct Answer<'a> {
    outcomes: Vec<Outcome<'a>>,
    /// The log's record of it.
    record: Option<String>,
    /// Why it stopped: the log couldn't be written.
    problem: Option<String>,
}

#[derive(Serialize)]
struct Outcome<'a> {
    /// Its place in the list.
    item: usize,
    error: &'a Option<String>,
    note: &'a Option<String>,
    moves: Vec<Moved<'a>>,
}

impl<'a> Outcome<'a> {
    fn new(item: usize, outcome: &'a cleaner::Outcome) -> Self {
        let moves = outcome.moves.iter().map(|m| Moved { from: &m.from, to: &m.to }).collect();
        Self { item, error: &outcome.error, note: &outcome.note, moves }
    }
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_clean(
    facts: *const c_char,
    items: *const c_char,
    options: *const c_char,
    cleaning: *const BallastCleaning,
    outcomes: *mut *mut c_char,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        call(error, || {
            // Without the app's rules there is no cleaning.
            let cleaning = cleaning.as_ref().ok_or_else(|| bad_argument("cleaning is missing"))?;
            let judge = cleaning.judge.ok_or_else(|| bad_argument("judge is missing"))?;
            if outcomes.is_null() {
                return Err(bad_argument("outcomes is missing"));
            }
            let app = App { context: cleaning.context, judge };
            let options: Options = json(options, "options")?;
            let items: Vec<PlanItem> = json::<Vec<Item>>(items, "items")?.into_iter().map(PlanItem::from).collect();
            let ready: Vec<usize> = (0..items.len()).filter(|i| items[*i].is_ready()).collect();

            let mut rules = json::<Facts>(facts, "facts")?.rules();
            rules.second_opinion = Some(Box::new(move |path, is_directory, minds_protection| {
                app.judge(-1, path, is_directory, minds_protection)
            }));
            let started = AtomicI64::new(-1);
            let current = || ready[started.load(Ordering::Relaxed) as usize];
            let mut cleaner = Cleaner::new(rules);
            cleaner.permanently = options.permanently;
            cleaner.kept = options.kept;
            cleaner.locations = Locations { roots: options.roots, library: options.library };
            cleaner.staging = options.staging;
            cleaner.staging_threshold = options.staging_threshold;
            cleaner.wait = Some(Duration::try_from_secs_f64(options.wait_seconds).unwrap_or_default());
            cleaner.cancel = cleaning.cancel.as_ref().map(|c| c.0.clone()).unwrap_or_default();
            cleaner.look_again = options.look_again;
            cleaner.check = Some(Box::new(|item| {
                let now = app.judge(current() as i64, &item.path, item.is_directory, true);
                match now.level {
                    Level::Blocked | Level::QuitFirst => Err(now.reason),
                    Level::Caution if item.safety.level != Level::Caution => Err(cleaner::NEEDS_REVIEW.into()),
                    _ => Ok(()),
                }
            }));
            let each = |_: &PlanItem, outcome: Option<&cleaner::Outcome>| {
                let Some(outcome) = outcome else {
                    started.fetch_add(1, Ordering::Relaxed);
                    if let Some(next) = cleaning.next {
                        next(cleaning.context, current() as i64);
                    }
                    return;
                };
                if let Some(finished) = cleaning.finished {
                    let outcome = give(serde_json::to_string(&Outcome::new(current(), outcome)).expect("plain values"));
                    finished(cleaning.context, outcome);
                    ballast_string_free(outcome);
                }
            };
            let (done, problem) = match &options.log {
                Some(log) => cleaner.clean_logged(&items, log.origin.into(), &TrashLog::at(&log.path), each),
                None => (cleaner.clean(&items, each), None),
            };
            let outcomes_done: Vec<Outcome> =
                done.iter().zip(&ready).map(|(outcome, item)| Outcome::new(*item, outcome)).collect();
            let answer = Answer { outcomes: outcomes_done, record: cleaner.recorded.clone(), problem };
            put(outcomes, give(serde_json::to_string(&answer).expect("plain values")));
            Ok(())
        })
    }
}

#[derive(Serialize)]
struct PutBack<'a> {
    restored: Vec<Moved<'a>>,
    problems: Vec<String>,
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_put_back(
    log: *const c_char,
    record: *const c_char,
    result: *mut *mut c_char,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        call(error, || {
            let (log, id) = (TrashLog::at(text(log, "log")?), text(record, "record")?);
            if result.is_null() {
                return Err(bad_argument("result is missing"));
            }
            let record = log.load().into_iter().find(|r| r.id == id);
            let mut record = record.ok_or_else(|| Error::other("That cleanup is no longer in the log."))?;
            let (restored, mut problems) = record.put_back();
            // What came back is back, whether or not the log can say so.
            if let Err(error) = log.mark_restored(id, &restored) {
                problems.push(format!("The cleanup log couldn't be updated: {error}"));
            }
            let restored = restored.iter().map(|m| Moved { from: &m.from, to: &m.to }).collect();
            put(result, give(serde_json::to_string(&PutBack { restored, problems }).expect("plain values")));
            Ok(())
        })
    }
}
