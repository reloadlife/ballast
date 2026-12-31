//! The app's one model. Pages read it and ask it to do things; it runs them
//! off the UI thread, one at a time, and redraws when something changed.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ballast_core::catalog::Catalog;
use ballast_core::cleaner::PlanItem;
use ballast_core::findings::{Action, Dismissals, Finding};
use ballast_core::format;
use ballast_core::health;
use ballast_core::preferences::Preferences;
use ballast_core::scan::ScanStatus;
use ballast_core::status::Status;
use ballast_core::suggestions::Suggestion;
use ballast_core::sync::{CancelFlag, unix_now};
use ballast_core::volumes::MountedVolume;
use ballast_core::{Error, Result, paths, platform};
use futures_channel::mpsc;
use gpui::{Context, EventEmitter, Task};

use crate::logic::cleanup::{Filter, Ticks, View, can_tick};
use crate::logic::consequences::Consequences;
use crate::logic::engine::{self, CleanReport, DiskId, Drives, Loaded, Place, PutBack};
use crate::logic::findings;
use crate::logic::saved::Saved;
use crate::logic::text::{TRASH, plural};
use crate::logic::tools;
use crate::pages::{PageId, cleanup, explorer, growth, health as health_page, pages, performance};

/// Work a person started. Only one runs at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Scan,
    Clean,
    PutBack,
    /// Something long that only reads.
    Read,
    /// Something another tool changes, such as Homebrew.
    Change,
}

/// What a piece of work says while it goes on.
#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub title: String,
    pub detail: String,
    pub fraction: Option<f32>,
}

impl Progress {
    /// `used` is how much a scan of the whole disk will find, when known.
    pub fn of(status: ScanStatus, used: Option<i64>) -> Self {
        let Some(walk) = status.walk else { return Self { title: status.title, ..Self::default() } };
        let folders = format::count(walk.dirs as i64);
        Self {
            title: status.title,
            detail: format!("{folders} folders · {}", format::bytes(walk.bytes)),
            // The disk holds more than a walk can see, so it never quite
            // gets there by itself.
            fraction: used.filter(|u| *u > 0).map(|u| (walk.bytes as f32 / u as f32).min(0.98)),
        }
    }
}

type Report<'a> = &'a (dyn Fn(Progress) + Sync);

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
    /// Takes the place of the box to tick.
    pub typed: Option<Typed>,
    pub action: Answer,
}

/// For what's gone from outside this computer's own files, with no Trash and
/// no history: everything that goes is listed, and a yes is typed out.
pub struct Typed {
    pub word: String,
    /// A name, and what's known about it.
    pub items: Vec<[String; 2]>,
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
    /// Why Ballast doesn't run at all: someone else's home folder, where what
    /// it writes would lock them out.
    pub refusal: Option<String>,
    pub saved: Saved,
    pub has_index: bool,
    pub loaded: Option<Arc<Loaded>>,
    /// Figures from last time, until `loaded` is there.
    pub status: Option<Status>,
    pub is_loading: bool,
    pub job: Option<Job>,
    pub error: Option<String>,
    /// Good news to show until it's dismissed.
    pub notice: Option<String>,

    pub view: View,
    pub ticks: Ticks,
    /// What Clean would clean now: ticked, and nothing twice.
    pub chosen: Arc<Vec<PlanItem>>,
    /// Worked out when the figures change, not on every redraw.
    pub findings: Vec<Finding>,
    pub put_off: usize,
    pub health: Option<Arc<health::Report>>,
    /// Known vulnerabilities in installed packages, from the last check.
    pub vulnerabilities: usize,
    /// Added from the Explorer, a drive or Home.
    pub picked: Vec<PlanItem>,
    /// The drives those were found on, as they were then.
    picked_on: Vec<MountedVolume>,
    pub permanently: bool,
    pub report: Option<CleanReport>,
    pub put_back: Option<PutBack>,

