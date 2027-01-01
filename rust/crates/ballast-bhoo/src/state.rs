//! What the pages share: the last look at the disk, what's ticked, and the
//! work that's going on. That runs on threads of its own, one at a time.

use std::sync::Arc;

use ballast_app::block::Part;
use ballast_app::cleanup::View;
use ballast_app::consequences::Consequences;
use ballast_app::engine::{self, CleanReport, DiskId, Loaded, Place, PutBack};
use ballast_app::findings;
use ballast_app::history::Returned;
use ballast_app::home::{self, Leads};
use ballast_app::plan::Plan;
use ballast_app::progress::Progress;
use ballast_app::text::{TRASH, plural};
use ballast_app::tools;
use ballast_core::cleaner::PlanItem;
use ballast_core::findings::{Action, Dismissals, Finding};
use ballast_core::preferences::Preferences;
use ballast_core::status::{self, Status};
use ballast_core::suggestions::Suggestion;
use ballast_core::sync::{CancelFlag, unix_now};
use ballast_core::{Error, Result, platform};
use bhoo::{Background, Frame, Reporter, Waker};

/// Seconds between two looks at how far something is. The window has better
/// things to do.
const PROGRESS: f64 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageId {
    Home,
    CleanUp,
    Explorer,
    History,
}

/// Work a person started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Scan,
    Clean,
    PutBack,
    /// Something long that only reads.
    Read,
}

enum News {
    Progress(Progress),
    /// So many items of a cleanup.
    Done(usize),
    Scanned(Result<Option<Loaded>>),
    Measured(Result<Loaded>),
    /// To look through on Clean Up.
    Found(Result<Vec<PlanItem>>),
    Cleaned(Box<(Result<CleanReport>, Result<Loaded>)>),
    PutBack(Result<PutBack>, Result<Loaded>),
}

pub struct Job {
    pub work: Work,
    pub progress: Progress,
    /// What a cleanup is working through, and how many are done.
    pub items: Arc<Vec<PlanItem>>,
    pub done: usize,
    /// Only what can really be stopped has one.
    pub cancel: Option<CancelFlag>,
    news: Background<News>,
    /// When to look at the news again.
    look_at: f64,
}

impl Job {
    pub fn is_stopping(&self) -> bool {
        self.cancel.as_ref().is_some_and(CancelFlag::is_set)
    }
}

/// A question that has to be answered before anything is cleaned. What's
/// confirmed is what's cleaned, even if the list changes meanwhile.
pub struct Question {
    pub consequences: Consequences,
    /// The box that has to be ticked when something can't be undone.
    pub is_understood: bool,
    items: Vec<PlanItem>,
    permanently: bool,
}

impl Question {
    /// Whether a yes counts yet.
    pub fn is_ready(&self) -> bool {
        !self.consequences.is_irreversible() || self.is_understood
    }
}

pub struct State {
    waker: Waker,
    pub preferences: Preferences,
    /// Why nothing can be cleaned: the settings can't be read, and they say
    /// what is protected.
    pub settings_error: Option<String>,
    /// Why Ballast doesn't run at all: someone else's home folder, where what
    /// it writes would lock them out.
    pub refusal: Option<String>,
    pub has_index: bool,
    /// Another number for every new index: what was read from the last one
    /// has to be read again.
    pub index: u64,
    pub loaded: Option<Arc<Loaded>>,
    /// Figures from last time, until `loaded` is there.
    status: Option<Status>,
    loading: Option<Background<Result<Loaded>>>,
    pub job: Option<Job>,
    /// How much work has ended, one way or another.
    pub ended: u64,
    pub error: Option<String>,

    pub view: View,
    pub plan: Plan,
    pub report: Option<CleanReport>,
    /// How Put Back went, for each cleanup.
    pub returned: Returned,
    pub question: Option<Question>,

    /// What Home says is worth doing, and how much of it was put off.
    pub findings: Vec<Finding>,
    pub put_off: usize,
    dismissals: Dismissals,

    /// The page to go to next.
    pub go: Option<PageId>,
    /// Where the Explorer should open, until it has.
    pub explore: Option<Place>,
    /// And whether with its large files.
    pub show_large_files: bool,
    /// Up and Down belong to nothing else: a page's list can have them.
    pub are_arrows_free: bool,
}

