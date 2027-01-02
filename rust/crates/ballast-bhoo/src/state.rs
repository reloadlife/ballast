//! What the pages share: the last look at the disk, what's ticked, and the
//! work that's going on. That runs on threads of its own, one at a time.

use std::sync::Arc;

use ballast_app::apps as app_words;
use ballast_app::block::Part;
use ballast_app::cleanup::{self, View};
use ballast_app::consequences::Consequences;
use ballast_app::drives;
use ballast_app::duplicates::{self as copies, Planned};
use ballast_app::engine::{self, CleanReport, DiskId, Drives, Loaded, Place, PutBack};
use ballast_app::findings;
use ballast_app::health as health_words;
use ballast_app::history::Returned;
use ballast_app::home::{self, Leads};
use ballast_app::performance;
use ballast_app::phone::{self as phone_words, Errand};
use ballast_app::plan::Plan;
use ballast_app::progress::Progress;
use ballast_app::projects as project_words;
use ballast_app::snapshots as snapshot_words;
use ballast_app::text::{TRASH, is_typed, plural};
use ballast_app::tools::{self, Tree};
use ballast_core::cleaner::PlanItem;
use ballast_core::duplicates::Report as Found;
use ballast_core::findings::{Action, Dismissals, Finding};
use ballast_core::health;
use ballast_core::monitor::groups::Group;
use ballast_core::monitor::stop;
use ballast_core::phone::Item;
use ballast_core::preferences::Preferences;
use ballast_core::programs::{Listing, Preview, Removed};
use ballast_core::snapshots::{self, Survey};
use ballast_core::status::{self, Status};
use ballast_core::suggestions::Suggestion;
use ballast_core::sync::{CancelFlag, unix_now};
use ballast_core::text::plain;
use ballast_core::volumes::{Disk, MountedVolume};
use ballast_core::vulnerabilities::{self, Inventory};
use ballast_core::{Error, Result, platform};
use bhoo::{Background, Frame, Reporter, TextEditor, Waker};

use crate::duplicates::Copies;
use crate::phone::{self, Phones};
use crate::snapshots::Snapshots;

/// Seconds between two looks at how far something is. The window has better
/// things to do.
const PROGRESS: f64 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageId {
    Home,
    CleanUp,
    Explorer,
    Growth,
    Duplicates,
    Apps,
    Media,
    SystemData,
    Snapshots,
    Drives,
    Phone,
    History,
    Projects,
    Performance,
    Health,
}

/// Work a person started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Scan,
    Clean,
    PutBack,
    /// Something else that changes the computer.
    Change,
    /// Something long that only reads.
    Read,
}

enum News {
    Progress(Progress),
    /// So many items of a cleanup.
    Done(usize),
    Scanned(Result<Option<Loaded>>),
    Measured(Result<Loaded>),
    /// To look through on Clean Up, and the drive it was found on.
    Found(Result<Vec<PlanItem>>, Option<MountedVolume>),
    /// Large files with the same contents.
    Compared(Result<Found>),
    /// The copies that were picked, and what's known about each now.
    Judged(Vec<Planned>, Result<Vec<Vec<PlanItem>>>),
    /// What uninstalling an app does, as what installed it says.
    Previewed(Box<Result<Preview>>, Arc<Listing>),
    /// It's gone, and what it left behind. None when no password was given.
    Uninstalled(Result<Option<(Removed, Option<PlanItem>)>>),
    /// Snapshots, through the tools that made them.
    Thinned(Result<snapshots::Removed>),
    /// What's on the phone with this number.
    Listed(usize, Result<(phone_words::Phone, phone::Listing)>),
    /// A copy or a deletion, and what's on the phone after it when that
    /// changed.
    Handled(Result<(phone_words::Done, Option<phone::Listing>)>),
    /// A worktree, and what there is after it.
    TreeRemoved(Result<()>, Result<Loaded>),
    /// A drive's index is gone.
    Forgot(String, Result<()>),
    Cleaned(Box<(Result<CleanReport>, Result<Loaded>)>),
    PutBack(Result<PutBack>, Result<Loaded>),
    /// What osv.dev knows about the packages.
    Answered(Result<vulnerabilities::Report>),
}

