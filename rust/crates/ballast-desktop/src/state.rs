//! The app's one model. Pages read it and ask it to do things; it runs them
//! off the UI thread, one at a time, and redraws when something changed.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ballast_core::catalog::Catalog;
use ballast_core::cleaner::PlanItem;
use ballast_core::format;
use ballast_core::preferences::Preferences;
use ballast_core::scan::ScanStatus;
use ballast_core::status::Status;
use ballast_core::suggestions::Suggestion;
use ballast_core::sync::{CancelFlag, unix_now};
use ballast_core::{Error, Result};
use futures_channel::mpsc;
use gpui::{Context, EventEmitter};

use crate::logic::cleanup::{Filter, Ticks, View};
use crate::logic::consequences::Consequences;
use crate::logic::engine::{self, CleanReport, DiskId, Drives, Loaded, Place, PutBack};
use crate::logic::findings::{self, Action, Finding};
use crate::logic::saved::Saved;
use crate::logic::text::{TRASH, plural};
use crate::pages::{PageId, cleanup, explorer};

/// Work a person started. Only one runs at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Scan,
    Clean,
    PutBack,
}

pub struct Job {
    pub work: Work,
    pub title: String,
    pub detail: String,
    /// None when there's no telling how far along it is.
    pub fraction: Option<f32>,
    /// What a cleanup is working through, and how many are done.
    pub items: Arc<Vec<PlanItem>>,
    pub done: usize,
    /// Only what can really be stopped has one.
    pub cancel: Option<CancelFlag>,
}

impl Job {
    pub fn is_stopping(&self) -> bool {
        self.cancel.as_ref().is_some_and(CancelFlag::is_set)
    }
}

/// A question that has to be answered before anything happens.
pub struct Question {
    pub title: String,
    pub text: Vec<String>,
    pub confirm: String,
    /// Something can't be undone: a red button, and a box to tick first.
    pub is_irreversible: bool,
    pub action: Answer,
}

type Answer = Box<dyn FnOnce(&mut Ballast, &mut Context<Ballast>)>;

pub enum Event {
    Go(PageId),
    /// An index changed: pages that show folders read them again.
    IndexChanged,
    /// Nothing is running any more.
    Idle,
}

pub struct Ballast {
    pub preferences: Preferences,
    /// Why nothing can be cleaned: the settings can't be read, and they say
    /// what is protected.
    pub settings_error: Option<String>,
    pub saved: Saved,
    pub has_index: bool,
    pub loaded: Option<Arc<Loaded>>,
    /// Figures from last time, until `loaded` is there.
    pub status: Option<Status>,
    pub is_loading: bool,
    pub job: Option<Job>,
    pub error: Option<String>,

    pub view: View,
    pub ticks: Ticks,
    /// What Clean would clean now: ticked, and nothing twice.
    pub chosen: Arc<Vec<PlanItem>>,
    /// Worked out when the figures change, not on every redraw.
    pub findings: Vec<Finding>,
    /// Added from the Explorer.
    pub picked: Vec<PlanItem>,
    pub permanently: bool,
    pub report: Option<CleanReport>,
    pub put_back: Option<PutBack>,

    pub drives: Option<Drives>,
    /// Where the Explorer should open, until it has.
    pub explore: Option<(DiskId, Place)>,
    pub show_large_files: bool,
    /// The page whose search field should get the keyboard.
    pub find: Option<PageId>,
    /// Shows a question over the page.
    pub on_question: Option<AskFn>,
}

type AskFn = Box<dyn Fn(Question, &mut Context<Ballast>)>;

impl EventEmitter<Event> for Ballast {}

enum Step<T> {
    /// There's news in `latest`.
    Progress,
    Done(T),
}

/// Between two redraws for progress. The window has better things to do.
const PROGRESS: Duration = Duration::from_millis(200);