impl State {
    pub fn empty(waker: Waker) -> Self {
        Self {
            waker,
            preferences: Preferences::default(),
            settings_error: None,
            refusal: None,
            has_index: false,
            index: 0,
            loaded: None,
            status: None,
            loading: None,
            job: None,
            ended: 0,
            error: None,
            view: View::default(),
            plan: Plan::default(),
            report: None,
            returned: Returned::default(),
            question: None,
            findings: Vec::new(),
            put_off: 0,
            dismissals: Dismissals::default(),
            go: None,
            explore: None,
            show_large_files: false,
            are_arrows_free: false,
        }
    }

    pub fn new(waker: Waker) -> Self {
        let mut state = Self::empty(waker);
        state.refusal = platform::check_account().err().map(|e| e.to_string());
        if state.refusal.is_none() {
            state.has_index = engine::has_index();
            state.status = Status::load();
            state.read_preferences();
            if state.has_index {
                state.reload(false);
            }
        }
        state
    }

    // MARK: Running things

    /// Starts something that takes a while, unless something else is going on.
    fn begin(
        &mut self,
        work: Work,
        title: &str,
        cancel: Option<CancelFlag>,
        task: impl FnOnce(&Reporter<News>) -> News + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        self.error = None;
        let news = Background::start(self.waker.clone(), move |report| report.send(task(report)));
        let progress = Progress { title: title.into(), ..Progress::default() };
        self.job = Some(Job { work, progress, items: Arc::default(), done: 0, cancel, news, look_at: 0. });
    }

    /// Reads something short for a page, whatever else is going on.
    pub fn read<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Background<T> {
        Background::start(self.waker.clone(), move |report| report.send(work()))
    }

    /// Takes in what other threads have done since the last frame.
    pub fn listen(&mut self, frame: &mut Frame<'_>) {
        if let Some(result) = self.loading.as_ref().and_then(Background::take) {
            self.loading = None;
            match result {
                Ok(loaded) => self.take(loaded),
                Err(error) => self.fail(Some(error)),
            }
        } else if self.loading.as_ref().is_some_and(Background::is_done) {
            self.loading = None;
            self.fail(None);
        }
        while let Some(job) = &mut self.job {
            if job.look_at > frame.time() {
                frame.wake_at(job.look_at);
                return;
            }
            match job.news.take() {
                Some(News::Progress(progress)) => {
                    job.progress = progress;
                    job.look_at = frame.time() + PROGRESS;
                }
                Some(News::Done(count)) => {
                    job.advance(count);
                    job.look_at = frame.time() + PROGRESS;
                }
                Some(result) => {
                    (self.job, self.ended) = (None, self.ended + 1);
                    self.finish(result);
                }
                None if job.news.is_done() => {
                    (self.job, self.ended) = (None, self.ended + 1);
                    self.fail(None);
                }
                None => return,
            }
        }
    }

    fn finish(&mut self, result: News) {
        match result {
            News::Progress(_) | News::Done(_) => {}
            News::Scanned(Ok(loaded)) => {
                loaded.into_iter().for_each(|loaded| self.take(loaded));
                self.index += 1;
            }
            News::Measured(Ok(loaded)) => self.take(loaded),
            News::Scanned(Err(error)) | News::Measured(Err(error)) => self.fail(Some(error)),
            News::Cleaned(result) => {
                let (report, loaded) = *result;
                match report {
                    Ok(report) => {
                        self.change_plan(|plan, list| plan.took(&report, list));
                        self.report = Some(report);
                    }
                    Err(error) => self.fail(Some(error)),
                }
                // Without an index (only the Trash was emptied) there's
                // nothing to read again.
                loaded.into_iter().for_each(|loaded| self.take(loaded));
                // Deleting for good is chosen anew each time.
                self.plan.permanently = false;
                self.index += 1;
            }
            News::Found(Ok(found)) if found.is_empty() => {
                self.error = Some("There's nothing to clean there any more.".into());
            }
            News::Found(Ok(found)) => {
                self.change_plan(|plan, list| plan.look_through(found, None, list));
                self.open_clean_up(View::default());
            }
            News::Found(Err(error)) => self.fail(Some(error)),
            News::PutBack(put_back, loaded) => {
                match put_back {
                    Ok(put_back) => self.returned.add(put_back),
                    Err(error) => self.fail(Some(error)),
                }
                loaded.into_iter().for_each(|loaded| self.take(loaded));
                self.index += 1;
            }
        }
    }