pub struct Job {
    pub work: Work,
    /// The disk a scan is of.
    pub disk: Option<DiskId>,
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

/// A question that has to be answered first.
pub struct Question {
    pub title: String,
    pub texts: Vec<String>,
    /// What the button that says yes is called.
    pub confirm: String,
    pub is_irreversible: bool,
    /// The box that has to be ticked when something can't be undone.
    pub is_understood: bool,
    /// In place of the box, for what goes for good and isn't in History.
    pub typed: Option<Typed>,
    yes: Yes,
}

/// Everything that goes is listed, and a yes is typed out.
pub struct Typed {
    pub word: String,
    /// A name, and what's known about it.
    pub items: Vec<[String; 2]>,
    pub editor: TextEditor,
}

/// What a yes does.
enum Yes {
    /// What's confirmed is what's cleaned, even if the list changes meanwhile.
    Clean { items: Vec<PlanItem>, permanently: bool },
    /// Copies of these files, each while the one that's kept is there.
    Remove { found: Arc<Found>, planned: Vec<(Planned, Vec<PlanItem>)> },
    /// Exactly what was shown, out of these apps.
    Uninstall(Box<Preview>, Arc<Listing>),
    /// Exactly these snapshots.
    Thin(Vec<snapshots::Step>),
    /// Exactly these, off the phone on show.
    Handle(Errand, Vec<Item>),
    /// This worktree, of the repository at this path.
    RemoveTree(Tree, String),
    /// The index of the drive with this identifier, and this name.
    Forget { id: String, name: String },
    /// Sends the names and versions of these packages to osv.dev.
    Send(Arc<Inventory>),
    /// This app, and how.
    End(Box<Group>, stop::Action),
}

impl Question {
    /// A title, what it means, and what the button that says yes is called.
    fn new((title, texts, confirm): (String, Vec<String>, String), is_irreversible: bool, yes: Yes) -> Self {
        Self { title, texts, confirm, is_irreversible, is_understood: false, typed: None, yes }
    }

    /// Whether a yes counts yet.
    pub fn is_ready(&self) -> bool {
        match &self.typed {
            Some(typed) => is_typed(&typed.word, typed.editor.text()),
            None => !self.is_irreversible || self.is_understood,
        }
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
    /// Something worth saying that isn't wrong.
    pub notice: Option<String>,

    pub view: View,
    pub plan: Plan,
    pub report: Option<CleanReport>,
    /// How Put Back went, for each cleanup.
    pub returned: Returned,
    pub question: Option<Question>,
    /// Files that are there twice, once they were compared.
    pub copies: Option<Copies>,
    /// What's installed, once Unused Apps was opened.
    pub apps: Option<Arc<Listing>>,
    listing: Option<Background<Listing>>,
    /// What other tools keep, once Snapshots was opened.
    pub snapshots: Option<Snapshots>,
    surveying: Option<Background<Survey>>,
    /// What's on a cable, while Phone is open.
    pub phones: Phones,
    /// What to know about an app only a terminal can uninstall, and the
    /// command.
    pub by_hand: Option<(String, String)>,
    /// An app that's being asked to go.
    ending: Option<Background<Result<()>>>,

    /// What Home says is worth doing, and how much of it was put off.
    pub findings: Vec<Finding>,
    pub put_off: usize,
    dismissals: Dismissals,

    /// What the system says about its drives and its security.
    pub health: Option<health::Report>,
    checking: Option<Background<health::Report>>,
    /// What osv.dev said, when it was asked.
    pub vulnerabilities: Option<vulnerabilities::Report>,

    /// The other disks, once Drives was opened.
    pub drives: Option<Drives>,
    looking: Option<Background<Result<Drives>>>,

    /// The page to go to next.
    pub go: Option<PageId>,
    /// The disk the Explorer shows.
    pub disk: DiskId,
    /// Where the Explorer should open on it, until it has.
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
            notice: None,
            view: View::default(),
            plan: Plan::default(),
            report: None,
            returned: Returned::default(),
            question: None,
            copies: None,
            apps: None,
            listing: None,
            snapshots: None,
            surveying: None,
            phones: Phones::default(),
            by_hand: None,
            ending: None,
            findings: Vec::new(),
            put_off: 0,
            dismissals: Dismissals::default(),
            health: None,
            checking: None,
            vulnerabilities: None,
            drives: None,
            looking: None,
            go: None,
            disk: DiskId::Startup,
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
                state.keep_health_fresh();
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
        (self.error, self.notice) = (None, None);
        let news = Background::start(self.waker.clone(), move |report| report.send(task(report)));
        let progress = Progress { title: title.into(), ..Progress::default() };
        self.job = Some(Job { work, disk: None, progress, items: Arc::default(), done: 0, cancel, news, look_at: 0. });
    }