impl Ballast {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut model = Self {
            preferences: Preferences::default(),
            settings_error: None,
            saved: Saved::load(),
            has_index: engine::has_index(),
            loaded: None,
            status: Status::load(),
            is_loading: false,
            job: None,
            error: None,
            view: View::default(),
            ticks: Ticks::default(),
            chosen: Arc::default(),
            findings: Vec::new(),
            picked: Vec::new(),
            permanently: false,
            report: None,
            put_back: None,
            drives: None,
            explore: None,
            show_large_files: false,
            find: None,
            on_question: None,
        };
        model.read_preferences();
        if model.has_index {
            model.reload(false, cx);
        }
        model
    }

    // MARK: Running things

    /// Runs `work` on a thread of its own. A scan or a cleanup can take
    /// minutes: GPUI's few background threads stay free for short reads.
    fn run<P: Send + 'static, T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&(dyn Fn(P) + Sync)) -> T + Send + 'static,
        progress: impl Fn(&mut Self, P) + 'static,
        done: impl FnOnce(&mut Self, Option<T>, &mut Context<Self>) + 'static,
    ) {
        let (sender, mut receiver) = mpsc::unbounded();
        // Only the newest report counts: they never queue up behind a slow
        // redraw, which would leave no time for a click on Stop.
        let latest: Arc<Mutex<Option<P>>> = Arc::default();
        let news = latest.clone();
        // If no thread can be started the channel closes, and `done` hears None.
        let _ = std::thread::Builder::new().name("ballast-work".into()).spawn(move || {
            let report = |step: P| {
                let was_seen = news.lock().is_ok_and(|mut latest| latest.replace(step).is_none());
                if was_seen {
                    let _ = sender.unbounded_send(Step::Progress);
                }
            };
            let result = work(&report);
            let _ = sender.unbounded_send(Step::Done(result));
        });
        cx.spawn(async move |this, cx| {
            let mut result = None;
            while let Ok(step) = receiver.recv().await {
                match step {
                    Step::Progress => {
                        let step = latest.lock().ok().and_then(|mut latest| latest.take());
                        let _ = this.update(cx, |this, cx| {
                            step.into_iter().for_each(|step| progress(this, step));
                            cx.notify();
                        });
                        cx.background_executor().timer(PROGRESS).await;
                    }
                    Step::Done(value) => result = Some(value),
                }
            }
            let _ = this.update(cx, |this, cx| {
                done(this, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        self.job = None;
        cx.emit(Event::Idle);
    }

    fn fail(&mut self, error: Option<Error>) {
        match error {
            Some(Error::Cancelled) => {}
            Some(error) => self.error = Some(error.to_string()),
            None => {
                self.error = Some(
                    "Something went wrong and Ballast stopped there. History shows what was cleaned until then.".into(),
                )
            }
        }
    }

    /// Cleaning and putting back: closing the window waits for these.
    pub fn is_changing_files(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.work != Work::Scan)
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.job.as_ref().and_then(|j| j.cancel.as_ref()) {
            cancel.set();
            cx.notify();
        }
    }

    // MARK: What's there

    pub fn list(&self) -> &[Suggestion] {
        self.loaded.as_ref().map_or(&[], |l| &l.list)
    }

    pub fn status(&self) -> Option<&Status> {
        self.loaded.as_ref().map(|l| &l.status).or(self.status.as_ref())
    }

    fn take(&mut self, loaded: Loaded) {
        let list: Vec<&PlanItem> = loaded.list.iter().map(|s| &s.item).chain(&self.picked).collect();
        self.ticks.keep(&list);
        self.has_index = true;
        self.loaded = Some(Arc::new(loaded));
        self.choose();
        self.find_what_to_do();
    }

    /// Reads the settings, which another Ballast may have changed too.
    fn read_preferences(&mut self) {
        match Preferences::load() {
            Ok(preferences) => (self.preferences, self.settings_error) = (preferences, None),
            Err(error) => self.settings_error = Some(error.to_string()),
        }
    }

    /// Reads the index again, without measuring anything. `live` also asks
    /// tools that are running.
    pub fn reload(&mut self, live: bool, cx: &mut Context<Self>) {
        if self.is_loading {
            return;
        }
        self.is_loading = true;
        self.read_preferences();
        cx.notify();
        let work = cx.background_executor().spawn(async move { engine::load(live) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.is_loading = false;
                match result {
                    Ok(loaded) => this.take(loaded),
                    Err(error) => this.fail(Some(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Free space again: one system call, when the window comes back.
    pub fn refresh_free_space(&mut self, cx: &mut Context<Self>) {
        let (Some(loaded), None) = (&mut self.loaded, &self.job) else { return };
        let Some(capacity) = ballast_core::status::capacity() else { return };
        // Small changes happen all the time and aren't worth a redraw.
        if (loaded.status.free_bytes - capacity.free).abs() > 50_000_000 {
            let loaded = Arc::make_mut(loaded);
            loaded.status = loaded.status.clone().updated(&capacity);
            self.find_what_to_do();
            cx.notify();
        }
    }

    fn find_what_to_do(&mut self) {
        let Some(loaded) = &self.loaded else { return };
        self.findings = findings::all(&findings::Input {
            free: loaded.status.free_bytes,
            total: loaded.status.total_bytes,
            low_space: self.preferences.low_space_alert.then(|| self.preferences.low_space_threshold()),
            trash: loaded.trash,
            scanned_at: loaded.status.scanned_at,
            list: &loaded.list,
            catalog: Catalog::current(),
        });
    }

    pub fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::ReviewSafe => {
                self.view = View { filter: Filter::Ready, ..View::default() };
                self.tick_safe(cx);
                cx.emit(Event::Go(cleanup::PAGE.id));
            }
            Action::ReviewWaiting | Action::ReviewYourCall => {
                let filter = if action == Action::ReviewWaiting { Filter::QuitFirst } else { Filter::YourCall };
                self.view = View { filter, ..View::default() };
                cx.emit(Event::Go(cleanup::PAGE.id));
            }
            Action::EmptyTrash => self.ask_to_empty_trash(cx),
            Action::LargeFiles => {
                self.show_large_files = true;
                self.explore = Some((DiskId::Startup, Place::Top));
                cx.emit(Event::Go(explorer::PAGE.id));
            }
            Action::Scan => self.scan(DiskId::Startup, cx),
        }
        cx.notify();
    }

    pub fn explore(&mut self, disk: DiskId, place: Place, cx: &mut Context<Self>) {
        self.show_large_files = false;
        self.explore = Some((disk, place));
        cx.emit(Event::Go(explorer::PAGE.id));
        cx.notify();
    }

    pub fn dismiss(&mut self, finding: &Finding, cx: &mut Context<Self>) {
        self.saved.dismissed.dismiss(finding, unix_now());
        self.save(cx);
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.saved.save() {
            self.error = Some(format!("This couldn't be saved: {error}"));
        }
        cx.notify();
    }

    pub fn change_preferences(&mut self, change: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        match engine::change_preferences(change) {
            Ok(preferences) => {
                (self.preferences, self.settings_error) = (preferences, None);
                self.find_what_to_do();
                // Protecting a folder changes verdicts right away.
                self.reload(false, cx);
            }
            Err(error) => self.error = Some(format!("The settings couldn't be saved: {error}")),
        }
        cx.notify();
    }

    // MARK: Scanning

    pub fn scan(&mut self, disk: DiskId, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        self.error = None;
        let used = match &disk {
            DiskId::Startup => ballast_core::status::capacity().map(|c| c.total - c.free),
            DiskId::Drive(id) => {
                let drives = self.drives.iter().flat_map(|d| &d.disks);
                drives.filter(|d| d.id == *id).find_map(|d| Some(d.total - d.free?))
            }
        };
        let cancel = CancelFlag::new();
        self.job = Some(Job {
            work: Work::Scan,
            title: "Scanning".into(),
            detail: String::new(),
            fraction: None,
            items: Arc::default(),
            done: 0,
            cancel: Some(cancel.clone()),
        });
        let on_drive = disk != DiskId::Startup;
        self.run(
            cx,
            move |report: &(dyn Fn(ScanStatus) + Sync)| engine::scan(&disk, report, cancel),
            move |this, status| {
                let Some(job) = &mut this.job else { return };
                job.title = status.title;
                let Some(walk) = status.walk else {
                    (job.detail, job.fraction) = (String::new(), None);
                    return;
                };
                let folders = format::count(walk.dirs as i64);
                job.detail = format!("{folders} folders · {}", format::bytes(walk.bytes));
                // The disk holds more than a walk can see, so it never quite
                // gets there by itself.
                job.fraction = used.filter(|u| *u > 0).map(|u| (walk.bytes as f32 / u as f32).min(0.98));
            },
            move |this, result, cx| {
                match result {
                    Some(Ok(Some(loaded))) => this.take(loaded),
                    Some(Ok(None)) => {}
                    Some(Err(error)) => this.fail(Some(error)),
                    None => this.fail(None),
                }
                if on_drive {
                    this.load_drives(cx);
                }
                cx.emit(Event::IndexChanged);
                this.finish(cx);
            },
        );
        cx.notify();
    }

    pub fn load_drives(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_executor().spawn(async { engine::drives() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(drives) => this.drives = Some(drives),
                    Err(error) => this.fail(Some(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn forget_drive(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(error) = engine::forget(id) {
            self.fail(Some(error));
        }
        self.load_drives(cx);
        cx.emit(Event::IndexChanged);
    }

    // MARK: Cleaning

    pub fn tick_safe(&mut self, cx: &mut Context<Self>) {
        if let Some(loaded) = self.loaded.clone() {
            self.ticks.tick_safe(&loaded.list, Catalog::current());
            self.choose();
        }
        cx.notify();
    }

    pub fn tick(&mut self, items: &[PlanItem], on: bool, cx: &mut Context<Self>) {
        items.iter().for_each(|item| self.ticks.set(item, on));
        self.choose();
        cx.notify();
    }

    pub fn untick_all(&mut self, cx: &mut Context<Self>) {
        self.ticks.clear();
        self.choose();
        cx.notify();
    }

    /// Adds something found in the Explorer to Clean Up, ticked: choosing it
    /// was the look it needed. What's on the list already is only ticked.
    pub fn pick(&mut self, item: PlanItem, cx: &mut Context<Self>) {
        let listed = self.list().iter().any(|s| s.item.path == item.path);
        self.ticks.set(&item, true);
        if !listed && self.ticks.has(&item) && !self.picked.iter().any(|p| p.path == item.path) {
            self.picked.push(item);
        }
        self.choose();
        cx.notify();
    }

    pub fn unpick(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.picked.iter().position(|p| p.path == path) {
            let item = self.picked.remove(at);
            self.ticks.set(&item, false);
        }
        self.choose();
        cx.notify();
    }

    /// After anything about the ticks or the list changed.
    fn choose(&mut self) {
        let items = self.list().iter().map(|s| &s.item).chain(&self.picked);
        self.chosen = Arc::new(self.ticks.chosen(items, Catalog::current()));
    }

    pub fn ask_to_clean(&mut self, cx: &mut Context<Self>) {
        self.ask(self.chosen.to_vec(), self.permanently, cx);
    }

    pub fn ask_to_empty_trash(&mut self, cx: &mut Context<Self>) {
        let bytes = self.loaded.as_ref().map_or(0, |l| l.trash);
        self.ask(vec![engine::trash_item(bytes)], false, cx);
    }

    /// The items are settled here: what's confirmed is what's cleaned, even
    /// if the list changes while the question is open.
    fn ask(&mut self, items: Vec<PlanItem>, permanently: bool, cx: &mut Context<Self>) {
        if items.is_empty() || self.job.is_some() || self.settings_error.is_some() {
            return;
        }
        let consequences = Consequences::of(&items, permanently);
        let mut text = vec![consequences.undo()];
        if consequences.count > 1 {
            text.insert(0, format!("{}.", consequences.summary()));
        }
        self.show(
            Question {
                title: consequences.question(),
                text,
                confirm: consequences.confirm(),
                is_irreversible: consequences.is_irreversible(),
                action: Box::new(move |this, cx| {
                    cx.emit(Event::Go(cleanup::PAGE.id));
                    this.clean(items, permanently, cx);
                }),
            },
            cx,
        );
    }

    pub fn show(&self, question: Question, cx: &mut Context<Self>) {
        if let Some(show) = &self.on_question {
            show(question, cx);
        }
    }

    fn clean(&mut self, items: Vec<PlanItem>, permanently: bool, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        (self.report, self.put_back, self.error) = (None, None, None);
        let (items, cancel) = (Arc::new(items), CancelFlag::new());
        self.job = Some(Job {
            work: Work::Clean,
            title: "Cleaning".into(),
            detail: String::new(),
            fraction: Some(0.0),
            items: items.clone(),
            done: 0,
            cancel: Some(cancel.clone()),
        });
        let count = items.len();
        self.run(
            cx,
            move |report| {
                let result = engine::clean(&items, permanently, cancel, report);
                (result, engine::reload())
            },
            move |this, done| {
                let Some(job) = &mut this.job else { return };
                (job.done, job.fraction) = (done, Some(done as f32 / count as f32));
                if done == count {
                    job.title = "Measuring the space freed".into();
                    (job.fraction, job.cancel) = (None, None);
                }
            },
            |this, result, cx| {
                match result {
                    Some((report, loaded)) => {
                        match report {
                            Ok(report) => this.took(report),
                            Err(error) => this.fail(Some(error)),
                        }
                        // Without an index (only the Trash was emptied)
                        // there's nothing to read again.
                        if let Ok(loaded) = loaded {
                            this.take(loaded);
                        }
                    }
                    None => this.fail(None),
                }
                // Deleting for good is chosen anew each time.
                this.permanently = false;
                cx.emit(Event::IndexChanged);
                this.finish(cx);
            },
        );
        cx.notify();
    }

    fn took(&mut self, report: CleanReport) {
        let cleaned: Vec<&str> =
            report.outcomes.iter().filter(|o| o.succeeded()).map(|o| o.item.path.as_str()).collect();
        self.picked.retain(|p| !cleaned.contains(&p.path.as_str()));
        for outcome in report.outcomes.iter().filter(|o| o.succeeded()) {
            self.ticks.set(&outcome.item, false);
        }
        self.choose();
        self.report = Some(report);
    }

    pub fn put_back(&mut self, id: String, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        self.put_back = None;
        self.job = Some(Job {
            work: Work::PutBack,
            title: "Putting back".into(),
            detail: format!("Moving things from the {TRASH} back where they were"),
            fraction: None,
            items: Arc::default(),
            done: 0,
            cancel: None,
        });
        self.run(
            cx,
            move |_: &(dyn Fn(()) + Sync)| -> (Result<PutBack>, Result<Loaded>) {
                (engine::put_back(&id), engine::reload())
            },
            |_, ()| {},
            |this, result, cx| {
                match result {
                    Some((put_back, loaded)) => {
                        match put_back {
                            Ok(put_back) => this.put_back = Some(put_back),
                            Err(error) => this.fail(Some(error)),
                        }
                        if let Ok(loaded) = loaded {
                            this.take(loaded);
                        }
                    }
                    None => this.fail(None),
                }
                cx.emit(Event::IndexChanged);
                this.finish(cx);
            },
        );
        cx.notify();
    }

    pub fn close_report(&mut self, cx: &mut Context<Self>) {
        (self.report, self.put_back) = (None, None);
        cx.notify();
    }
}

/// How Put Back went, in one line.
pub fn restored(put_back: &PutBack) -> String {
    match put_back.restored {
        0 => "Nothing was put back".into(),
        _ if put_back.problems.is_empty() => "Everything is back where it was".into(),
        n => format!("{} back where they were, but not everything", plural(n, "item")),
    }
}