    fn fail(&mut self, error: Option<Error>) {
        match error {
            Some(Error::Cancelled) => {}
            Some(error) => self.error = Some(error.to_string()),
            None => {
                let text = "Something went wrong and Ballast stopped there. History shows what was cleaned until then.";
                self.error = Some(text.into());
            }
        }
    }

    /// Closing the window waits for these.
    pub fn is_changing_files(&self) -> bool {
        self.job.as_ref().is_some_and(|job| matches!(job.work, Work::Clean | Work::PutBack))
    }

    pub fn stop(&self) {
        if let Some(cancel) = self.job.as_ref().and_then(|job| job.cancel.as_ref()) {
            cancel.set();
        }
    }

    // MARK: What's there

    pub fn list(&self) -> &[Suggestion] {
        self.loaded.as_ref().map_or(&[], |l| &l.list)
    }

    pub fn status(&self) -> Option<&Status> {
        self.loaded.as_ref().map(|l| &l.status).or(self.status.as_ref())
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn take(&mut self, loaded: Loaded) {
        self.plan.keep(&loaded.list);
        self.has_index = true;
        self.loaded = Some(Arc::new(loaded));
        self.find_what_to_do();
    }

    /// Free space again, when the window comes back.
    pub fn refresh_free_space(&mut self) {
        if let (Some(loaded), None) = (&mut self.loaded, &self.job)
            && engine::refresh_free_space(loaded)
        {
            self.find_what_to_do();
        }
    }

    // MARK: What to do

    fn find_what_to_do(&mut self) {
        let Some(loaded) = &self.loaded else { return };
        let inputs = findings::inputs(loaded, &self.preferences);
        // The others come with their pages.
        let can = |action: &Action| !matches!(action, Action::Growth | Action::HealthChecks | Action::Activity);
        (self.findings, self.put_off) = findings::shown(&inputs, &self.dismissals, unix_now(), can);
    }

    pub fn dismiss(&mut self, finding: &Finding) {
        self.changed_dismissals(Dismissals::save(finding, unix_now()));
    }

    /// Everything put off with Not Now shows again.
    pub fn bring_back(&mut self) {
        self.changed_dismissals(Dismissals::clear());
    }

    fn changed_dismissals(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.error = Some(format!("This couldn't be saved: {error}"));
        }
        self.dismissals = Dismissals::load();
        self.find_what_to_do();
    }

    pub fn act(&mut self, action: &Action) {
        match action {
            Action::ReviewReady => {
                self.change_plan(Plan::tick_safe);
                self.open_clean_up(home::ready());
            }
            Action::ReviewWaiting => self.open_clean_up(home::waiting()),
            Action::EmptyTrash => self.ask_to_empty_trash(),
            Action::LargestFiles => {
                self.show_large_files = true;
                self.open_folder(Place::Top);
            }
            Action::Installers => {
                self.begin(Work::Read, "Looking for installers", None, |_| News::Found(engine::installers()));
            }
            Action::AdminScan => self.scan_locked(),
            // Not offered here.
            Action::Growth
            | Action::HealthChecks
            | Action::Activity
            | Action::StartApp(_)
            | Action::UnusedApps
            | Action::FullDiskAccess
            | Action::RescanLocked => {}
        }
    }

    pub fn open_part(&mut self, part: Part) {
        match home::leads(part) {
            Leads::ToFolder(place) => self.open_folder(place),
            Leads::ToReady => self.open_clean_up(home::ready()),
        }
    }

    fn open_folder(&mut self, place: Place) {
        (self.explore, self.go) = (Some(place), Some(PageId::Explorer));
    }

    /// The list, and not what came of the last cleanup.
    fn open_clean_up(&mut self, view: View) {
        self.close_report();
        (self.view, self.go) = (view, Some(PageId::CleanUp));
    }

    /// Reads the settings, which another Ballast may have changed too.
    fn read_preferences(&mut self) {
        match Preferences::load() {
            Ok(preferences) => (self.preferences, self.settings_error) = (preferences, None),
            Err(error) => self.settings_error = Some(error.to_string()),
        }
        self.dismissals = Dismissals::load();
    }

    /// Reads the index again, without measuring anything. `live` also asks
    /// tools that are running.
    pub fn reload(&mut self, live: bool) {
        if self.is_loading() {
            return;
        }
        self.read_preferences();
        self.loading = Some(Background::start(self.waker.clone(), move |report| report.send(engine::load(live))));
    }