    /// Reads something short for a page, whatever else is going on.
    pub fn read<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Background<T> {
        self.start(move |report| report.send(work()))
    }

    /// The same for something that tells more than once.
    pub fn start<T: Send + 'static>(&self, work: impl FnOnce(&Reporter<T>) + Send + 'static) -> Background<T> {
        Background::start(self.waker.clone(), work)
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
        if let Some(looking) = &self.looking {
            let (drives, is_done) = (looking.take(), looking.is_done());
            if drives.is_some() || is_done {
                self.looking = None;
            }
            match drives {
                Some(Ok(drives)) => self.drives = Some(drives),
                Some(Err(error)) => self.fail(Some(error)),
                None => {}
            }
        }
        if let Some(listing) = &self.listing {
            let (apps, is_done) = (listing.take(), listing.is_done());
            if apps.is_some() || is_done {
                self.listing = None;
                self.apps = Some(Arc::new(apps.unwrap_or_default()));
            }
        }
        if let Some(surveying) = &self.surveying {
            let (survey, is_done) = (surveying.take(), surveying.is_done());
            if survey.is_some() || is_done {
                self.surveying = None;
                self.snapshots = Some(Snapshots::new(survey.unwrap_or_default()));
            }
        }
        if let Some(looking) = &self.phones.looking {
            let (found, is_done) = (looking.take(), looking.is_done());
            if found.is_some() || is_done {
                self.phones.looking = None;
                let found = found.map(|found| found.map_err(|error| error.to_string()));
                self.phones.found = Some(found.unwrap_or_else(|| Ok(Vec::new())));
            }
        }
        if let Some(checking) = &self.checking {
            let (report, is_done) = (checking.take(), checking.is_done());
            if report.is_some() || is_done {
                self.checking = None;
                // Without an answer, one that says nothing could be checked.
                self.health = Some(report.unwrap_or(health::Report { date: unix_now(), ..Default::default() }));
                self.find_what_to_do();
            }
        }
        if let Some(ending) = &self.ending {
            let (result, is_done) = (ending.take(), ending.is_done());
            if result.is_some() || is_done {
                self.ending = None;
            }
            if let Some(Err(error)) = result {
                self.fail(Some(error));
            }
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
                result if result.is_some() || job.news.is_done() => {
                    let was_on_drive = matches!(job.disk, Some(DiskId::Drive(_)));
                    (self.job, self.ended) = (None, self.ended + 1);
                    match result {
                        Some(result) => self.finish(result),
                        None => {
                            self.phones.at_work = None;
                            self.fail(None);
                        }
                    }
                    if was_on_drive {
                        self.look_for_drives();
                    }
                }
                _ => return,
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
                        if let Some(copies) = &mut self.copies {
                            copies.took(&report);
                        }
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
            News::Found(Ok(found), drive) if found.is_empty() => {
                let on_this = "There's nothing to clean there any more.";
                self.error = Some(if drive.is_some() { drives::NOTHING_TO_CLEAN } else { on_this }.into());
            }
            News::Found(Ok(found), drive) => {
                self.change_plan(|plan, list| plan.look_through(found, drive, list));
                self.open_clean_up(View::default());
            }
            News::Found(Err(error), _) => self.fail(Some(error)),
            News::Compared(Ok(found)) => self.copies = Some(Copies::new(found)),
            News::Judged(planned, Ok(items)) => self.ask_to_remove(planned, items),
            News::Compared(Err(error)) | News::Judged(_, Err(error)) => self.fail(Some(error)),
            News::Previewed(preview, listing) => match *preview {
                Ok(preview) => self.ask_to_uninstall(preview, listing),
                Err(error) => self.fail(Some(error)),
            },
            News::Uninstalled(result) => {
                self.look_for_apps();
                match result {
                    Ok(None) => self.notice = Some(app_words::NOT_GIVEN.into()),
                    Ok(Some((removed, left))) => {
                        let told = if removed.is_gone { &mut self.notice } else { &mut self.error };
                        *told = Some(plain(&removed.message));
                        // Its data is a question of its own, and goes to the Trash.
                        if let Some(item) = left {
                            self.ask_to_clean_one(&item);
                        }
                    }
                    Err(error) => self.fail(Some(error)),
                }
            }
            News::Thinned(result) => {
                self.look_for_snapshots();
                self.refresh_free_space();
                match result.map(|removed| snapshot_words::outcome(&removed)) {
                    Ok(Ok(text)) => self.notice = Some(text),
                    Ok(Err(text)) => self.error = Some(text),
                    Err(error) => self.fail(Some(error)),
                }
            }
            News::Listed(at, result) => {
                self.phones.at_work = None;
                match result {
                    Ok((phone, listing)) => {
                        // Whether it lets go of anything is only known now.
                        if let Some(Ok(found)) = &mut self.phones.found {
                            found[at] = phone;
                        }
                        self.phones.show(Some(listing));
                    }
                    Err(error) => self.fail(Some(error)),
                }
            }
            News::Handled(result) => {
                self.phones.at_work = None;
                self.refresh_free_space();
                match result {
                    Ok((done, listing)) => {
                        match phone_words::outcome(&done.outcome, done.was_stopped) {
                            Ok(text) => self.notice = Some(text),
                            Err(text) => self.error = Some(text),
                        }
                        if done.left.is_some() {
                            self.phones.show(listing);
                        }
                    }
                    Err(error) => self.fail(Some(error)),
                }
            }
            News::TreeRemoved(result, loaded) => {
                if let Err(error) = result {
                    self.fail(Some(error));
                }
                loaded.into_iter().for_each(|loaded| self.take(loaded));
                // Git says what's left, whether it went or not.
                self.index += 1;
            }
            News::Forgot(id, result) => {
                if let Err(error) = result {
                    self.fail(Some(error));
                } else if self.disk == DiskId::Drive(id) {
                    self.disk = DiskId::Startup;
                }
                self.index += 1;
                self.look_for_drives();
            }
            News::Answered(Ok(report)) => {
                self.vulnerabilities = Some(report);
                self.find_what_to_do();
            }
            News::Answered(Err(error)) => self.fail(Some(error)),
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
        self.is_cleaning() || self.job.as_ref().is_some_and(|job| job.work == Work::Change)
    }

    /// What Clean Up shows in place of its list.
    pub fn is_cleaning(&self) -> bool {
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
        let mut inputs = findings::inputs(loaded, &self.preferences);
        inputs.health = self.health.clone();
        inputs.vulnerabilities = self.vulnerabilities.as_ref().map_or(0, |report| report.matches.len());
        (self.findings, self.put_off) = findings::shown(&inputs, &self.dismissals, unix_now(), |_| true);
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
                self.open_folder(DiskId::Startup, Place::Top);
            }
            Action::Installers => {
                self.begin(Work::Read, "Looking for installers", None, |_| News::Found(engine::installers(), None));
            }
            Action::AdminScan => self.scan_locked(),
            Action::Growth => self.go = Some(PageId::Growth),
            Action::HealthChecks => self.go = Some(PageId::Health),
            Action::Activity => self.go = Some(PageId::Performance),
            // Not offered here.
            Action::StartApp(_) | Action::UnusedApps | Action::FullDiskAccess | Action::RescanLocked => {}
        }
    }

    pub fn open_part(&mut self, part: Part) {
        match home::leads(part) {
            Leads::ToFolder(place) => self.open_folder(DiskId::Startup, place),
            Leads::ToReady => self.open_clean_up(home::ready()),
        }
    }

    fn open_folder(&mut self, disk: DiskId, place: Place) {
        (self.disk, self.explore, self.go) = (disk, Some(place), Some(PageId::Explorer));
    }

    /// Something on the list, which is all on the disk Ballast runs on.
    pub fn show_in_explorer(&mut self, path: String) {
        self.open_folder(DiskId::Startup, Place::Path(path));
    }

    /// The list, and not what came of the last cleanup.
    pub fn open_clean_up(&mut self, view: View) {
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

    pub fn scan(&mut self, disk: DiskId) {
        if self.job.is_some() {
            return;
        }
        let used = match &disk {
            DiskId::Startup => status::capacity().map(|c| c.total - c.free),
            DiskId::Drive(id) => self.drives.as_ref().and_then(|drives| drives.used(id)),
        };
        let cancel = CancelFlag::new();
        let (flag, scanned) = (cancel.clone(), disk.clone());
        self.begin(Work::Scan, "Scanning", Some(cancel), move |report| {
            let tell = |status| report.update(News::Progress(Progress::of(status, used)));
            News::Scanned(engine::scan(&scanned, &tell, flag))
        });
        if let Some(job) = &mut self.job {
            job.disk = Some(disk);
        }
    }

    /// Measures what only an administrator can read. The system asks for the
    /// password.
    pub fn scan_locked(&mut self) {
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

    // MARK: Health

    /// Asks the system about its drives and its security, which only reads.
    pub fn check_health(&mut self) {
        if self.checking.is_none() {
            let low_space = self.preferences.low_space_threshold();
            self.checking = Some(self.read(move || health::local(low_space, &CancelFlag::new())));
        }
    }

    /// Whoever shows it asks for this: there's no timer.
    pub fn keep_health_fresh(&mut self) {
        if health_words::is_old(self.health.as_ref(), unix_now()) {
            self.check_health();
        }
    }

    pub fn is_checking_health(&self) -> bool {
        self.checking.is_some()
    }

    /// Nothing is sent before a yes, and each check asks for its own.
    pub fn ask_to_send(&mut self, packages: Arc<Inventory>) {
        if self.job.is_none() && !packages.packages.is_empty() {
            let (title, texts, confirm) = health_words::question(&packages);
            self.question = Some(Question::new((title, texts, confirm), false, Yes::Send(packages)));
        }
    }

    /// The packages aren't the ones it was about any more.
    pub fn forget_vulnerabilities(&mut self) {
        self.vulnerabilities = None;
        self.find_what_to_do();
    }

    // MARK: Apps that run

    /// Whatever else is going on: it can be what slows that down.
    pub fn ask_to_end(&mut self, group: Group, action: stop::Action) {
        let (title, texts, confirm) = performance::question(&group, action);
        // What isn't saved is lost for good.
        let is_irreversible = action == stop::Action::Force;
        let yes = Yes::End(Box::new(group), action);
        self.question = Some(Question::new((title, texts, confirm), is_irreversible, yes));
    }

    // MARK: Other drives

    /// Asks the system which are connected, and looks which have an index.
    pub fn look_for_drives(&mut self) {
        self.looking = Some(self.read(engine::drives));
    }

    pub fn is_looking_for_drives(&self) -> bool {
        self.looking.is_some()
    }

    /// None for the disk Ballast runs on, and for one that isn't connected.
    pub fn volume(&self, disk: &DiskId) -> Option<MountedVolume> {
        let DiskId::Drive(id) = disk else { return None };
        self.drives.as_ref()?.find(id)?.mounted.clone()
    }

    pub fn open_drive(&mut self, disk: &Disk) {
        self.open_folder(DiskId::Drive(disk.id.clone()), Place::Top);
    }

    /// Lists its build folders on Clean Up, unticked, for a person to look at.
    pub fn look_through(&mut self, disk: &Disk) {
        let (id, volume) = (disk.id.clone(), disk.mounted.clone());
        self.begin(Work::Read, drives::LOOKING_THROUGH, None, move |_| News::Found(engine::on_drive(&id), volume));
    }

    pub fn ask_to_forget(&mut self, disk: &Disk) {
        if self.job.is_none() {
            let (title, text) = drives::forget(&disk.name);
            let yes = Yes::Forget { id: disk.id.clone(), name: disk.name.clone() };
            self.question = Some(Question::new((title, vec![text.into()], "Forget".into()), false, yes));
        }
    }

    // MARK: Projects

    pub fn ask_to_remove_tree(&mut self, tree: Tree, repository: String) {
        if self.job.is_none() {
            let words = project_words::question(&tree);
            self.question = Some(Question::new(words, true, Yes::RemoveTree(tree, repository)));
        }
    }

    // MARK: Copies

    pub fn compare_files(&mut self) {
        let cancel = CancelFlag::new();
        let flag = cancel.clone();
        self.begin(Work::Read, copies::COMPARING, Some(cancel), move |report| {
            News::Compared(tools::find_duplicates(&flag, |at| {
                let (detail, fraction) = copies::progress(at);
                report.update(News::Progress(Progress { title: copies::COMPARING.into(), detail, fraction }));
            }))
        });
    }

    /// Looks the picked copies up as things are now, then asks.
    pub fn check_copies(&mut self) {
        let Some(copies) = self.copies.as_ref().filter(|_| self.settings_error.is_none()) else { return };
        let planned = copies.plan();
        if !planned.is_empty() {
            self.begin(Work::Read, copies::CHECKING, None, move |_| {
                let items = tools::judge_copies(&planned);
                News::Judged(planned, items)
            });
        }
    }

    fn ask_to_remove(&mut self, planned: Vec<Planned>, items: Vec<Vec<PlanItem>>) {
        // What was ticked meanwhile is for another question.
        let Some(copies) = self.copies.as_ref().filter(|copies| copies.plan() == planned) else { return };
        let (title, texts, confirm) = copies::question(copies::total(&planned));
        let yes = Yes::Remove { found: copies.report.clone(), planned: planned.into_iter().zip(items).collect() };
        self.question = Some(Question::new((title, texts, confirm), false, yes));
    }

    // MARK: Installed apps

    /// Asks what installs apps here which there are. That only reads.
    pub fn look_for_apps(&mut self) {
        if self.listing.is_none() {
            self.listing = Some(self.read(app_words::list));
        }
    }

    pub fn is_looking_for_apps(&self) -> bool {
        self.listing.is_some()
    }

    /// What installed the app with this number says what goes. The question
    /// comes after that.
    pub fn look_up_app(&mut self, at: usize) {
        let Some((listing, program)) = self.apps.clone().and_then(|l| Some((l.clone(), l.programs.get(at)?.clone())))
        else {
            return;
        };
        if self.job.is_none() {
            self.by_hand = None;
            self.begin(Work::Read, &app_words::asking(&program), None, move |_| {
                News::Previewed(Box::new(app_words::preview(&program, &listing)), listing)
            });
        }
    }

    pub fn ask_to_uninstall(&mut self, preview: Preview, listing: Arc<Listing>) {
        if preview.command.is_none() {
            self.by_hand = Some((app_words::by_hand(&preview), plain(&preview.by_hand)));
            return;
        }
        let words = (app_words::title(&preview), app_words::text(&preview), "Uninstall".into());
        let (word, items) = (preview.confirmation.clone(), app_words::goes(&preview));
        let typed = Typed { word, items, editor: TextEditor::new("") };
        let yes = Yes::Uninstall(Box::new(preview), listing);
        self.question = Some(Question { typed: Some(typed), ..Question::new(words, true, yes) });
    }

    /// Asks the tools that make them. What was ticked isn't any more: it may
    /// not be there.
    pub fn look_for_snapshots(&mut self) {
        self.snapshots = None;
        if self.surveying.is_none() {
            self.surveying = Some(self.read(snapshots::survey));
        }
    }

    pub fn ask_to_thin(&mut self) {
        let steps = self.snapshots.as_ref().map(|s| s.steps.clone()).unwrap_or_default();
        if steps.is_empty() || self.job.is_some() {
            return;
        }
        let (word, items) = (snapshot_words::word(&steps), snapshot_words::listed(&steps));
        let typed = Typed { word, items, editor: TextEditor::new("") };
        let words = snapshot_words::question(&steps);
        self.question = Some(Question { typed: Some(typed), ..Question::new(words, true, Yes::Thin(steps)) });
    }

    // MARK: Phones

    /// Asks the system which are on a cable. None is asked anything yet.
    pub fn look_for_phones(&mut self) {
        if self.phones.at_work.is_none() {
            let cable = self.phones.start();
            // No test asks the system.
            let look = move || if cfg!(test) { Ok(Vec::new()) } else { phone_words::connected(&cable) };
            self.phones.looking = Some(self.read(look));
        }
    }

    /// The page isn't open. A copy goes on, reading doesn't: nobody is there
    /// to see it.
    pub fn let_phones_go(&mut self) {
        match self.phones.at_work {
            Some(Work::Read) => self.stop(),
            None if self.phones.cable.is_some() => self.phones.let_go(),
            _ => {}
        }
    }

    /// Lists what's on the one on show.
    pub fn read_phone(&mut self) {
        let (Some(cable), Some(phone)) = (self.phones.cable.clone(), self.phones.phone()) else { return };
        if self.job.is_some() {
            return;
        }
        let (at, title, stop) = (self.phones.current, phone_words::reading(phone), CancelFlag::new());
        let (flag, name) = (stop.clone(), title.clone());
        self.phones.at_work = Some(Work::Read);
        self.begin(Work::Read, &title, Some(stop), move |report| {
            let read = phone_words::read(&cable, at, flag, |step| tell(report, &name, &step, 0));
            News::Listed(at, read.map(|(found, items)| (found, phone::Listing::new(items))))
        });
    }

    /// Copying only adds files. What deletes from the phone asks first, with
    /// everything listed and the word to type.
    pub fn ask_phone(&mut self, errand: Errand) {
        let (Some(items), Some(phone)) = (self.phones.chosen(), self.phones.phone()) else { return };
        if items.is_empty() || self.job.is_some() {
            return;
        }
        let Some(words) = errand.question(&items, phone) else { return self.run_phone(errand, items) };
        let (word, listed) = (phone_words::WORD.to_owned(), phone_words::listed(&items));
        let typed = Typed { word, items: listed, editor: TextEditor::new("") };
        self.question = Some(Question { typed: Some(typed), ..Question::new(words, true, Yes::Handle(errand, items)) });
    }

    fn run_phone(&mut self, errand: Errand, items: Vec<Item>) {
        // Without a list it was let go or looked for again since.
        let is_listed = self.phones.chosen().is_some();
        let (Some(cable), Some(phone), true) = (self.phones.cable.clone(), self.phones.phone(), is_listed) else {
            self.error = Some(phone_words::NOT_LISTED.into());
            return;
        };
        if self.job.is_some() {
            self.error = Some(phone_words::BUSY.into());
            return;
        }
        let (at, count, title, stop) = (self.phones.current, items.len(), errand.title(phone), CancelFlag::new());
        let (flag, name) = (stop.clone(), title.clone());
        self.phones.at_work = Some(Work::Change);
        self.begin(Work::Change, &title, Some(stop), move |report| {
            let done = phone_words::run(&cable, at, items, errand, flag, |step| tell(report, &name, &step, count));
            News::Handled(done.map(|mut done| {
                let left = done.left.as_mut().and_then(|left| left.as_mut().ok()).map(std::mem::take);
                (done, left.map(phone::Listing::new))
            }))
        });
    }

    // MARK: Cleaning

    pub fn change_plan(&mut self, change: impl FnOnce(&mut Plan, &[Suggestion])) {
        change(&mut self.plan, self.loaded.as_ref().map_or(&[], |l| &l.list));
    }

    pub fn ask_to_clean(&mut self) {
        self.ask(self.plan.chosen.to_vec(), self.plan.permanently);
    }

    /// This alone, whatever else is picked. Always to the Trash, unless a tool
    /// cleans it.
    pub fn ask_to_clean_one(&mut self, item: &PlanItem) {
        if cleanup::can_tick(item) {
            self.ask(vec![PlanItem { included: true, ..item.clone() }], false);
        }
    }

    pub fn ask_to_empty_trash(&mut self) {
        let bytes = self.loaded.as_ref().map_or(0, |l| l.trash);
        self.ask(vec![engine::trash_item(bytes)], false);
    }

    fn ask(&mut self, items: Vec<PlanItem>, permanently: bool) {
        if !items.is_empty() && self.job.is_none() && self.settings_error.is_none() {
            let consequences = Consequences::of(&items, permanently);
            let texts = consequences.details().into_iter().chain([consequences.undo()]).collect();
            let words = (consequences.question(), texts, consequences.confirm());
            let yes = Yes::Clean { items, permanently };
            self.question = Some(Question::new(words, consequences.is_irreversible(), yes));
        }
    }

    /// The question was answered with yes.
    pub fn confirm(&mut self) {
        let Some(question) = self.question.take_if(|question| question.is_ready()) else { return };
        if let Yes::End(group, action) = question.yes {
            self.error = None;
            self.ending = Some(self.read(move || performance::end(&group, action)));
            return;
        }
        if self.job.is_some() {
            return;
        }
        match question.yes {
            Yes::End(..) => {}
            Yes::Clean { items, permanently } => self.clean(items, permanently),
            Yes::Remove { found, planned } => {
                let items = planned.iter().flat_map(|(_, items)| items.clone()).collect();
                self.remove(items, move |cancel, done| tools::remove_duplicates(&found, &planned, cancel, done));
            }
            // No Stop: a package manager that's cut off leaves the system broken.
            Yes::Uninstall(preview, listing) => {
                self.begin(Work::Change, &app_words::uninstalling(&preview.program), None, move |_| {
                    News::Uninstalled(app_words::uninstall(&preview, &listing))
                });
            }
            Yes::Handle(errand, items) => self.run_phone(errand, items),
            Yes::Thin(steps) => {
                let cancel = CancelFlag::new();
                let flag = cancel.clone();
                self.begin(Work::Change, snapshot_words::REMOVING, Some(cancel), move |report| {
                    let say = |detail, fraction| {
                        let title = snapshot_words::REMOVING.into();
                        report.update(News::Progress(Progress { title, detail, fraction: Some(fraction) }));
                    };
                    News::Thinned(snapshot_words::remove(&steps, &flag, say))
                });
            }
            Yes::Send(packages) => {
                let cancel = CancelFlag::new();
                let flag = cancel.clone();
                self.begin(Work::Read, health_words::ASKING, Some(cancel), move |_| {
                    News::Answered(vulnerabilities::check(&packages, &flag))
                });
            }
            Yes::RemoveTree(tree, repository) => {
                self.begin(Work::Change, project_words::REMOVING, None, move |_| {
                    let result = tools::remove_worktree(&tree.tree, &repository);
                    News::TreeRemoved(result, engine::reload())
                });
            }
            Yes::Forget { id, name } => {
                let title = format!("Forgetting {name}");
                self.begin(Work::Read, &title, None, move |_| {
                    let result = engine::forget(&id);
                    News::Forgot(id, result)
                });
            }
        }
    }

    fn clean(&mut self, items: Vec<PlanItem>, permanently: bool) {
        let (list, drives) = (items.clone(), self.plan.picked_on.clone());
        self.remove(items, move |cancel, done| engine::clean(&list, drives, permanently, cancel, done));
    }

    /// Shows how far it is on Clean Up, and then what came of it.
    fn remove(
        &mut self,
        items: Vec<PlanItem>,
        task: impl FnOnce(CancelFlag, &dyn Fn(usize)) -> Result<CleanReport> + Send + 'static,
    ) {
        (self.report, self.returned) = (None, Returned::default());
        let cancel = CancelFlag::new();
        let flag = cancel.clone();
        self.begin(Work::Clean, "Cleaning", Some(cancel), move |report| {
            let result = task(flag, &|done| report.update(News::Done(done)));
            News::Cleaned(Box::new((result, engine::reload())))
        });
        if let Some(job) = &mut self.job {
            (job.items, job.progress.fraction) = (Arc::new(items), Some(0.));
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

/// How far a phone is, for the job with this title.
fn tell(report: &Reporter<News>, title: &str, step: &phone_words::Step, count: usize) {
    let (detail, fraction) = phone_words::told(step, count);
    report.update(News::Progress(Progress { title: title.to_owned(), detail, fraction }));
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

#[cfg(test)]
impl State {
    /// As if an app's uninstalling had ended like this.
    pub fn uninstalled(&mut self, result: Result<Option<(Removed, Option<PlanItem>)>>) {
        // Nothing asks the system in a test.
        self.listing = Some(self.read(|| {
            loop {
                std::thread::park();
            }
        }));
        self.finish(News::Uninstalled(result));
    }

    /// As if a copy or a deletion had ended like this.
    pub fn handled(&mut self, done: phone_words::Done, left: Option<phone::Listing>) {
        self.finish(News::Handled(Ok((done, left))));
    }

    /// As if a worktree's removal had ended like this.
    pub fn tree_removed(&mut self, result: Result<()>) {
        self.finish(News::TreeRemoved(result, Err(Error::Cancelled)));
    }

    /// As if removing snapshots had ended like this.
    pub fn thinned(&mut self, result: Result<snapshots::Removed>) {
        self.surveying = Some(self.read(|| {
            loop {
                std::thread::park();
            }
        }));
        self.finish(News::Thinned(result));
    }

    /// Something that says it's a scan, and never ends.
    pub fn scan_nothing(&mut self) {
        self.begin(Work::Scan, "Scanning", Some(CancelFlag::new()), |_| {
            loop {
                std::thread::park();
            }
        });
    }
}