    pub drives: Option<Drives>,
    /// Where the Explorer should open, until it has.
    pub explore: Option<(DiskId, Place)>,
    pub show_large_files: bool,
    /// The page whose search field should get the keyboard.
    pub find: Option<PageId>,
    /// The open page, and whether the window is in front: what a page that
    /// watches something goes by.
    pub current: PageId,
    pub is_active: bool,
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
    fn empty() -> Self {
        Self {
            preferences: Preferences::default(),
            settings_error: None,
            refusal: platform::check_account().err().map(|e| e.to_string()),
            saved: Saved::load(),
            has_index: engine::has_index(),
            loaded: None,
            status: Status::load(),
            is_loading: false,
            job: None,
            error: None,
            notice: None,
            view: View::default(),
            ticks: Ticks::default(),
            chosen: Arc::default(),
            findings: Vec::new(),
            put_off: 0,
            health: None,
            vulnerabilities: 0,
            picked: Vec::new(),
            picked_on: Vec::new(),
            permanently: false,
            report: None,
            put_back: None,
            drives: None,
            explore: None,
            show_large_files: false,
            find: None,
            current: pages()[0].id,
            is_active: true,
            on_question: None,
        }
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut model = Self::empty();
        if model.refusal.is_some() {
            return model;
        }
        model.read_preferences();
        if model.has_index {
            model.reload(false, cx);
        }
        model.check_health(cx);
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

    /// Starts something that takes a while, unless something else is going
    /// on. `done` hears how it went, also when it was stopped. Nothing is
    /// going on any more by then, so it can ask or start something else.
    pub fn begin<T: Send + 'static>(
        &mut self,
        work: Work,
        title: &str,
        cancel: Option<CancelFlag>,
        cx: &mut Context<Self>,
        task: impl FnOnce(Report) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T>, &mut Context<Self>) + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        (self.error, self.notice) = (None, None);
        self.job = Some(Job {
            work,
            title: title.to_owned(),
            detail: String::new(),
            fraction: None,
            items: Arc::default(),
            done: 0,
            cancel,
        });
        self.run(
            cx,
            task,
            |this, progress: Progress| {
                let Some(job) = &mut this.job else { return };
                (job.title, job.detail, job.fraction) = (progress.title, progress.detail, progress.fraction);
            },
            |this, result, cx| {
                this.finish(cx);
                match result {
                    Some(result) => done(this, result, cx),
                    None => this.fail(None),
                }
            },
        );
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        self.job = None;
        cx.emit(Event::Idle);
    }

    pub fn fail(&mut self, error: Option<Error>) {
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

    /// Closing the window waits for these.
    pub fn is_changing_files(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !matches!(j.work, Work::Scan | Work::Read))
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

    pub fn take(&mut self, loaded: Loaded) {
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
        let mut inputs = loaded.inputs.clone();
        (inputs.free, inputs.total) = (loaded.status.free_bytes, loaded.status.total_bytes);
        inputs.low_space = if self.preferences.low_space_alert { self.preferences.low_space_threshold() } else { 0 };
        inputs.health = self.health.as_deref().cloned();
        inputs.vulnerabilities = self.vulnerabilities;
        (self.findings, self.put_off) = findings::shown(&inputs, &Dismissals::load(), unix_now());
    }

    /// Asks the system about its drives and its security, in the background.
    pub fn check_health(&mut self, cx: &mut Context<Self>) {
        let low_space = self.preferences.low_space_threshold();
        let work = cx.background_executor().spawn(async move { health::local(low_space, &CancelFlag::new()) });
        cx.spawn(async move |this, cx| {
            let report = work.await;
            let _ = this.update(cx, |this, cx| {
                this.health = Some(Arc::new(report));
                this.find_what_to_do();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn found_vulnerabilities(&mut self, count: usize) {
        self.vulnerabilities = count;
        self.find_what_to_do();
    }

    pub fn act(&mut self, action: &Action, cx: &mut Context<Self>) {
        match action {
            Action::ReviewReady => {
                self.view = View { filter: Filter::Ready, ..View::default() };
                self.tick_safe(cx);
                cx.emit(Event::Go(cleanup::PAGE.id));
            }
            Action::ReviewWaiting => {
                self.view = View { filter: Filter::QuitFirst, ..View::default() };
                cx.emit(Event::Go(cleanup::PAGE.id));
            }
            Action::EmptyTrash => self.ask_to_empty_trash(cx),
            Action::LargestFiles => {
                self.show_large_files = true;
                self.explore = Some((DiskId::Startup, Place::Top));
                cx.emit(Event::Go(explorer::PAGE.id));
            }
            Action::Installers => self.look_through("Looking for installers", None, cx, engine::installers),
            Action::Growth => cx.emit(Event::Go(growth::PAGE.id)),
            Action::HealthChecks => cx.emit(Event::Go(health_page::PAGE.id)),
            Action::Activity => cx.emit(Event::Go(performance::PAGE.id)),
            Action::AdminScan => self.scan_locked(cx),
            // Never offered here.
            Action::StartApp(_) | Action::UnusedApps | Action::FullDiskAccess | Action::RescanLocked => {}
        }
        cx.notify();
    }

    /// Adds what `find` finds to Clean Up, unticked, for a person to look at.
    pub fn look_through(
        &mut self,
        title: &str,
        drive: Option<MountedVolume>,
        cx: &mut Context<Self>,
        find: impl FnOnce() -> Result<Vec<PlanItem>> + Send + 'static,
    ) {
        self.begin(
            Work::Read,
            title,
            None,
            cx,
            move |_| find(),
            move |this, found, cx| match found {
                Ok(found) if found.is_empty() => {
                    this.error = Some("There's nothing to clean there any more.".into());
                }
                Ok(found) => {
                    drive.into_iter().for_each(|drive| this.pick_on(drive));
                    for item in found {
                        let is_listed =
                            this.list().iter().map(|s| &s.item).chain(&this.picked).any(|i| i.path == item.path);
                        if !is_listed {
                            this.picked.push(item);
                        }
                    }
                    this.view = View::default();
                    (this.report, this.put_back) = (None, None);
                    this.choose();
                    cx.emit(Event::Go(cleanup::PAGE.id));
                }
                Err(error) => this.fail(Some(error)),
            },
        );
    }

    pub fn scan_locked(&mut self, cx: &mut Context<Self>) {
        let cancel = CancelFlag::new();
        self.begin(
            Work::Scan,
            "Waiting for the administrator's password",
            Some(cancel.clone()),
            cx,
            move |report| engine::scan_locked(&|status| report(Progress::of(status, None)), cancel),
            |this, result, cx| {
                match result {
                    Ok(loaded) => this.take(loaded),
                    Err(error) => this.fail(Some(error)),
                }
                cx.emit(Event::IndexChanged);
            },
        );
    }

    pub fn explore(&mut self, disk: DiskId, place: Place, cx: &mut Context<Self>) {
        self.show_large_files = false;
        self.explore = Some((disk, place));
        cx.emit(Event::Go(explorer::PAGE.id));
        cx.notify();
    }

    pub fn dismiss(&mut self, finding: &Finding, cx: &mut Context<Self>) {
        if let Err(error) = Dismissals::save(finding, unix_now()) {
            self.error = Some(format!("This couldn't be saved: {error}"));
        }
        self.find_what_to_do();
        cx.notify();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.saved.save() {
            self.error = Some(format!("This couldn't be saved: {error}"));
        }
        cx.notify();
    }

    pub fn change_preferences(
        &mut self,
        change: impl FnOnce(&mut Preferences) -> Result<()>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let result = Preferences::change(change).and_then(|_| Preferences::load());
        match result {
            Ok(preferences) => {
                (self.preferences, self.settings_error) = (preferences, None);
                self.find_what_to_do();
                // Protecting a folder changes verdicts right away.
                self.reload(false, cx);
                cx.notify();
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    // MARK: Scanning

    pub fn scan(&mut self, disk: DiskId, cx: &mut Context<Self>) {
        let used = match &disk {
            DiskId::Startup => ballast_core::status::capacity().map(|c| c.total - c.free),
            DiskId::Drive(id) => {
                let drives = self.drives.iter().flat_map(|d| &d.disks);
                drives.filter(|d| d.id == *id).find_map(|d| Some(d.total - d.free?))
            }
        };
        let (cancel, on_drive) = (CancelFlag::new(), disk != DiskId::Startup);
        self.begin(
            Work::Scan,
            "Scanning",
            Some(cancel.clone()),
            cx,
            move |report| engine::scan(&disk, &|status| report(Progress::of(status, used)), cancel),
            move |this, result, cx| {
                match result {
                    Ok(Some(loaded)) => this.take(loaded),
                    Ok(None) => {}
                    Err(error) => this.fail(Some(error)),
                }
                if on_drive {
                    this.load_drives(cx);
                }
                cx.emit(Event::IndexChanged);
            },
        );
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
    pub fn pick(&mut self, item: PlanItem, disk: &DiskId, cx: &mut Context<Self>) {
        let listed = self.list().iter().any(|s| s.item.path == item.path);
        self.ticks.set(&item, true);
        if !listed && self.ticks.has(&item) && !self.picked.iter().any(|p| p.path == item.path) {
            self.volume(disk).into_iter().for_each(|drive| self.pick_on(drive));
            self.picked.push(item);
        }
        self.choose();
        cx.notify();
    }

    fn pick_on(&mut self, drive: MountedVolume) {
        if self.picked_on.iter().any(|d| d.path == drive.path && d.id != drive.id) {
            // Those were on another drive that was connected there.
            self.picked.retain(|item| !paths::is_inside(&item.path, &drive.path));
        }
        self.picked_on.retain(|d| d.path != drive.path);
        self.picked_on.push(drive);
    }

    fn volume(&self, disk: &DiskId) -> Option<MountedVolume> {
        let DiskId::Drive(id) = disk else { return None };
        self.drives.as_ref()?.disks.iter().find(|d| d.id == *id)?.mounted.clone()
    }

    pub fn unpick(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.picked.iter().position(|p| p.path == path) {
            let item = self.picked.remove(at);
            self.ticks.set(&item, false);
        }
        self.choose();
        cx.notify();
    }

    pub fn unpick_all(&mut self, cx: &mut Context<Self>) {
        std::mem::take(&mut self.picked).iter().for_each(|item| self.ticks.set(item, false));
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

    /// Asks about one thing found outside the list, and cleans it the same way.
    pub fn ask_to_clean_one(&mut self, item: &PlanItem, cx: &mut Context<Self>) {
        if can_tick(item) {
            self.ask(vec![PlanItem { included: true, ..item.clone() }], false, cx);
        }
    }

    /// Works out what cleaning gives back when something else has the same
    /// blocks, for everything on the list.
    pub fn measure(&mut self, cx: &mut Context<Self>) {
        const TITLE: &str = "Measuring what comes back";
        let Some(loaded) = self.loaded.clone() else { return };
        let cancel = CancelFlag::new();
        self.begin(
            Work::Read,
            TITLE,
            Some(cancel.clone()),
            cx,
            move |report| {
                tools::measure(&loaded.list, &cancel, |at, of| {
                    let detail = format!("{at} of {}", plural(of, "item"));
                    report(Progress { title: TITLE.into(), detail, fraction: Some(at as f32 / of as f32) });
                })?;
                engine::reload()
            },
            |this, result, _| match result {
                Ok(loaded) => this.take(loaded),
                Err(error) => this.fail(Some(error)),
            },
        );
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
        let text = consequences.details().into_iter().chain([consequences.undo()]).collect();
        self.show(
            Question {
                title: consequences.question(),
                text,
                confirm: consequences.confirm(),
                is_irreversible: consequences.is_irreversible(),
                typed: None,
                action: Box::new(move |this, cx| this.clean(items, permanently, cx)),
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
        let (list, drives) = (items.clone(), self.picked_on.clone());
        self.remove(items, cx, move |cancel, done| engine::clean(&list, drives, permanently, cancel, done));
    }

    /// Runs a removal a person has confirmed, on the Clean Up page.
    pub fn remove(
        &mut self,
        items: Vec<PlanItem>,
        cx: &mut Context<Self>,
        task: impl FnOnce(CancelFlag, &(dyn Fn(usize) + Sync)) -> Result<CleanReport> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        (self.report, self.put_back, self.error) = (None, None, None);
        let (count, cancel) = (items.len(), CancelFlag::new());
        self.job = Some(Job {
            work: Work::Clean,
            title: "Cleaning".into(),
            detail: String::new(),
            fraction: Some(0.0),
            items: Arc::new(items),
            done: 0,
            cancel: Some(cancel.clone()),
        });
        cx.emit(Event::Go(cleanup::PAGE.id));
        self.run(
            cx,
            move |report| (task(cancel, report), engine::reload()),
            move |this, done| this.advance(done, count),
            |this, result, cx| this.cleaned(result, cx),
        );
        cx.notify();
    }

    fn advance(&mut self, done: usize, count: usize) {
        let Some(job) = &mut self.job else { return };
        (job.done, job.fraction) = (done, Some(done as f32 / count as f32));
        if done == count {
            job.title = "Measuring the space freed".into();
            (job.fraction, job.cancel) = (None, None);
        }
    }

    fn cleaned(&mut self, result: Option<(Result<CleanReport>, Result<Loaded>)>, cx: &mut Context<Self>) {
        match result {
            Some((report, loaded)) => {
                match report {
                    Ok(report) => self.took(report),
                    Err(error) => self.fail(Some(error)),
                }
                // Without an index (only the Trash was emptied) there's
                // nothing to read again.
                if let Ok(loaded) = loaded {
                    self.take(loaded);
                }
            }
            None => self.fail(None),
        }
        // Deleting for good is chosen anew each time.
        self.permanently = false;
        cx.emit(Event::IndexChanged);
        self.finish(cx);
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

/// Reads something short for a page. Dropping the task forgets the answer.
pub fn read<T: Send + 'static, V: 'static>(
    cx: &mut Context<V>,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
) -> Task<()> {
    let work = cx.background_executor().spawn(async move { work() });
    cx.spawn(async move |this, cx| {
        let result = work.await;
        let _ = this.update(cx, |this, cx| done(this, result, cx));
    })
}

/// How Put Back went, in one line.
pub fn restored(put_back: &PutBack) -> String {
    match put_back.restored {
        0 => "Nothing was put back".into(),
        _ if put_back.problems.is_empty() => "Everything is back where it was".into(),
        n => format!("{} back where they were, but not everything", plural(n, "item")),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::AppContext;

    use super::*;

    /// As after an uninstall, about the data that's left. Asking does nothing
    /// while something is going on.
    #[test]
    fn a_question_can_follow_what_just_ended() {
        let asked = Rc::new(Cell::new(false));
        let note = asked.clone();
        gpui_platform::headless().run(move |cx| {
            let model = cx.new(|_| Ballast::empty());
            model.update(cx, |model, cx| {
                model.on_question = Some(Box::new(move |_, _| note.set(true)));
                let done = |model: &mut Ballast, _, cx: &mut Context<Ballast>| {
                    model.ask_to_clean_one(&engine::trash_item(1), cx);
                };
                model.begin(Work::Change, "Uninstalling", None, cx, |_| Ok(()), done);
            });
            // Keeps the model too, until then.
            let kept = model.clone();
            cx.subscribe(&model, move |_, event, cx| {
                let _ = &kept;
                if matches!(event, Event::Idle) {
                    cx.quit();
                }
            })
            .detach();
        });
        assert!(asked.get());
    }
}