    pub fn scan(&mut self) {
        let used = status::capacity().map(|c| c.total - c.free);
        let cancel = CancelFlag::new();
        let flag = cancel.clone();
        self.begin(Work::Scan, "Scanning", Some(cancel), move |report| {
            let tell = |status| report.update(News::Progress(Progress::of(status, used)));
            News::Scanned(engine::scan(&DiskId::Startup, &tell, flag))
        });
    }

    /// Measures what only an administrator can read. The system asks for the
    /// password.
    fn scan_locked(&mut self) {
        let cancel = CancelFlag::new();
        let flag = cancel.clone();
        self.begin(Work::Scan, "Waiting for the administrator's password", Some(cancel), move |report| {
            let tell = |status| report.update(News::Progress(Progress::of(status, None)));
            News::Scanned(engine::scan_locked(&tell, flag).map(Some))
        });
    }

    /// Works out what cleaning gives back when something else has the same
    /// blocks, for everything on the list.
    pub fn measure(&mut self) {
        const TITLE: &str = "Measuring what comes back";
        let Some(loaded) = self.loaded.clone() else { return };
        let cancel = CancelFlag::new();
        let flag = cancel.clone();
        self.begin(Work::Read, TITLE, Some(cancel), move |report| {
            let tell = |at: usize, of: usize| {
                let detail = format!("{at} of {}", plural(of, "item"));
                let fraction = Some(at as f32 / of as f32);
                report.update(News::Progress(Progress { title: TITLE.into(), detail, fraction }));
            };
            News::Measured(tools::measure(&loaded.list, &flag, tell).and_then(|_| engine::reload()))
        });
    }

    // MARK: Cleaning

    pub fn change_plan(&mut self, change: impl FnOnce(&mut Plan, &[Suggestion])) {
        change(&mut self.plan, self.loaded.as_ref().map_or(&[], |l| &l.list));
    }

    pub fn ask_to_clean(&mut self) {
        self.ask(self.plan.chosen.to_vec(), self.plan.permanently);
    }

    pub fn ask_to_empty_trash(&mut self) {
        let bytes = self.loaded.as_ref().map_or(0, |l| l.trash);
        self.ask(vec![engine::trash_item(bytes)], false);
    }

    fn ask(&mut self, items: Vec<PlanItem>, permanently: bool) {
        if !items.is_empty() && self.job.is_none() && self.settings_error.is_none() {
            let consequences = Consequences::of(&items, permanently);
            self.question = Some(Question { consequences, is_understood: false, items, permanently });
        }
    }

    /// The question was answered with yes.
    pub fn confirm(&mut self) {
        let Some(question) = self.question.take_if(|question| question.is_ready()) else { return };
        if self.job.is_some() {
            return;
        }
        let Question { items, permanently, .. } = question;
        (self.report, self.returned) = (None, Returned::default());
        let (list, drives, cancel) = (Arc::new(items), self.plan.picked_on.clone(), CancelFlag::new());
        let (items, flag) = (list.clone(), cancel.clone());
        self.begin(Work::Clean, "Cleaning", Some(cancel), move |report| {
            let result = engine::clean(&items, drives, permanently, flag, |done| report.update(News::Done(done)));
            News::Cleaned(Box::new((result, engine::reload())))
        });
        if let Some(job) = &mut self.job {
            (job.items, job.progress.fraction) = (list, Some(0.));
        }
        self.go = Some(PageId::CleanUp);
    }

    pub fn put_back(&mut self, id: String) {
        if self.job.is_some() {
            return;
        }
        self.returned.forget(&id);
        self.begin(Work::PutBack, "Putting back", None, move |_| {
            News::PutBack(engine::put_back(&id), engine::reload())
        });
        if let Some(job) = &mut self.job {
            job.progress.detail = format!("Moving things from the {TRASH} back where they were");
        }
    }

    pub fn close_report(&mut self) {
        (self.report, self.returned) = (None, Returned::default());
    }
}

impl Job {
    fn advance(&mut self, done: usize) {
        let count = self.items.len();
        (self.done, self.progress.fraction) = (done, Some(done as f32 / count.max(1) as f32));
        if done == count {
            self.progress.title = "Measuring the space freed".into();
            (self.progress.fraction, self.cancel) = (None, None);
        }
    }
}
