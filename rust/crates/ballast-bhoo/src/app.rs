//! The window: the sidebar, the open page, and the questions over it.

use ballast_app::cleanup::Tick;
use ballast_app::engine::DiskId;
use ballast_app::text::TO_TYPE;
use ballast_app::welcome;
use ballast_core::{dates, format, status};
use bhoo::window::FrameAction;
use bhoo::{
    Color, ControlOptions, Frame, Key, ModalLook, ModalState, PointerShape, Rect, Response, Role, TextStyle, Waker,
};

use crate::apps::Apps;
use crate::cleanup::CleanUp;
use crate::drives::Drives;
use crate::duplicates::Duplicates;
use crate::explorer::Explorer;
use crate::growth::Growth;
use crate::health::Health;
use crate::history::History;
use crate::home::Home;
use crate::media::Media;
use crate::performance::Performance;
use crate::phone::Page as PhonePage;
use crate::projects::Projects;
use crate::snapshots::Page as SnapshotsPage;
use crate::state::{PageId, Question, State, Work};
use crate::system_data::SystemData;
use crate::ui::{
    self, BOLD, Button, CONTROL, GAP, HEADING, HERO, LINE, Look, MARGIN, MEDIUM, SMALL, Scroller, Space, TALL, TEXT,
    TICK,
};

const TABS: u64 = 5000;
const SCAN: u64 = 5100;
const STOP: u64 = 5101;
const DISMISS: u64 = 5102;
const CONFIRM: u64 = 5103;
const CANCEL: u64 = 5104;
const UNDERSTOOD: u64 = 5105;
const UNDERSTOOD_LABEL: u64 = 5106;
const QUIT: u64 = 5107;
const WELCOME: u64 = 5108;
const SIDE: u64 = 5109;
const QUESTION: u64 = 5110;
const WORD: u64 = 5111;

/// A page in the sidebar.
struct Entry {
    id: PageId,
    title: &'static str,
    icon: &'static str,
    group: &'static str,
}

const PAGES: [Entry; 15] = [
    Entry { id: PageId::Home, title: "Home", icon: "house", group: "" },
    Entry { id: PageId::CleanUp, title: "Clean Up", icon: "sparkles", group: "Storage" },
    Entry { id: PageId::Explorer, title: "Explorer", icon: "folder-tree", group: "Storage" },
    Entry { id: PageId::Growth, title: "What Grew", icon: "trending-up", group: "Storage" },
    Entry { id: PageId::Duplicates, title: "Duplicates", icon: "copy-check", group: "Storage" },
    Entry { id: PageId::Apps, title: "Unused Apps", icon: "app-window", group: "Storage" },
    Entry { id: PageId::Media, title: "Media", icon: "music", group: "Storage" },
    Entry { id: PageId::SystemData, title: "System Data", icon: "layers", group: "Storage" },
    Entry { id: PageId::Snapshots, title: "Snapshots", icon: "camera", group: "Storage" },
    Entry { id: PageId::Drives, title: "Drives", icon: "hard-drive", group: "Storage" },
    Entry { id: PageId::Phone, title: "Phone", icon: "smartphone", group: "Storage" },
    Entry { id: PageId::History, title: "History", icon: "history", group: "Storage" },
    Entry { id: PageId::Projects, title: "Projects", icon: "git-branch", group: "Developer" },
    Entry { id: PageId::Performance, title: "Performance", icon: "activity", group: "This Computer" },
    Entry { id: PageId::Health, title: "Health", icon: "heart-pulse", group: "This Computer" },
];

/// Below this the sidebar is only its icons.
const NARROW: f32 = 760.;
/// In the sidebar: a page, a group's name, and what's between two groups
/// when there's no room for names.
const ROW: f32 = 30.;
const GROUP: f32 = 36.;
const IN_BETWEEN: f32 = 14.;
/// Of the list of what goes for good.
const GOES: f32 = 26.;

pub struct App {
    state: State,
    page: PageId,
    home: Home,
    cleanup: CleanUp,
    explorer: Explorer,
    growth: Growth,
    duplicates: Duplicates,
    apps: Apps,
    system_data: SystemData,
    snapshots: SnapshotsPage,
    phone: PhonePage,
    projects: Projects,
    media: Media,
    drives: Drives,
    history: History,
    performance: Performance,
    health: Health,
    modal: ModalState,
    /// How far the question's words are scrolled.
    asked: Scroller,
    /// The question was just opened, and asks for a word.
    is_word_wanted: bool,
    scroll: Scroller,
    /// How far the sidebar is scrolled, in a window too low for all of it.
    side: f32,
    /// The open page's row has to be in sight.
    is_row_wanted: bool,
    /// The keys go through the sidebar, and not only the focus.
    is_sidebar_walked: bool,
    /// The window was closed during a cleanup: it goes when that's done.
    is_closing: bool,
}

impl App {
    pub fn new(waker: Waker) -> Self {
        Self::with(State::new(waker))
    }

    fn with(state: State) -> Self {
        Self {
            state,
            page: PAGES[0].id,
            home: Home::default(),
            cleanup: CleanUp::default(),
            explorer: Explorer::default(),
            growth: Growth::default(),
            duplicates: Duplicates::default(),
            apps: Apps::default(),
            system_data: SystemData::default(),
            snapshots: SnapshotsPage::default(),
            phone: PhonePage::default(),
            projects: Projects::default(),
            media: Media::default(),
            drives: Drives::default(),
            history: History::default(),
            performance: Performance::default(),
            health: Health::default(),
            modal: ModalState::default(),
            asked: Scroller::default(),
            is_word_wanted: false,
            scroll: Scroller::default(),
            side: 0.,
            is_row_wanted: true,
            is_sidebar_walked: false,
            is_closing: false,
        }
    }

    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, window: Rect) -> FrameAction {
        if let Some(refusal) = self.state.refusal.clone() {
            return refused(frame, look, window, &refusal);
        }
        self.state.listen(frame);
        if frame.window_activated() {
            self.state.refresh_free_space();
            // One may have been connected or taken out meanwhile.
            if self.page == PageId::Drives && !self.state.is_looking_for_drives() {
                self.state.look_for_drives();
            }
            if matches!(self.page, PageId::Home | PageId::Health) {
                self.state.keep_health_fresh();
            }
        }
        if self.page != PageId::Performance {
            self.performance.rest();
        }
        if self.page != PageId::Phone {
            self.state.let_phones_go();
        }
        let mut wants_to_close = frame.close_requested() || frame.pressed_key(Key::Shortcut('q'));
        let is_free = !self.modal.is_open() && !self.is_closing;
        frame.with_enabled(is_free, |frame| {
            frame.within(window, |frame| {
                let mut space = Space(window);
                let side = space.left(if window.width < NARROW { 56. } else { 204. }, 0.);
                self.state.are_arrows_free = match frame.focused_id() {
                    None => true,
                    Some(id) => (TABS..TABS + PAGES.len() as u64).contains(&id) && !self.is_sidebar_walked,
                };
                self.sidebar(frame, look, side);
                self.keys(frame);
                self.banner(frame, look, &mut space);
                self.content(frame, look, space.0);
            });
        });
        self.ask(frame, look, window);
        if let Some(page) = self.state.go.take() {
            self.go(frame, page);
        }
        if wants_to_close && is_free {
            self.state.stop();
        }
        wants_to_close |= self.is_closing;
        // A cleanup is never cut off halfway through an item.
        if self.state.is_changing_files() {
            if wants_to_close && !self.is_closing {
                self.is_closing = true;
                frame.request_animation();
            }
            if self.is_closing {
                closing(frame, look, window);
            }
            return FrameAction::BlockClose;
        }
        if wants_to_close { FrameAction::Exit } else { FrameAction::Wait }
    }

    fn keys(&mut self, frame: &mut Frame<'_>) {
        for (key, entry) in ('1'..='9').zip(&PAGES) {
            if frame.pressed_key(Key::Shortcut(key)) {
                self.go(frame, entry.id);
            }
        }
        if frame.pressed_key(Key::Shortcut('r')) || frame.pressed_key(Key::Function(5)) {
            self.state.scan(DiskId::Startup);
            frame.request_animation();
        }
        // The open page's own search.
        if frame.pressed_key(Key::Shortcut('f')) {
            match self.page {
                PageId::Performance => self.performance.find(frame),
                PageId::Apps => self.apps.find(frame),
                _ if !self.state.has_index => {}
                PageId::CleanUp => self.cleanup.find(frame, &self.state),
                PageId::Explorer => frame.request_focus(crate::explorer::SEARCH),
                PageId::Projects => self.projects.find(frame),
                _ => {}
            }
        }
    }

    fn go(&mut self, frame: &mut Frame<'_>, page: PageId) {
        if self.page != page {
            self.go_to(page);
            frame.request_animation();
        }
    }

    fn go_to(&mut self, page: PageId) {
        (self.page, self.is_row_wanted) = (page, true);
        match page {
            PageId::Drives => self.state.look_for_drives(),
            PageId::Apps if self.state.apps.is_none() => self.state.look_for_apps(),
            PageId::Snapshots if self.state.snapshots.is_none() => self.state.look_for_snapshots(),
            PageId::Phone if self.state.phones.cable.is_none() => self.state.look_for_phones(),
            PageId::Growth => self.growth.look_again(),
            PageId::Media => self.media.look_again(),
            PageId::History => self.history.look_again(),
            PageId::Home | PageId::Health => self.state.keep_health_fresh(),
            PageId::CleanUp
            | PageId::Explorer
            | PageId::Duplicates
            | PageId::Apps
            | PageId::SystemData
            | PageId::Snapshots
            | PageId::Phone
            | PageId::Projects
            | PageId::Performance => {}
        }
    }

    fn content(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect) {
        // A cleanup can go on without an index: the Trash needs none.
        let has_own = match self.page {
            PageId::CleanUp => self.state.is_cleaning() || self.state.report.is_some(),
            PageId::Home
            | PageId::Explorer
            | PageId::Growth
            | PageId::Duplicates
            | PageId::Media
            | PageId::SystemData
            | PageId::Projects => false,
            PageId::Apps
            | PageId::Snapshots
            | PageId::Drives
            | PageId::Phone
            | PageId::History
            | PageId::Performance
            | PageId::Health => true,
        };
        if !self.state.has_index && !has_own {
            return self.welcome(frame, look, area);
        }
        match self.page {
            PageId::Home => self.home.show(frame, look, area, &mut self.state),
            PageId::CleanUp => self.cleanup.show(frame, look, area, &mut self.state),
            PageId::Explorer => self.explorer.show(frame, look, area, &mut self.state),
            PageId::Growth => self.growth.show(frame, look, area, &mut self.state),
            PageId::Duplicates => self.duplicates.show(frame, look, area, &mut self.state),
            PageId::Apps => self.apps.show(frame, look, area, &mut self.state),
            PageId::Media => self.media.show(frame, look, area, &mut self.state),
            PageId::SystemData => self.system_data.show(frame, look, area, &mut self.state),
            PageId::Snapshots => self.snapshots.show(frame, look, area, &mut self.state),
            PageId::Drives => self.drives.show(frame, look, area, &mut self.state),
            PageId::Phone => self.phone.show(frame, look, area, &mut self.state),
            PageId::History => self.history.show(frame, look, area, &mut self.state),
            PageId::Projects => self.projects.show(frame, look, area, &mut self.state),
            PageId::Performance => self.performance.show(frame, look, area, &mut self.state),
            PageId::Health => self.health.show(frame, look, area, &mut self.state),
        }
    }

    // MARK: Sidebar

    fn sidebar(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect) {
        let is_narrow = area.width < 100.;
        frame.paint_rect(area, 0., look.palette.sidebar);
        let mut space = Space(area);
        self.scan_status(frame, look, &mut space, is_narrow);
        self.walk(frame);
        let list = space.0;
        let most = (sidebar_height(is_narrow) - list.height).max(0.);
        self.side = self.side.clamp(0., most);
        if most > 0. {
            frame.scroll_viewport(SIDE, list, &mut self.side, most);
        }
        let mut names = Vec::new();
        frame.within(list, |frame| {
            let all = Rect { y: list.y - self.side, height: f32::MAX, ..list };
            let (mut space, mut group) = (Space(all).inset(8., 12.), "");
            for (i, entry) in PAGES.iter().enumerate() {
                if entry.group != group {
                    group = entry.group;
                    let line = space.top(if is_narrow { IN_BETWEEN } else { GROUP }, 0.);
                    if !is_narrow {
                        let text = Space(Rect { y: line.y + 12., height: LINE, ..line }).inset(12., 0.).0;
                        ui::text(frame, text, group, TEXT, look.palette.quiet);
                    }
                }
                let place = space.top(ROW - 1., 1.);
                names.push((self.page_row(frame, look, i, place, is_narrow), entry.title));
                if entry.id == self.page && std::mem::take(&mut self.is_row_wanted) {
                    let (over, under) = (list.y + 12. - place.y, place.y + ROW + 12. - list.y - list.height);
                    let by = if over > 0. { -over } else { under.max(0.) };
                    if by != 0. {
                        self.side = (self.side + by).clamp(0., most);
                        frame.request_animation();
                    }
                }
            }
        });
        // Out of the list, which has no room for them.
        for (response, name) in names.into_iter().filter(|_| is_narrow) {
            frame.tooltip(response.id ^ (1 << 40), response, name);
        }
    }

    /// Up and Down from the open page's row. Before the rows are drawn: the
    /// next one has to be the stop for Tab when it gets the focus.
    fn walk(&mut self, frame: &mut Frame<'_>) {
        let at = PAGES.iter().position(|entry| entry.id == self.page).unwrap_or(0);
        if !self.is_sidebar_walked || frame.focused_id() != Some(TABS + at as u64) {
            return;
        }
        let to = match () {
            () if frame.pressed_key(Key::Down) => at + 1,
            () if frame.pressed_key(Key::Up) => at.wrapping_sub(1),
            () => return,
        };
        if let Some(entry) = PAGES.get(to) {
            self.go(frame, entry.id);
            frame.request_focus(TABS + to as u64);
        }
    }

    fn page_row(&mut self, frame: &mut Frame<'_>, look: &Look, at: usize, place: Rect, is_narrow: bool) -> Response {
        let p = &look.palette;
        let (entry, id) = (&PAGES[at], TABS + at as u64);
        let is_current = entry.id == self.page;
        // One stop for Tab, and from there Up and Down.
        let options = ControlOptions { role: Role::Tab, tab_stop: is_current, ..ControlOptions::default() };
        let response = frame.control(id, place, entry.title, options);
        if response.hovered {
            frame.set_pointer_shape(PointerShape::Hand);
        }
        if is_current {
            frame.paint_rect(place, 6., p.ink());
        } else if response.hovered {
            frame.paint_rect(place, 6., p.contour);
        }
        let is_walked = frame.keyboard_focused(response);
        if is_walked {
            frame.paint_outline(place, 6., 2., p.depth[2]);
        }
        let ink = if is_current { p.on_ink } else { p.text };
        let count = if entry.id == PageId::CleanUp { self.state.plan.chosen.len() } else { 0 };
        if is_narrow {
            ui::icon(frame, entry.icon, place, 17., ink);
            if count > 0 {
                let dot = Rect { x: place.x + place.width - 15., y: place.y + 5., width: 8., height: 8. };
                frame.paint_rect(dot, 4., p.accent);
            }
        } else {
            let mut line = Space(place).inset(12., 0.);
            let left = line.left(17., GAP);
            ui::icon(frame, entry.icon, left, 17., ink);
            if count > 0 {
                let (count, style) = (count.to_string(), TextStyle { weight: 600, align: 1, ..SMALL });
                let width = frame.text_width(&count, style).ceil() + 12.;
                let badge = line.right(width, 8.);
                let badge = Rect { y: badge.y + 6., height: 17., ..badge };
                frame.paint_rect(badge, 4., p.accent);
                ui::text(frame, badge, &count, style, p.on_accent);
            }
            ui::text(frame, line.0, entry.title, MEDIUM, ink);
        }
        if response.clicked {
            self.go(frame, entry.id);
        }
        if is_current {
            self.is_sidebar_walked = is_walked;
        }
        response
    }

    /// The scan that's running, or how old the figures are and a way to renew
    /// them. Always there, whatever page is open.
    fn scan_status(&mut self, frame: &mut Frame<'_>, look: &Look, space: &mut Space, is_narrow: bool) {
        let p = &look.palette;
        let stop = Button { label: "Stop", ..Button::default() };
        let again = Button {
            label: "Scan Again",
            icon: Some("refresh-cw"),
            hint: "Measure every folder again (Ctrl+R)",
            ..Button::default()
        };
        let parts = |height: f32, space: &mut Space, frame: &mut Frame<'_>| {
            let place = space.bottom(height + GAP * 2., 0.);
            ui::hairline(frame, look, place);
            Space(place).inset(GAP, GAP)
        };
        if let Some(job) = &self.state.job {
            let can_stop = job.cancel.is_some() && !job.is_stopping();
            let detail = if matches!(job.work, Work::Scan | Work::Read) { job.progress.detail.as_str() } else { "" };
            let has_detail = !detail.is_empty() && !is_narrow;
            let title = if job.is_stopping() { "Stopping…" } else { &job.progress.title };
            let lines = [(LINE + 8., !is_narrow), (4., true), (8. + 16., has_detail), (8. + CONTROL, can_stop)];
            let height = lines.iter().filter(|(_, is_there)| *is_there).map(|(height, _)| height).sum();
            let mut inner = parts(height, space, frame);
            if !is_narrow {
                let line = inner.top(LINE, 8.);
                ui::text(frame, line, title, MEDIUM, p.text);
            }
            let bar = inner.top(4., 8.);
            ui::progress(frame, look, bar, job.progress.fraction);
            if has_detail {
                let line = inner.top(16., 8.);
                ui::text(frame, line, detail, SMALL, p.quiet);
            }
            if can_stop {
                let line = inner.top(CONTROL, 0.);
                let button = if is_narrow { Button { icon: Some("x"), is_icon_only: true, ..stop } } else { stop };
                let width = button.width(frame);
                if button.show(frame, look, STOP, Rect { width, ..line }) {
                    self.state.stop();
                    frame.request_animation();
                }
            }
            return;
        }
        if !self.state.has_index {
            return;
        }
        let (button, height) =
            if is_narrow { (Button { is_icon_only: true, ..again }, CONTROL) } else { (again, 16. + 8. + CONTROL) };
        let mut inner = parts(height, space, frame);
        if !is_narrow {
            let line = inner.top(16., 8.);
            let age = match self.state.status().and_then(|s| s.scanned_at) {
                Some(at) => format!("Scanned {}", dates::ago(at)),
                None => "Not scanned completely".into(),
            };
            ui::text(frame, line, &age, SMALL, p.quiet);
        }
        let line = inner.top(CONTROL, 0.);
        if button.show(frame, look, SCAN, line) {
            self.state.scan(DiskId::Startup);
            frame.request_animation();
        }
    }

    // MARK: Around the page

    /// What went wrong, over the page. Broken settings stay until they work.
    fn banner(&mut self, frame: &mut Frame<'_>, look: &Look, space: &mut Space) {
        let p = &look.palette;
        let text = match &self.state.settings_error {
            Some(error) => format!(
                "{error}. Nothing can be cleaned until it's fixed, because it says which folders are protected."
            ),
            None => match self.state.error.as_ref().or(self.state.notice.as_ref()) {
                Some(text) => text.clone(),
                None => return,
            },
        };
        let can_dismiss = self.state.settings_error.is_none();
        let side = if can_dismiss { CONTROL + GAP } else { 0. };
        let width = space.0.width - MARGIN * 2. - 17. - GAP - side;
        let height = (frame.paragraph_lines(&text, width, TEXT).max(1) as f32 * LINE).max(CONTROL - 8.);
        let place = space.top(height + 16. + 1., 0.);
        frame.paint_rect(place, 0., p.shoal);
        ui::hairline(frame, look, Rect { y: place.y + place.height - 1., ..place });
        let mut line = Space(Rect { height: height + 16., ..place }).inset(MARGIN, 8.);
        let left = line.left(17., GAP);
        let is_wrong = !can_dismiss || self.state.error.is_some();
        let (mark, color) = if is_wrong { ("circle-alert", p.hazard) } else { ("info", p.quiet) };
        ui::icon(frame, mark, left, 17., color);
        if can_dismiss {
            let dismiss = Button { label: "Dismiss", icon: Some("x"), is_icon_only: true, ..Button::default() };
            let right = line.right(CONTROL, GAP);
            let right = Rect { y: right.y + (right.height - CONTROL) / 2., height: CONTROL, ..right };
            if dismiss.show(frame, look, DISMISS, right) {
                (self.state.error, self.state.notice) = (None, None);
                frame.request_animation();
            }
        }
        let lines = line.0;
        let words = frame.paragraph_lines(&text, lines.width, TEXT).max(1) as f32 * LINE;
        let lines = Rect { y: lines.y + (lines.height - words) / 2., height: words, ..lines };
        frame.paragraph(lines, &text, p.text, TEXT, LINE);
    }

    /// Before the first scan there's nothing to show.
    fn welcome(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect) {
        let p = &look.palette;
        let (state, mut is_clicked) = (&self.state, false);
        self.scroll.show(frame, WELCOME, area, state.are_arrows_free, |frame, mut space| {
            let middle = TextStyle { align: 1, ..TEXT };
            space = Space(ui::centered(space.0, space.0.width.min(480.)));
            space.top(8., 0.);
            if let Some(capacity) = status::capacity() {
                let line = space.top(76., 0.);
                let figure = TextStyle { size: 72., align: 1, ..HERO };
                ui::text(frame, line, &format::bytes(capacity.free), figure, p.text);
                let line = space.top(LINE, 24.);
                ui::text(frame, line, &format!("free of {}", format::bytes(capacity.total)), middle, p.quiet);
            }
            let title = if state.job.is_some() { welcome::SCANNING } else { welcome::TITLE };
            let line = space.top(32., 8.);
            ui::text(frame, line, title, TextStyle { size: 24., align: 1, ..BOLD }, p.text);
            space.paragraph(frame, welcome::NOTE, middle, p.quiet, 24.);
            if let Some(job) = &state.job {
                let bar = space.top(4., GAP);
                let bar = ui::centered(bar, bar.width.min(360.));
                ui::progress(frame, look, bar, job.progress.fraction);
                let text = match &job.progress {
                    _ if job.is_stopping() => "Stopping…",
                    progress if progress.detail.is_empty() => &progress.title,
                    progress => &progress.detail,
                };
                let line = space.top(LINE, 24.);
                ui::text(frame, line, text, middle, p.quiet);
            } else {
                let start = Button { label: "Scan This Disk", is_primary: true, ..Button::default() };
                let (line, width) = (space.top(CONTROL, 24.), start.width(frame));
                is_clicked = start.show(frame, look, SCAN, ui::centered(line, width));
            }
            for (name, title, text) in welcome::facts() {
                let mut line = space;
                let left = Rect { height: LINE, ..line.left(18., GAP) };
                ui::icon(frame, name, left, 18., p.depth[3]);
                let first = line.top(LINE, 0.);
                ui::text(frame, first, title, MEDIUM, p.text);
                line.paragraph(frame, &text, TEXT, p.quiet, 16.);
                space.top(line.0.y - space.0.y, 0.);
            }
            space
        });
        if is_clicked {
            self.state.scan(DiskId::Startup);
            frame.request_animation();
        }
    }

    // MARK: Questions

    fn ask(&mut self, frame: &mut Frame<'_>, look: &Look, window: Rect) {
        let p = &look.palette;
        let Some(question) = &mut self.state.question else {
            self.modal.close();
            frame.modal(&mut self.modal, "", modal_look(look, [0., 0.]), |_| {});
            return;
        };
        if !self.modal.is_open() {
            frame.open_modal(&mut self.modal);
            self.asked.rewind();
            self.is_word_wanted = question.typed.is_some();
            return;
        }
        let is_ready = question.is_ready();
        let Question { title, texts, confirm, is_irreversible, is_understood, typed, .. } = question;
        let has_box = *is_irreversible && typed.is_none();
        let confirm = Button {
            label: confirm,
            is_primary: !*is_irreversible,
            is_destructive: *is_irreversible,
            is_disabled: !is_ready,
            ..Button::default()
        };
        let cancel = Button { label: "Cancel", ..Button::default() };
        const PADDING: f32 = 20.;
        let width = (window.width - 48.).min(if typed.is_some() { 560. } else { 460. });
        let inner = width - PADDING * 2.;
        let height_of = |text: &str, style, line| frame.paragraph_lines(text, inner, style).max(1) as f32 * line;
        let (yes, no) = (confirm.width(frame), cancel.width(frame));
        // Long words on the button go under each other in a narrow window.
        let is_stacked = yes + no + 8. > inner;
        let buttons = if is_stacked { CONTROL * 2. + 8. } else { CONTROL };
        // What to type stays in sight, unless it's the names of many packages.
        let word = typed.as_ref().map_or(0., |typed| LINE + height_of(&typed.word, BOLD, LINE) + GAP);
        let is_word_long = word > LINE * 4.;
        let below = if has_box { TICK + GAP } else { 0. }
            + if typed.is_some() { CONTROL + GAP } else { 0. }
            + if is_word_long { 0. } else { word }
            + 8.
            + buttons;
        let words = texts.iter().map(|text| height_of(text, TEXT, LINE) + GAP).sum::<f32>()
            + height_of(title, HEADING, TALL)
            + GAP
            + if is_word_long { word } else { 0. };
        let count = typed.as_ref().map_or(0, |typed| typed.items.len()) as f32;
        let listed = if count > 0. { (count * GOES + 2.).min(GOES * 9.5) + GAP } else { 0. };
        // In a small window the words scroll, and the answer stays in sight.
        let most = window.height - 24. - PADDING * 2. - below;
        let above = (words + listed).min(most.max(LINE * 3.));
        let height = PADDING * 2. + above + below;

        let (mut answer, mut is_flipped, mut is_typing) = (None, false, false);
        let (asked, is_word_wanted) = (&mut self.asked, &mut self.is_word_wanted);
        let left = frame.modal(&mut self.modal, title, modal_look(look, [width, height]), |frame| {
            let mut space = Space(middle_of(window, width, height)).inset(PADDING, PADDING);
            // The scrollbar goes beside the words.
            let area = space.top(above, 0.);
            let area = Rect { width: inner + PADDING - 4., ..area };
            asked.roll(frame, QUESTION, area, (0., false), |frame, mut space| {
                space.0.width = inner;
                space.paragraph(frame, title, HEADING, p.text, GAP);
                for text in texts.iter() {
                    space.paragraph(frame, text, TEXT, p.quiet, GAP);
                }
                if let Some(typed) = typed.as_ref() {
                    if is_word_long {
                        to_type(frame, look, &mut space, &typed.word);
                    }
                    goes(frame, look, &mut space, area, &typed.items);
                }
                space
            });
            if let Some(typed) = typed.as_mut() {
                if !is_word_long {
                    to_type(frame, look, &mut space, &typed.word);
                }
                let place = space.top(CONTROL, GAP);
                if std::mem::take(is_word_wanted) {
                    frame.request_focus(WORD);
                }
                let label = format!("{TO_TYPE}{}", typed.word);
                is_typing = ui::text_field(frame, look, WORD, place, (&label, "Type it here"), &mut typed.editor);
            }
            if has_box {
                const LABEL: &str = "I understand this can't be undone";
                let mut line = Space(space.top(TICK, GAP));
                let tick = if *is_understood { Tick::On } else { Tick::Off };
                let square = line.left(TICK, 4.);
                is_flipped = ui::tick_box(frame, look, UNDERSTOOD, square, LABEL, tick, true);
                let options = ControlOptions { tab_stop: false, ..ControlOptions::default() };
                let label = Rect { width: frame.text_width(LABEL, TEXT) + 4., ..line.0 };
                let response = frame.control(UNDERSTOOD_LABEL, label, LABEL, options);
                if response.hovered {
                    frame.set_pointer_shape(PointerShape::Hand);
                }
                is_flipped |= response.clicked;
                ui::text(frame, line.0, LABEL, TEXT, p.text);
            }
            space.top(8., 0.);
            let (first, second) = if is_stacked {
                (space.top(CONTROL, 8.), space.top(CONTROL, 0.))
            } else {
                let mut line = Space(space.top(CONTROL, 0.));
                let second = line.right(yes, 8.);
                (line.right(no, 0.), second)
            };
            if cancel.show(frame, look, CANCEL, first) {
                answer = Some(false);
            }
            if confirm.show(frame, look, CONFIRM, second) {
                answer = Some(true);
            }
        });
        *is_understood ^= is_flipped;
        if is_flipped || is_typing {
            frame.request_animation();
        }
        match answer {
            Some(true) => self.state.confirm(),
            Some(false) => self.state.question = None,
            None if left => self.state.question = None,
            None => return,
        }
        self.modal.close();
        frame.request_animation();
    }
}

/// What to type for a yes. It can be the names of many packages.
fn to_type(frame: &mut Frame<'_>, look: &Look, space: &mut Space, word: &str) {
    let line = space.top(LINE, 0.);
    ui::text(frame, line, TO_TYPE.trim_end(), TEXT, look.palette.text);
    space.paragraph(frame, word, BOLD, look.palette.text, GAP);
}

/// Everything that goes for good, however many there are.
fn goes(frame: &mut Frame<'_>, look: &Look, space: &mut Space, area: Rect, items: &[[String; 2]]) {
    let p = &look.palette;
    let place = space.top(items.len() as f32 * GOES + 2., GAP);
    frame.paint_outline(place, 6., 1., p.contour);
    let mut rows = Space(place).inset(GAP, 1.);
    for [name, facts] in items {
        let row = rows.top(GOES, 0.);
        if ui::is_seen(row, area) {
            let mut row = Space(row);
            let width = (frame.text_width(facts, SMALL).ceil() + 1.).min(row.0.width * 0.6);
            let right = row.right(width, GAP);
            ui::text(frame, right, facts, SMALL, p.quiet);
            ui::text(frame, row.0, name, SMALL, p.text);
        }
    }
}

/// Of all the pages' rows, with what's over and under them.
fn sidebar_height(is_narrow: bool) -> f32 {
    let groups = PAGES.windows(2).filter(|pair| pair[0].group != pair[1].group).count() as f32;
    PAGES.len() as f32 * ROW + groups * if is_narrow { IN_BETWEEN } else { GROUP } + 24.
}

fn modal_look(look: &Look, size: [f32; 2]) -> ModalLook {
    let p = &look.palette;
    let scrim = Color(0, 0, 0, if p.is_dark { 140 } else { 90 });
    ModalLook { size, radius: 12., background: p.shoal, border: p.contour, scrim }
}

fn middle_of(window: Rect, width: f32, height: f32) -> Rect {
    Rect {
        x: (window.x + (window.width - width) / 2.).round(),
        y: (window.y + (window.height - height) / 2.).round(),
        width,
        height,
    }
}

/// What closing during a cleanup waits for.
fn closing(frame: &mut Frame<'_>, look: &Look, window: Rect) {
    const TEXTS: &str = "Finishing what's under way, then closing…";
    let p = &look.palette;
    frame.paint_rect(window, 0., Color(0, 0, 0, 128));
    let place = middle_of(window, frame.text_width(TEXTS, TEXT).ceil() + 44., LINE + 40.);
    frame.paint_rect(place, 12., p.shoal);
    ui::text(frame, place, TEXTS, TextStyle { align: 1, ..TEXT }, p.text);
}

fn refused(frame: &mut Frame<'_>, look: &Look, window: Rect, refusal: &str) -> FrameAction {
    let quit = Button { label: "Quit", is_primary: true, ..Button::default() };
    let mut is_clicked = frame.pressed_key(Key::Shortcut('q'));
    frame.within(window, |frame| {
        let room = Space(window).inset(MARGIN, 0.).0;
        let under = ui::empty(frame, look, room, "lock", "Not this account's files", refusal);
        let width = quit.width(frame);
        is_clicked |= quit.show(frame, look, QUIT, ui::centered(Rect { height: CONTROL, ..under }, width));
    });
    if is_clicked { FrameAction::Exit } else { FrameAction::Wait }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::duplicates::Copies;
    use crate::history::tests::{past, still};
    use crate::{
        apps, duplicates, explorer, growth, health, media, performance, phone, projects, snapshots, system_data,
    };
    use ballast_app::cleanup::Filter;
    use ballast_app::engine::{CleanReport, Drives, Loaded, Place, PutBack};
    use ballast_app::findings;
    use ballast_app::palette::Palette;
    use ballast_app::text::TRASH;
    use ballast_core::artifacts::ArtifactKind;
    use ballast_core::catalog::{Category, CleanAction, Found, Target};
    use ballast_core::cleaner::{Outcome, PlanItem};
    use ballast_core::findings::{Action, Inputs, Pile};
    use ballast_core::history::TrashMove;
    use ballast_core::programs::Removed;
    use ballast_core::reclaim::Reclaim;
    use ballast_core::safety::Safety;
    use ballast_core::status::{Kind, Segment, Status};
    use ballast_core::suggestions::Suggestion;
    use ballast_core::system::System;
    use ballast_core::volumes::{self, Disk, MountedVolume, UnsupportedVolume};
    use bhoo::{DrawCommand, Input, KeyInput, Ui};

    const GB: i64 = 1_000_000_000;

    fn suggestion(path: &str, category: Category, bytes: i64, safety: Safety) -> Suggestion {
        let action = CleanAction::Remove;
        let item = PlanItem {
            name: ballast_core::paths::name(path).into(),
            path: path.into(),
            bytes,
            reclaim: Reclaim::exactly(bytes),
            action: action.clone(),
            is_directory: true,
            safety,
            included: false,
        };
        let mut found = Found::new(Target::new(path, path, category, Some(action)), bytes);
        found.kind = path.ends_with("node_modules").then_some(ArtifactKind::NodeModules);
        Suggestion { found, item }
    }

    fn loaded() -> Loaded {
        let safe = || Safety::safe("Comes back the next time an app needs it");
        let list = vec![
            suggestion("/h/.cache/pip", Category::Caches, 3_000_000, safe()),
            suggestion("/h/.cache/yarn", Category::Caches, 2_000_000, Safety::blocked("Protected in Settings")),
            suggestion("/h/a/node_modules", Category::Artifacts, 9_000_000, safe()),
            suggestion("/h/b/node_modules", Category::Artifacts, 5_000_000, safe()),
            suggestion("/h/old", Category::Stale, 1_000_000, Safety::caution("Not opened for a year")),
        ];
        let status = Status {
            date: 0,
            volume_name: "Disk".into(),
            total_bytes: 100,
            free_bytes: 50,
            segments: Vec::new(),
            safe_to_clean: 0,
            safe_to_clean_up_to: None,
            freed_last_week: 0,
            scanned_at: Some(0),
        };
        Loaded { status, list, trash: 0, inputs: Inputs::new(System::Linux), locked: 0 }
    }

    /// The app in a window that isn't there.
    struct Window {
        ui: Ui,
        app: App,
        size: (f32, f32),
        time: f64,
        action: FrameAction,
    }

    impl Window {
        fn new(size: (f32, f32)) -> Self {
            let mut state = State::empty(Waker::new(|| {}));
            state.take(loaded());
            Self::with(state, size)
        }

        fn with(mut state: State, size: (f32, f32)) -> Self {
            // No test asks the system.
            state.health = Some(health::tests::report(0));
            state.apps = Some(Arc::new(apps::tests::listing(40)));
            state.snapshots = Some(snapshots::tests::found(40));
            let app = App {
                page: PageId::CleanUp,
                health: health::tests::still(),
                projects: projects::tests::still(),
                ..App::with(state)
            };
            // Nobody looks, so nothing is measured.
            let mut ui = Ui::default();
            ui.window_in_front = false;
            let mut window = Self { ui, app, size, time: 1., action: FrameAction::Wait };
            window.rest();
            window
        }

        fn draw(&mut self, input: Input) -> Vec<DrawCommand> {
            self.time += 0.05;
            let window = Rect { x: 0., y: 0., width: self.size.0, height: self.size.1 };
            let look = Look { palette: Palette::new(false, ui::color) };
            let (app, action) = (&mut self.app, &mut self.action);
            let input = Input { time: self.time, ..input };
            self.ui.frame(input, window, 0., |frame| *action = app.show(frame, &look, window)).to_vec()
        }

        fn rest(&mut self) {
            for _ in 0..12 {
                self.draw(Input::default());
            }
        }

        fn press(&mut self, key: Key) {
            let key = Some(KeyInput { key, pressed: true, repeat: false, shift: false });
            self.draw(Input { key, ..Input::default() });
            let key = key.map(|key| KeyInput { pressed: false, ..key });
            self.draw(Input { key, ..Input::default() });
            self.draw(Input::default());
        }

        fn find(&self, name: &str) -> Option<Rect> {
            self.ui.semantics().iter().find(|node| node.label.as_ref() == name).map(|node| node.bounds)
        }

        fn click_at(&mut self, x: f32, y: f32) {
            let pointer = Some([x, y]);
            self.draw(Input { pointer, ..Input::default() });
            self.draw(Input { pointer, pressed: true, ..Input::default() });
            self.draw(Input { pointer, released: true, ..Input::default() });
            self.draw(Input { pointer, ..Input::default() });
        }

        fn click(&mut self, name: &str) {
            let b = self.find(name).unwrap_or_else(|| panic!("{name} isn't there"));
            self.click_at(b.x + b.width / 2., b.y + b.height / 2.);
        }

        fn chosen(&self) -> Vec<&str> {
            self.app.state.plan.chosen.iter().map(|item| item.path.as_str()).collect()
        }
    }

    #[test]
    fn everything_stays_inside_windows_of_any_size() {
        for size in [(1080., 760.), (900., 600.), (700., 560.), (480., 420.), (2000., 1400.)] {
            let mut window = Window::new(size);
            window.click("Tick All Safe");
            let row = window.ui.semantics().iter().find(|node| node.label.contains("pip,")).map(|node| node.bounds);
            assert!(row.is_some() || size.1 < 760., "{size:?}");
            for entry in &PAGES {
                window.app.go_to(entry.id);
                window.rest();
                match entry.id {
                    PageId::Growth => window.app.growth = growth::tests::still(),
                    PageId::Media => window.app.media = media::tests::still(),
                    PageId::SystemData => window.app.system_data = system_data::tests::still(),
                    PageId::Duplicates => window.app.state.copies = Some(Copies::new(duplicates::tests::found(40))),
                    PageId::Drives => window.app.state.drives = Some(other_drives()),
                    PageId::Phone => window.app.state.phones = phone::tests::still(),
                    PageId::History => {
                        window.app.history = still(vec![past("a", 300, (300, 2)), past("b", 1, (1, 1))]);
                        window.rest();
                        window.click("Show Items");
                    }
                    PageId::Performance => window.app.performance = performance::tests::still(),
                    _ => {}
                }
                window.rest();
                for node in window.ui.semantics() {
                    let b = node.bounds;
                    let is_inside = b.x >= 0. && b.x + b.width <= size.0 + 0.1;
                    assert!(is_inside, "{} is at {b:?} in {size:?}", node.label);
                }
            }
            window.press(Key::Shortcut('2'));
            window.click("Delete Now");
            window.click("Clean…");
            window.rest();
            let yes = window.find("Delete Permanently").unwrap_or_else(|| panic!("no question in {size:?}"));
            assert!(yes.y + yes.height <= size.1 && yes.x + yes.width <= size.0, "{yes:?} in {size:?}");
        }
    }

    #[test]
    fn what_is_ticked_is_what_is_asked_about() {
        let mut window = Window::new((1080., 760.));
        window.click("Tick All Safe");
        assert_eq!(window.chosen(), ["/h/a/node_modules", "/h/b/node_modules", "/h/.cache/pip"]);
        window.click("All Node modules");
        assert_eq!(window.chosen(), ["/h/.cache/pip"]);
        // What's protected has no box.
        assert!(window.find("yarn, Protected").is_none() && window.find("old, Check first").is_some());

        window.click("Clean…");
        window.rest();
        let question = window.app.state.question.as_ref().unwrap();
        assert!(question.is_ready() && question.title.contains("1 item"));
        // No key goes past it.
        window.press(Key::Shortcut('3'));
        assert!(window.app.page == PageId::CleanUp && window.app.state.question.is_some());
        // A click beside it is a no, and does nothing else.
        window.click("Untick All");
        window.rest();
        assert!(window.app.state.question.is_none() && window.chosen().len() == 1);
        window.click("Clean…");
        window.rest();
        window.press(Key::Escape);
        window.rest();
        assert!(window.app.state.question.is_none() && window.app.state.job.is_none());
    }

    #[test]
    fn deleting_for_good_needs_a_tick_first() {
        let mut window = Window::new((1080., 760.));
        window.click("Tick All Safe");
        window.click("Delete Now");
        window.click("Clean…");
        window.rest();
        window.click("Delete Permanently");
        assert!(window.app.state.question.is_some() && window.app.state.job.is_none());
        window.click("I understand this can't be undone");
        assert!(window.app.state.question.as_ref().unwrap().is_ready());
        window.click("Cancel");
        window.rest();
        assert!(window.app.state.question.is_none() && window.app.state.job.is_none());
        // Asked anew the next time.
        window.click("Clean…");
        window.rest();
        assert!(!window.app.state.question.as_ref().unwrap().is_ready());
    }

    #[test]
    fn the_keys_go_through_the_list() {
        let mut window = Window::new((1080., 760.));
        // By size: the build folders' category comes where the catalog has it.
        window.press(Key::Down);
        window.press(Key::Space);
        let first = window.chosen().len();
        assert!(first > 0, "Space ticks");
        window.press(Key::Space);
        assert!(window.chosen().is_empty());
        for _ in 0..5 {
            window.press(Key::Down);
        }
        window.press(Key::Home);
        let is_open = |window: &Window| !window.app.state.view.open.is_empty();
        for _ in 0..5 {
            window.press(Key::Right);
            if is_open(&window) {
                break;
            }
            window.press(Key::Down);
        }
        assert!(is_open(&window), "Right opens what's folded");
        // From inside, Left goes to the fold, and then closes it.
        window.press(Key::Down);
        window.press(Key::Left);
        assert!(is_open(&window));
        window.press(Key::Left);
        assert!(!is_open(&window));
    }

    #[test]
    fn a_thing_opens_in_the_explorer_and_comes_back_on_the_list() {
        let mut window = Window::new((1080., 760.));
        window.click("Show in Explorer");
        assert_eq!(window.app.page, PageId::Explorer);
        window.app.state.explore = Some(Place::Top);
        window.press(Key::Shortcut('2'));
        assert!(window.app.state.explore.is_some(), "kept until the Explorer shows it");

        // By hand, something that isn't listed.
        let item = suggestion("/h/films", Category::Stale, 7_000_000, Safety::caution("Yours")).item;
        window.app.state.change_plan(|plan, list| plan.pick(item, None, list));
        window.rest();
        assert_eq!(window.chosen(), ["/h/films"]);
        window.click("All of these");
        assert!(window.chosen().is_empty());
        window.click("Take Off the List");
        assert!(window.app.state.plan.picked.is_empty() && window.find("All of these").is_none());
    }

    #[test]
    fn searching_narrows_the_list_and_escape_brings_it_back() {
        let mut window = Window::new((1080., 760.));
        window.press(Key::Shortcut('f'));
        window.press(Key::Character('o'));
        window.press(Key::Character('l'));
        window.press(Key::Character('d'));
        assert_eq!(window.app.state.view.query, "old");
        assert!(window.find("old, Check first").is_some() && window.find("All Node modules").is_none());
        window.press(Key::Escape);
        assert!(window.app.state.view.query.is_empty() && window.find("All Node modules").is_some());
        window.click("Ready 3");
        assert!(window.find("old, Check first").is_none());
    }

    /// Home with a disk to draw and so many things to do, where nothing was
    /// put off.
    fn home(size: (f32, f32)) -> Window {
        let mut window = Window::new(size);
        let mut loaded = loaded();
        let kinds = [(Kind::YourFiles, 300), (Kind::System, 90), (Kind::Applications, 60), (Kind::Caches, 40)];
        loaded.status.segments = kinds.map(|(kind, size)| Segment { kind, bytes: size * GB }).to_vec();
        (loaded.status.total_bytes, loaded.status.free_bytes) = (500 * GB, 10 * GB);
        (loaded.trash, loaded.inputs.trash) = (30 * GB, 30 * GB);
        (loaded.inputs.ready, loaded.inputs.ready_count) = (Reclaim::exactly(40 * GB), 12);
        loaded.inputs.quit_first = Reclaim::exactly(4 * GB);
        loaded.inputs.apps_to_quit = vec!["Firefox".into()];
        loaded.inputs.installers = Pile { count: 4, bytes: 6 * GB };
        window.app.state.take(loaded);
        window.app.page = PageId::Home;
        window.rest();
        window
    }

    #[test]
    fn home_fits_and_every_finding_has_its_button() {
        for size in [(1080., 1000.), (900., 600.), (700., 560.), (480., 420.)] {
            let window = home(size);
            let found = &window.app.state.findings;
            assert!(found.len() >= 3 && window.app.state.put_off == 0, "{found:?}");
            for finding in found {
                let button = window.find(&findings::button(&finding.action).unwrap()).unwrap();
                assert!(button.x >= 0. && button.x + button.width <= size.0, "{button:?} in {size:?}");
            }
            for node in window.ui.semantics() {
                let b = node.bounds;
                assert!(b.x >= 0. && b.x + b.width <= size.0 + 0.1, "{} is at {b:?} in {size:?}", node.label);
            }
            let has_block = window.ui.semantics().iter().any(|node| node.label.ends_with("free"));
            assert_eq!(has_block, size.0 > 860., "{size:?}");
        }
    }

    #[test]
    fn a_part_of_the_disk_stands_out_on_both_sides_and_opens() {
        let mut window = home((1080., 1000.));
        let quads = |commands: &[DrawCommand]| {
            let quad = |c: &DrawCommand| match c {
                DrawCommand::Quad { points, .. } => Some(*points),
                _ => None,
            };
            commands.iter().filter_map(quad).collect::<Vec<_>>()
        };
        let rest = quads(&window.draw(Input::default()));
        assert!(rest.len() > 12, "a deck, and a block for every part");
        // From the list beside it.
        let row = window.find("Your files, 270 GB").unwrap();
        let pointer = Some([row.x + 40., row.y + 10.]);
        (0..3).for_each(|_| drop(window.draw(Input { pointer, ..Input::default() })));
        let lifted = quads(&window.draw(Input { pointer, ..Input::default() }));
        assert!(lifted.len() == rest.len() && lifted != rest);
        // And from the block itself: its top is the last thing drawn of it.
        let disk = window.ui.semantics().iter().find(|node| node.label.ends_with("free")).unwrap().bounds;
        let top = rest.last().unwrap();
        let middle = |axis: usize| top.iter().map(|point| point[axis]).sum::<f32>() / 4.;
        let (x, y) = (middle(0), middle(1));
        assert!(x > disk.x && x < disk.x + disk.width && y > disk.y && y < disk.y + disk.height);
        window.click_at(x, y);
        window.rest();
        assert_ne!(window.app.page, PageId::Home);

        window.app.page = PageId::Home;
        window.rest();
        window.click("Caches, 40 GB");
        assert!(window.app.page == PageId::CleanUp && window.app.state.view.filter == Filter::Ready);
    }

    #[test]
    fn what_to_do_leads_to_where_it_is_done() {
        let mut window = home((1080., 1000.));
        window.click("Review and Clean");
        assert!(window.app.page == PageId::CleanUp && window.chosen().len() == 3, "{:?}", window.chosen());
        assert_eq!(window.app.state.view.filter, Filter::Ready);

        // What was being looked for, and the last result, are out of the way.
        window.press(Key::Shortcut('f'));
        window.press(Key::Character('x'));
        window.app.page = PageId::Home;
        window.app.state.report = Some(CleanReport { outcomes: Vec::new(), record: None, problem: None, freed: 0 });
        window.app.state.act(&Action::ReviewWaiting);
        window.rest();
        assert!(window.app.page == PageId::CleanUp && window.app.state.report.is_none());
        assert!(window.app.state.view.query.is_empty() && window.app.state.view.filter == Filter::QuitFirst);

        window.app.page = PageId::Home;
        window.rest();
        window.click(&findings::button(&Action::EmptyTrash).unwrap());
        window.rest();
        assert!(window.app.state.question.is_some() && window.app.state.job.is_none());
        window.press(Key::Escape);
        window.rest();
        window.app.state.act(&Action::LargestFiles);
        assert!(window.app.state.show_large_files && window.app.state.go == Some(PageId::Explorer));
    }

    #[test]
    fn home_says_so_when_there_is_nothing_to_do() {
        let mut window = Window::new((1080., 760.));
        let mut loaded = loaded();
        (loaded.status.total_bytes, loaded.status.free_bytes) = (500 * GB, 300 * GB);
        window.app.state.take(loaded);
        window.press(Key::Shortcut('1'));
        assert!(window.app.page == PageId::Home && window.app.state.findings.is_empty());
        let commands = window.draw(Input::default());
        let says = |text: &str| {
            commands.iter().any(|c| matches!(c, DrawCommand::Text { text: shown, .. } if shown.as_ref() == text))
        };
        assert!(says("Nothing to do") && says("300 GB"));
    }

    /// A new one, one with an index, a read-only one, one that's away, and a
    /// network folder.
    fn other_drives() -> Drives {
        let volume = |id: &str, is_read_only| MountedVolume {
            id: id.into(),
            name: format!("Drive {id}"),
            path: format!("/m/{id}"),
            format: "exFAT".into(),
            is_read_only,
            is_journaled: false,
            is_removable: true,
            total: 100 * GB,
            free: 25 * GB,
            device: 1,
        };
        let mut disks = volumes::disks(vec![volume("a", false), volume("b", false), volume("c", true)], Vec::new());
        disks[1].scanned_at = Some(0);
        disks[2].scanned_at = Some(0);
        disks.push(Disk { id: "d".into(), name: "Drive d".into(), mounted: None, free: None, ..disks[1].clone() });
        let (name, path) = ("Shared".to_owned(), "/m/a folder on another computer".to_owned());
        Drives {
            disks,
            unsupported: vec![UnsupportedVolume { name, path, reason: "Network drives aren't read".into() }],
        }
    }

    fn on_drives(size: (f32, f32)) -> Window {
        let mut window = Window::new(size);
        window.app.state.drives = Some(other_drives());
        window.app.page = PageId::Drives;
        window.rest();
        window
    }

    #[test]
    fn each_drive_offers_what_can_be_done_with_it() {
        for size in [(1080., 1000.), (700., 1400.), (480., 1600.)] {
            let window = on_drives(size);
            let count = |name: &str| {
                let nodes = window.ui.semantics().iter().filter(|node| node.label.as_ref() == name);
                let (on, off): (Vec<_>, Vec<_>) = nodes.partition(|node| node.enabled);
                (on.len(), off.len())
            };
            assert_eq!(count("Scan"), (1, 0), "{size:?}");
            assert_eq!(count("Scan Again"), (3, 1), "the one that's away can't be, in {size:?}");
            assert_eq!(count("Explore"), (3, 0));
            assert_eq!(count("Forget…"), (3, 0));
            assert_eq!(count("Clean…"), (1, 2), "not the read-only one, and not the one that's away");
            for node in window.ui.semantics() {
                let b = node.bounds;
                assert!(b.x >= 0. && b.x + b.width <= size.0 + 0.1, "{} is at {b:?} in {size:?}", node.label);
            }
        }
    }

    #[test]
    fn a_drive_is_forgotten_only_after_a_yes() {
        let mut window = on_drives((1080., 1000.));
        window.click("Forget…");
        window.rest();
        assert_eq!(window.app.state.question.as_ref().unwrap().title, "Forget Drive b?");
        window.press(Key::Escape);
        window.rest();
        assert!(window.app.state.question.is_none() && window.app.state.job.is_none());
    }

    #[test]
    fn the_explorer_goes_to_a_drive_and_back() {
        let mut window = on_drives((1080., 1000.));
        window.app.explorer = explorer::tests::still();
        window.click("Explore");
        assert_eq!((window.app.page, &window.app.state.disk), (PageId::Explorer, &DiskId::Drive("b".into())));
        window.app.explorer = explorer::tests::on_drive("b");
        window.app.state.explore = None;
        window.rest();
        window.click(&ballast_core::platform::volume_name());
        assert!(window.app.state.disk == DiskId::Startup && window.app.page == PageId::Explorer);

        // From a drive, a thing on the list still opens where it is.
        window.app.state.disk = DiskId::Drive("b".into());
        window.app.state.show_in_explorer("/h/a/node_modules".into());
        assert_eq!(window.app.state.disk, DiskId::Startup);
    }

    fn on_growth(size: (f32, f32)) -> Window {
        let mut window = Window::new(size);
        window.app.growth = growth::tests::still();
        window.app.page = PageId::Growth;
        window.rest();
        window
    }

    #[test]
    fn a_folder_that_grew_can_be_looked_at_and_added() {
        for size in [(1080., 1000.), (700., 1000.), (480., 1000.)] {
            let mut window = on_growth(size);
            // Only what may go, and is still there, can be added.
            let adds = window.ui.semantics().iter().filter(|node| node.label.as_ref() == "Add to Clean Up").count();
            assert_eq!(adds, 1, "{size:?}");
            window.click("Add to Clean Up");
            assert_eq!(window.chosen(), ["/h/code"]);
            window.click("Remove from Clean Up");
            assert!(window.chosen().is_empty() && window.app.state.plan.picked.is_empty());

            window.app.explorer = explorer::tests::still();
            window.click(&format!("code grew by 4 GB, {}", ballast_app::text::path("/h/code")));
            assert_eq!(window.app.page, PageId::Explorer);
        }
    }

    fn on_media(size: (f32, f32), media: Media) -> Window {
        let mut window = Window::new(size);
        window.app.media = media;
        window.app.page = PageId::Media;
        window.rest();
        window
    }

    #[test]
    fn what_media_apps_keep_is_cleaned_one_at_a_time() {
        for size in [(1080., 760.), (700., 760.), (480., 760.)] {
            let mut window = on_media(size, media::tests::still());
            assert!(says(&mut window, "2 GB") && says(&mut window, "2 GB more is listed on its own."));
            // One can't be cleaned here at all, one not while its app is open.
            let cleans: Vec<_> =
                window.ui.semantics().iter().filter(|node| node.label.as_ref() == "Clean…").map(|n| n.bounds).collect();
            assert_eq!(cleans.len(), 2, "{size:?}");
            window.click_at(cleans[1].x + 5., cleans[1].y + 5.);
            assert!(window.app.state.question.is_none());
            window.click_at(cleans[0].x + 5., cleans[0].y + 5.);
            let question = window.app.state.question.as_ref().unwrap();
            assert!(!question.is_irreversible && window.app.state.plan.chosen.is_empty(), "to the Trash, and alone");
            window.press(Key::Escape);
            window.rest();
            assert!(window.app.state.question.is_none() && window.app.state.job.is_none());

            window.app.explorer = explorer::tests::still();
            window.click("Show in Explorer");
            assert_eq!(window.app.page, PageId::Explorer);
        }
    }

    #[test]
    fn with_nothing_big_the_page_says_which_apps_it_knows() {
        for size in [(1080., 760.), (480., 420.)] {
            let mut window = on_media(size, media::tests::empty());
            assert!(says(&mut window, "Nothing big here") && window.find("Clean…").is_none());
        }
    }

    fn on_snapshots(size: (f32, f32), count: usize) -> Window {
        let mut window = Window::new(size);
        window.app.state.snapshots = Some(snapshots::tests::found(count));
        window.app.go_to(PageId::Snapshots);
        window.rest();
        window
    }

    fn thinning(window: &Window) -> Vec<String> {
        let steps = &window.app.state.snapshots.as_ref().unwrap().steps;
        steps.iter().flat_map(|step| &step.snapshots).map(|snapshot| snapshot.id.clone()).collect()
    }

    fn snapshot_boxes(window: &Window) -> Vec<Rect> {
        let is_one = |label: &str| label.starts_with("/: before update");
        window.ui.semantics().iter().filter(|node| is_one(&node.label)).map(|node| node.bounds).collect()
    }

    #[test]
    fn snapshots_are_ticked_in_whole_pairs_and_the_newest_stays() {
        for size in [(1080., 900.), (700., 900.), (480., 900.)] {
            let mut window = on_snapshots(size, 5);
            assert!(says(&mut window, "5 snapshots") && says(&mut window, "at least 3 GB"), "{size:?}");
            assert!(says(&mut window, "Nothing ticked") && says(&mut window, "sudo zfs list -t snapshot"));
            let boxes = snapshot_boxes(&window);
            assert_eq!(boxes.len(), 4, "the newest has none: {size:?}");
            window.click_at(boxes[1].x + 14., boxes[1].y + 14.);
            assert_eq!(thinning(&window), ["snapper:root:1", "snapper:root:2"]);
            window.click("Untick All");
            assert!(thinning(&window).is_empty());
            // Each click takes one step more, and never what stays.
            for count in [1, 3, 4, 4] {
                window.click("Tick the Oldest");
                assert_eq!(thinning(&window).len(), count);
            }
        }
    }

    #[test]
    fn snapshots_go_only_when_the_words_are_typed() {
        let mut window = on_snapshots((1080., 900.), 5);
        window.click("Tick the Oldest");
        snapshots::tests::for_an_administrator(window.app.state.snapshots.as_mut().unwrap());
        window.rest();
        window.click("Remove…");
        window.rest();
        assert!(says(&mut window, "Remove 1 snapshot?") && says(&mut window, "gone for good"));
        assert!(!window.app.state.question.as_ref().unwrap().is_ready());
        window.click("Cancel");
        window.rest();
        assert!(window.app.state.question.is_none() && window.app.state.job.is_none());

        // Who may not remove them gets the command, and no button.
        snapshots::tests::for_anyone_else(window.app.state.snapshots.as_mut().unwrap());
        window.rest();
        assert!(window.find("Remove…").is_none() && says(&mut window, "snapshots remove snapper:root:0"));
    }

    #[test]
    fn the_keys_go_through_the_snapshots() {
        let mut window = on_snapshots((1080., 600.), 300);
        for key in [Key::Down, Key::Space, Key::Down, Key::Space] {
            window.press(key);
        }
        assert_eq!(thinning(&window).len(), 3);
        window.press(Key::End);
        window.press(Key::Space);
        assert_eq!(thinning(&window).len(), 3, "the newest stays");
        assert!(says(&mut window, "Stays.") && !says(&mut window, "All snapshots of"));
        window.press(Key::Home);
        window.rest();
        assert!(says(&mut window, "All snapshots of"), "what's above the first one shows again");
    }

    #[test]
    fn without_snapshots_it_says_what_was_looked_for() {
        for size in [(1080., 760.), (480., 420.)] {
            let mut window = on_snapshots(size, 0);
            // Nothing to tick, but something that couldn't be looked at.
            assert!(says(&mut window, "zfs-auto-snapshot: Only an"), "{size:?}");
            assert!(window.find("Remove…").is_none() && window.find("Tick the Oldest").is_none());
            window.app.state.snapshots = Some(snapshots::tests::none());
            window.rest();
            assert!(says(&mut window, "There are no snapshots") && window.find("Tick the Oldest").is_none());
        }
    }

    #[test]
    fn after_removing_snapshots_the_tools_are_asked_again() {
        let mut window = on_snapshots((1080., 760.), 5);
        let removed = |problem: Option<&str>| ballast_core::snapshots::Removed {
            gone: vec!["snapper:root:0".into()],
            left: Vec::new(),
            problem: problem.map(str::to_owned),
            freed: 0,
        };
        window.app.state.thinned(Ok(removed(None)));
        window.rest();
        assert!(window.app.state.notice.as_ref().unwrap().starts_with("Removed 1 snapshot"));
        assert!(window.app.state.snapshots.is_none() && says(&mut window, ballast_app::snapshots::LOOKING));
        window.app.state.thinned(Ok(removed(Some("It's in use."))));
        assert!(window.app.state.error.as_ref().unwrap().ends_with("It's in use."));
    }

    fn on_phone(size: (f32, f32), phones: phone::Phones) -> Window {
        let mut window = Window::new(size);
        window.app.state.phones = phones;
        window.app.go_to(PageId::Phone);
        window.rest();
        window
    }

    fn ticked_photos(window: &Window) -> Vec<String> {
        window.app.state.phones.chosen().unwrap().into_iter().map(|item| item.name).collect()
    }

    #[test]
    fn nothing_on_a_phone_is_ticked_by_itself() {
        for size in [(1080., 760.), (700., 760.), (480., 760.)] {
            let mut window = on_phone(size, phone::tests::still());
            assert!(says(&mut window, "Nothing ticked") && says(&mut window, "Large videos, 2"), "{size:?}");
            assert!(ticked_photos(&window).is_empty() && !says(&mut window, "film 0"));
            window.click("List them");
            assert!(says(&mut window, "film 0") && window.find("Close").is_some(), "{size:?}");
            window.click("film 1.mp4");
            assert_eq!(ticked_photos(&window), ["film 1.mp4"]);
            window.click("Screenshots");
            assert!(says(&mut window, "2 items"), "{size:?}");
            // Without a folder nothing can be copied.
            window.click("Copy");
            assert!(window.app.state.job.is_none() && window.app.state.error.is_none());
            window.click("Screenshots");
            window.click("Large videos");
            assert_eq!(ticked_photos(&window).len(), 2, "the rest of it joins");
            window.click("Large videos");
            assert!(ticked_photos(&window).is_empty());
        }
    }

    #[test]
    fn the_keys_go_through_the_photos() {
        let mut window = on_phone((1080., 560.), phone::tests::still());
        for key in [Key::Down, Key::Down, Key::Down, Key::Right, Key::Down, Key::Space] {
            window.press(key);
        }
        assert_eq!(ticked_photos(&window), ["IMG_00000.jpg"]);
        window.press(Key::End);
        window.press(Key::Space);
        assert!(says(&mut window, "IMG_00199") && ticked_photos(&window).len() == 2);
        // From inside a group, it closes around it.
        window.press(Key::Left);
        window.rest();
        assert!(!says(&mut window, "IMG_00199") && says(&mut window, "Other photos and videos, 200"));
        window.press(Key::Space);
        assert_eq!(ticked_photos(&window).len(), 200);
    }

    #[test]
    fn photos_go_only_when_the_word_is_typed() {
        for size in [(1080., 760.), (480., 760.)] {
            let mut window = on_phone(size, phone::tests::still());
            window.click("Large videos");
            window.click("Delete…");
            window.rest();
            assert!(says(&mut window, "Pixel?") && says(&mut window, "film 0.mp4"), "{size:?}");
            "delet".chars().for_each(|c| window.press(Key::Character(c)));
            window.click("Delete from Phone");
            assert!(window.app.state.question.is_some() && window.app.state.job.is_none());
            window.press(Key::Character('e'));
            window.click("Delete from Phone");
            assert!(window.app.state.question.is_none());
            // This one was never on a cable, so that's as far as it gets.
            while window.app.state.job.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                window.draw(Input::default());
            }
            assert!(window.app.state.error.as_ref().unwrap().contains("isn't connected any more"));
            assert_eq!(ticked_photos(&window).len(), 2, "nothing changed");
        }
    }

    #[test]
    fn a_yes_about_another_list_does_nothing() {
        let mut window = on_phone((1080., 760.), phone::tests::still());
        window.click("Screenshots");
        phone::tests::copy_to(&mut window.app.state.phones, "~/Pictures");
        window.rest();
        window.click("Copy, Then Delete…");
        window.rest();
        assert!(says(&mut window, "then delete"));
        window.app.state.phones.show(None);
        window.rest();
        "delete".chars().for_each(|c| window.press(Key::Character(c)));
        window.click("Copy and Delete");
        assert_eq!(window.app.state.error.as_deref(), Some(ballast_app::phone::NOT_LISTED));
        assert!(window.app.state.job.is_none());
    }

    #[test]
    fn a_phone_that_keeps_its_photos_says_why() {
        for size in [(1080., 760.), (700., 760.), (480., 760.)] {
            let mut window = on_phone(size, phone::tests::still());
            window.click("Somebody's iPhone");
            assert!(window.app.state.phones.chosen().is_none(), "the other one's photos aren't on it");
            assert!(window.find("List Photos and Videos").is_some() && window.find("Delete…").is_none());
            window.app.state.phones.show(Some(phone::Listing::new(phone::tests::items(3))));
            window.rest();
            assert!(says(&mut window, "can hand over"), "{size:?}");
            assert!(window.find("Delete…").is_none() && window.find("Copy, Then Delete…").is_none());
            assert!(window.find("Copy").is_some(), "{size:?}");
        }
    }

    #[test]
    fn a_phone_is_let_go_when_its_page_is_left() {
        let mut window = on_phone((1080., 760.), phone::tests::still());
        window.app.go_to(PageId::Health);
        window.rest();
        let phones = &window.app.state.phones;
        assert!(phones.cable.is_none() && phones.found.is_none() && phones.chosen().is_none());

        // A copy goes on, and then it's let go.
        window.app.state.phones = phone::tests::still();
        window.app.go_to(PageId::Phone);
        window.app.state.scan_nothing();
        window.app.state.phones.at_work = Some(Work::Change);
        window.rest();
        assert!(window.find("Look Again").is_some() && window.find("Large videos").is_none());
        window.app.go_to(PageId::Health);
        window.rest();
        let is_stopped = |window: &Window| window.app.state.job.as_ref().is_some_and(|job| job.is_stopping());
        assert!(window.app.state.phones.cable.is_some() && !is_stopped(&window));
        // Nobody would see what's read.
        window.app.state.phones.at_work = Some(Work::Read);
        window.rest();
        assert!(window.app.state.phones.cable.is_some() && is_stopped(&window));
    }

    #[test]
    fn after_a_deletion_the_list_is_what_is_left() {
        let done = |left| ballast_app::phone::Done {
            outcome: ballast_core::phone::Outcome { deleted: 2, freed: 1_800_000_000, ..Default::default() },
            was_stopped: false,
            left,
        };
        let mut window = on_phone((1080., 760.), phone::tests::still());
        window.click("Large videos");
        window.app.state.handled(done(None), None);
        assert_eq!(ticked_photos(&window).len(), 2, "only copied: it's all still there");
        let left = phone::Listing::new(phone::tests::items(7));
        window.app.state.handled(done(Some(Ok(Vec::new()))), Some(left));
        window.rest();
        assert!(says(&mut window, "Deleted 2 items") && says(&mut window, "Other photos and videos, 7"));
        assert!(ticked_photos(&window).is_empty());
        // It has to be read again.
        window.app.state.handled(done(Some(Err(ballast_core::Error::other("It's locked.")))), None);
        window.rest();
        assert!(window.app.state.phones.chosen().is_none() && window.find("List Photos and Videos").is_some());
    }

    #[test]
    fn without_a_phone_it_says_how_to_connect_one() {
        for size in [(1080., 760.), (480., 760.)] {
            let mut window = on_phone(size, phone::tests::found(Vec::new()));
            assert!(says(&mut window, "No phone is connected"), "{size:?}");
            window.app.state.look_for_phones();
            window.app.state.phones.looking = None;
            window.rest();
            assert!(says(&mut window, "Looking for a phone…"));
            window.app.state.phones.found = Some(Err("It didn't answer.".into()));
            window.rest();
            assert!(says(&mut window, "It didn't answer.") && !says(&mut window, "No phone is connected"));
            window.app.state.phones = phone::tests::still();
            window.app.state.phones.show(Some(phone::Listing::new(Vec::new())));
            window.rest();
            assert!(says(&mut window, ballast_app::phone::EMPTY) && window.find("Copy").is_none());
        }
    }

    fn on_projects(size: (f32, f32), projects: Projects) -> Window {
        let mut window = Window::new(size);
        window.app.projects = projects;
        window.app.go_to(PageId::Projects);
        window.rest();
        window
    }

    #[test]
    fn projects_are_sorted_and_found() {
        for size in [(1080., 760.), (700., 760.), (480., 760.)] {
            let mut window = on_projects(size, projects::tests::of(0));
            let top = |window: &Window, name: &str| {
                let is_it = |node: &&bhoo::SemanticNode| node.label.as_ref() == name;
                window.ui.semantics().iter().filter(is_it).map(|node| node.bounds.y).collect::<Vec<_>>()
            };
            assert!(says(&mut window, "1 build folder · changed") && says(&mut window, "900 MB"), "{size:?}");
            assert!(says(&mut window, "last change not known"));
            assert_eq!((top(&window, "Show in Explorer").len(), top(&window, "Clean…").len()), (3, 2), "{size:?}");
            window.click("Longest Unused");
            let clean = top(&window, "Clean…");
            assert!(clean[0] > top(&window, "Show in Explorer")[0], "the one without builds is first: {size:?}");
            window.press(Key::Shortcut('f'));
            "shop".chars().for_each(|c| window.press(Key::Character(c)));
            window.rest();
            assert_eq!(top(&window, "Show in Explorer").len(), 1);
            window.press(Key::Character('x'));
            window.rest();
            assert!(says(&mut window, "No project matches"));
            window.press(Key::Escape);
            window.rest();
            assert_eq!(top(&window, "Show in Explorer").len(), 3);
        }
    }

    #[test]
    fn a_project_leads_to_its_builds_and_its_folder() {
        let mut window = on_projects((1080., 760.), projects::tests::of(0));
        window.click("Clean…");
        window.rest();
        assert_eq!((window.app.page, window.app.state.view.query.as_str()), (PageId::CleanUp, "/h/work/shop/"));
        window.app.go_to(PageId::Projects);
        window.app.explorer = explorer::tests::still();
        window.rest();
        window.click("Show in Explorer");
        assert_eq!(window.app.page, PageId::Explorer);

        // And with the keys.
        window.app.go_to(PageId::Projects);
        window.app.state.view = ballast_app::cleanup::View::default();
        window.rest();
        for key in [Key::Down, Key::Down, Key::Character('c')] {
            window.press(key);
        }
        assert!(window.app.page == PageId::CleanUp && window.app.state.view.query.contains("a-name-that-is-longer"));
    }

    #[test]
    fn a_worktree_goes_only_after_a_yes() {
        for size in [(1080., 900.), (700., 900.), (480., 900.)] {
            let mut window = on_projects(size, projects::tests::of(0));
            let unpushed = "3 commits aren't on any remote.";
            let trees = vec![
                projects::tests::tree("fix", None, Some(unpushed)),
                projects::tests::tree("draft", Some("It has changes that aren't committed."), None),
            ];
            projects::tests::answer(&mut window.app.projects, Ok(trees));
            window.rest();
            assert!(says(&mut window, "Nothing in it would be lost") && says(&mut window, "3 commits"), "{size:?}");
            let buttons: Vec<Rect> =
                window.ui.semantics().iter().filter(|n| n.label.as_ref() == "Remove…").map(|n| n.bounds).collect();
            assert_eq!(buttons.len(), 2, "{size:?}");
            // This one would lose something.
            window.click_at(buttons[1].x + 20., buttons[1].y + 15.);
            assert!(window.app.state.question.is_none(), "{size:?}");
            window.click_at(buttons[0].x + 20., buttons[0].y + 15.);
            window.rest();
            assert!(says(&mut window, "Remove the worktree fix?") && says(&mut window, unpushed), "{size:?}");
            assert!(!window.app.state.question.as_ref().unwrap().is_ready());
            window.click("Remove Worktree");
            assert!(window.app.state.job.is_none());
            window.click("Cancel");
            window.rest();
            assert!(window.app.state.question.is_none());
            // It closes again.
            window.click("2 worktrees");
            window.rest();
            assert!(window.find("Remove…").is_none() && window.find("2 worktrees").is_some());
        }
    }

    #[test]
    fn the_keys_reach_the_worktrees() {
        let mut window = on_projects((1080., 900.), projects::tests::of(0));
        let trees = ["fix", "draft"].map(|name| projects::tests::tree(name, None, None)).to_vec();
        projects::tests::answer(&mut window.app.projects, Ok(trees));
        window.rest();
        for key in [Key::Down, Key::Down, Key::Down, Key::Enter] {
            window.press(key);
        }
        window.rest();
        assert!(says(&mut window, "Remove the worktree draft?"));
        window.press(Key::Escape);
        window.rest();
        // From inside it, the list closes around its project.
        window.press(Key::Left);
        window.rest();
        assert!(window.find("Remove…").is_none());
        window.press(Key::Character('c'));
        window.rest();
        assert_eq!(window.app.state.view.query, "/h/work/shop/");
    }

    #[test]
    fn after_a_removal_git_is_asked_again() {
        let mut window = on_projects((1080., 900.), projects::tests::of(0));
        projects::tests::answer(&mut window.app.projects, Ok(vec![projects::tests::tree("fix", None, None)]));
        window.rest();
        window.click("Remove…");
        window.rest();
        window.click("Cancel");
        window.rest();
        window.app.state.tree_removed(Err(ballast_core::Error::other("It changed since.")));
        window.draw(Input::default());
        assert_eq!(window.app.state.error.as_deref(), Some("It changed since."));
        assert!(projects::tests::is_asking_git(&window.app.projects));
        let index = window.app.state.index;
        projects::tests::is_from(&mut window.app.projects, index);
        projects::tests::answer(&mut window.app.projects, Err(ballast_core::Error::other("Git isn't installed.")));
        window.rest();
        assert!(says(&mut window, "Git isn't installed.") && window.find("Remove…").is_none());
    }

    #[test]
    fn without_projects_it_says_what_would_be_listed() {
        for size in [(1080., 760.), (480., 420.)] {
            let mut window = on_projects(size, projects::tests::none());
            assert!(says(&mut window, "No projects found"), "{size:?}");
        }
    }

    fn on_system_data(size: (f32, f32)) -> Window {
        let mut window = Window::new(size);
        window.app.system_data = system_data::tests::still();
        window.app.go_to(PageId::SystemData);
        window.rest();
        window
    }

    #[test]
    fn system_data_says_what_it_is_made_of() {
        for size in [(1080., 760.), (700., 760.), (480., 760.)] {
            let mut window = on_system_data(size);
            assert!(says(&mut window, "System Data, 60 GB") && says(&mut window, "15 GB"));
            assert!(says(&mut window, "sudo journalctl") && says(&mut window, "Not measured"));
            // Only what is a folder can be looked into.
            let count = window.ui.semantics().iter().filter(|n| n.label.as_ref() == "Show in Explorer").count();
            assert_eq!(count, 2, "{size:?}");
            if size.0 > 1000. && !cfg!(windows) {
                assert!(says(&mut window, "2 files, process 7"));
            }
            window.app.explorer = explorer::tests::still();
            window.click("Show in Explorer");
            assert_eq!(window.app.page, PageId::Explorer);
        }
    }

    #[test]
    fn system_data_is_added_up_only_when_asked() {
        let mut window = on_system_data((1080., 760.));
        window.app.go_to(PageId::Health);
        window.rest();
        window.app.go_to(PageId::SystemData);
        window.rest();
        assert!(!system_data::tests::is_reading(&window.app.system_data), "opening it again isn't asking");
        // There's nothing an administrator could add, or there is.
        const MEASURE: &str = "Measure Locked Folders…";
        for (size, locked) in [((1080., 760.), 0), ((1080., 760.), 3), ((480., 760.), 3)] {
            let mut window = on_system_data(size);
            window.app.state.take(Loaded { locked, ..loaded() });
            window.rest();
            assert_eq!(window.find(MEASURE).is_some(), locked > 0 && !cfg!(windows), "{size:?} {locked}");
        }
    }

    #[test]
    fn pointing_at_the_chart_says_what_was_free() {
        let mut window = on_growth((1080., 1000.));
        let chart = window.ui.semantics().iter().find(|node| node.label.starts_with("Free space over time:"));
        let b = chart.map(|node| node.bounds).unwrap();
        let says = |commands: &[DrawCommand], what: &str| {
            commands.iter().any(|command| matches!(command, DrawCommand::Text { text, .. } if text.contains(what)))
        };
        let pointer = Some([b.x + b.width - 1., b.y + 20.]);
        window.draw(Input { pointer, ..Input::default() });
        assert!(says(&window.draw(Input { pointer, ..Input::default() }), "3 GB free · 2 GB freed"));
        let pointer = Some([b.x + 10., b.y - 30.]);
        window.draw(Input { pointer, ..Input::default() });
        assert!(says(&window.draw(Input { pointer, ..Input::default() }), "freed with Ballast"));
    }

    #[test]
    fn what_grew_on_home_leads_to_its_page() {
        let mut window = home((1080., 1000.));
        window.app.growth = growth::tests::still();
        window.app.state.act(&Action::Growth);
        window.rest();
        assert_eq!(window.app.page, PageId::Growth);
    }

    #[test]
    fn a_report_shows_until_it_is_closed() {
        let mut state = State::empty(Waker::new(|| {}));
        state.take(loaded());
        let outcomes = state
            .list()
            .iter()
            .map(|s| Outcome {
                item: s.item.clone(),
                error: s.item.path.ends_with("old").then(|| "It's in use".into()),
                note: Some("One file stayed".into()),
                moves: Vec::new(),
            })
            .collect();
        state.report = Some(CleanReport { outcomes, record: None, problem: None, freed: 5_000_000 });
        for size in [(1080., 760.), (480., 420.)] {
            let mut window = Window::with(State::empty(Waker::new(|| {})), size);
            window.app.state.report = state.report.clone();
            window.app.state.take(loaded());
            window.rest();
            assert!(window.find("Clean…").is_none());
            // At the end of a page that can be longer than the window.
            for _ in 0..4 {
                window.press(Key::PageDown);
            }
            window.click("Done");
            window.rest();
            assert!(window.app.state.report.is_none() && window.find("Clean…").is_some(), "{size:?}");
        }
    }

    #[test]
    fn the_history_lists_cleanups_and_what_was_in_them() {
        let mut window = Window::new((1080., 760.));
        window.app.go_to(PageId::History);
        window.app.history = still(vec![past("a", 3, (3, 2)), past("b", 1, (1, 0)), past("c", 2, (2, 1))]);
        window.rest();
        let count = |window: &Window, name: &str| {
            window.ui.semantics().iter().filter(|node| node.label.as_ref() == name && node.enabled).count()
        };
        // One thing needs no list, and what's gone from the Trash no Put Back.
        assert_eq!((count(&window, "Show Items"), count(&window, "Put Back")), (2, 2));
        window.click("Show Items");
        assert_eq!((count(&window, "Show Items"), count(&window, "Hide Items")), (1, 1));
        window.click("Hide Items");
        assert_eq!(count(&window, "Hide Items"), 0);
    }

    #[test]
    fn the_history_needs_no_scan_and_is_read_when_it_is_opened() {
        let mut window = Window::with(State::empty(Waker::new(|| {})), (1080., 760.));
        window.app.history = still(vec![past("a", 1, (1, 1))]);
        window.app.page = PageId::History;
        window.rest();
        assert!(window.find("Scan This Disk").is_none() && window.find("Put Back").is_some());
        assert!(window.app.history.is_up_to_date(&window.app.state));
        // Whatever ended may have changed what's in the Trash.
        window.app.state.ended += 1;
        assert!(!window.app.history.is_up_to_date(&window.app.state));
        window.app.state.ended -= 1;
        window.press(Key::Shortcut('2'));
        window.app.go_to(PageId::History);
        assert!(!window.app.history.is_up_to_date(&window.app.state));
    }

    #[test]
    fn putting_another_cleanup_back_leaves_this_result_as_it_is() {
        let mut window = Window::new((1080., 760.));
        let outcomes = vec![Outcome {
            item: window.app.state.list()[0].item.clone(),
            error: None,
            note: None,
            moves: vec![TrashMove::new("/a", "/trash/a")],
        }];
        window.app.state.report = Some(CleanReport { outcomes, record: Some("a".into()), problem: None, freed: 0 });
        let back = |id: &str| PutBack { id: id.into(), restored: 1, problems: Vec::new() };
        window.app.state.returned.add(back("b"));
        window.rest();
        assert!(window.find("Put Back").is_some(), "only the other one was put back");
        window.app.state.returned.add(back("a"));
        window.rest();
        assert!(window.find("Put Back").is_none());
        window.click("History");
        assert_eq!(window.app.page, PageId::History);
    }

    #[test]
    fn before_the_first_scan_it_says_what_it_does() {
        for size in [(1080., 760.), (480., 420.)] {
            let window = Window::with(State::empty(Waker::new(|| {})), size);
            assert!(window.find("Scan This Disk").is_some() && window.find("Scan Again").is_none());
        }
    }

    #[test]
    fn broken_settings_stop_cleaning_and_say_why() {
        let mut window = Window::new((1080., 760.));
        window.app.state.settings_error = Some("The settings can't be read".into());
        window.click("Tick All Safe");
        window.click("Clean…");
        window.rest();
        assert!(window.app.state.question.is_none() && window.find("Dismiss").is_none());
    }

    #[test]
    fn closing_exits_and_a_window_at_rest_asks_for_no_frames() {
        let mut window = Window::new((1080., 760.));
        for entry in &PAGES {
            window.app.go_to(entry.id);
            // These look on threads of their own, and wait no longer.
            window.app.explorer = explorer::tests::still();
            window.app.history = still(vec![past("a", 3, (3, 2))]);
            window.app.state.explore = None;
            window.app.state.drives = Some(other_drives());
            window.app.state.copies = Some(Copies::new(duplicates::tests::found(40)));
            for _ in 0..60 {
                window.draw(Input::default());
            }
            assert!(!window.ui.needs_redraw() && window.ui.next_wakeup().is_none(), "{}", entry.title);
        }
        assert!(matches!(window.action, FrameAction::Wait));
        window.press(Key::Tab);
        let key = Some(KeyInput { key: Key::Shortcut('q'), pressed: true, repeat: false, shift: false });
        window.draw(Input { key, ..Input::default() });
        assert!(matches!(window.action, FrameAction::Exit));
    }

    #[test]
    fn the_sidebar_is_one_stop_with_the_pages_up_and_down() {
        let mut window = Window::new((1080., 760.));
        window.app.explorer = explorer::tests::still();
        window.app.growth = growth::tests::still();
        window.app.page = PageId::Home;
        window.press(Key::Tab);
        assert!(window.ui.focused().is_some_and(|id| id >= TABS));
        // The scan button is drawn first; the pages are the next stop.
        window.press(Key::Tab);
        assert_eq!(window.ui.focused(), Some(TABS));
        let here = |window: &Window| (window.app.page, window.ui.focused());
        let last = PAGES.len() as u64 - 1;
        for (at, entry) in PAGES.iter().enumerate().skip(1) {
            window.press(Key::Down);
            assert_eq!(here(&window), (entry.id, Some(TABS + at as u64)));
        }
        window.press(Key::Down);
        assert_eq!(here(&window), (PageId::Health, Some(TABS + last)), "and no further");
        (0..=last).for_each(|_| window.press(Key::Up));
        assert_eq!(here(&window), (PageId::Home, Some(TABS)));
    }

    /// Work that goes on for as long as the window is there.
    fn endless() -> Window {
        let mut window = Window::new((1080., 420.));
        window.app.state.drives = Some(other_drives());
        window.app.state.scan_nothing();
        window.app.page = PageId::Home;
        window.app.is_row_wanted = true;
        window.rest();
        window
    }

    #[test]
    fn the_open_page_is_in_sight_in_a_low_window() {
        let mut window = endless();
        // Over the button are the work's name, its bar, and the edge.
        let limit = window.find("Stop").unwrap().y - 60.;
        let row = |window: &Window, name| {
            window.find(name).filter(|row| row.height >= ROW - 1. && row.y + row.height <= limit)
        };
        assert!(row(&window, "Home").is_some() && row(&window, "Health").is_none(), "there isn't room for all");
        window.app.go_to(PageId::Health);
        window.rest();
        assert!(row(&window, "Health").is_some(), "{:?}", window.find("Health"));
        window.press(Key::Shortcut('1'));
        window.rest();
        assert!(row(&window, "Home").is_some());
    }

    fn on_apps(size: (f32, f32)) -> Window {
        let mut window = Window::new(size);
        window.app.go_to(PageId::Apps);
        window.rest();
        window
    }

    fn type_in(window: &mut Window, text: &str) {
        for c in text.chars() {
            window.press(if c == ' ' { Key::Space } else { Key::Character(c) });
        }
        window.rest();
    }

    /// Asks about the first app in the list, which takes so many others along.
    fn ask_about_the_first(window: &mut Window, also: usize, can_ask: bool) {
        let listing = window.app.state.apps.clone().unwrap();
        let preview = apps::tests::preview(&listing.programs[0], also, can_ask);
        window.app.state.ask_to_uninstall(preview, listing);
        window.rest();
    }

    #[test]
    fn apps_show_with_when_they_were_opened_and_why_they_stay() {
        for size in [(1080., 760.), (480., 900.)] {
            let mut window = on_apps(size);
            assert!(says(&mut window, "Old Editor") && says(&mut window, "Last seen open 1 year ago"));
            assert!(says(&mut window, "1 more app: nothing records") && !says(&mut window, "Browser"));
            window.click("All 43");
            window.rest();
            assert!(says(&mut window, "Browser is open."));
            // That row's button does nothing.
            let button = window.find("Uninstall…").unwrap();
            window.click_at(button.x + 5., button.y + 5.);
            assert!(window.app.state.job.is_none());
            window.press(Key::Shortcut('f'));
            type_in(&mut window, "files");
            assert!(says(&mut window, "The desktop needs this one") && !says(&mut window, "Browser"));
            type_in(&mut window, "zzz");
            assert!(says(&mut window, "No app matches."));
            window.press(Key::Escape);
            window.rest();
            assert!(says(&mut window, "Browser"));
        }
    }

    #[test]
    fn an_app_goes_only_after_its_name_was_typed() {
        let mut window = on_apps((1080., 760.));
        ask_about_the_first(&mut window, 2, true);
        assert!(says(&mut window, "Uninstall Old Editor (300 MB)?") && says(&mut window, "plugin-1"));
        window.click("Uninstall");
        assert!(window.app.state.question.is_some(), "nothing was typed");
        // The field has the keys from the start.
        type_in(&mut window, "old editor plugin-0");
        assert!(!window.app.state.question.as_ref().unwrap().is_ready());
        type_in(&mut window, " plugin-1");
        assert!(window.app.state.question.as_ref().unwrap().is_ready());
        window.press(Key::Escape);
        window.rest();
        assert!(window.app.state.question.is_none() && window.app.state.job.is_none());
        // Another question starts with an empty field.
        ask_about_the_first(&mut window, 0, true);
        assert!(!window.app.state.question.as_ref().unwrap().is_ready());
    }

    #[test]
    fn the_answer_stays_in_sight_however_much_goes() {
        for (size, also) in [((480., 420.), 0), ((480., 420.), 60), ((1080., 760.), 60), ((700., 500.), 3)] {
            let mut window = on_apps(size);
            ask_about_the_first(&mut window, also, true);
            for name in ["Cancel", "Uninstall"] {
                let b = window.find(name).unwrap_or_else(|| panic!("{name} in {size:?}"));
                assert!(b.y > 0. && b.y + b.height <= size.1 - 12., "{name} {b:?} in {size:?} with {also}");
            }
            assert!(says(&mut window, "To do it, type") || also > 9);
        }
    }

    #[test]
    fn without_a_way_to_ask_for_the_password_there_is_the_command() {
        for size in [(1080., 760.), (480., 420.)] {
            let mut window = on_apps(size);
            ask_about_the_first(&mut window, 0, false);
            assert!(window.app.state.question.is_none());
            assert!(says(&mut window, "sudo apt-get remove old editor") && window.find("Copy the Command").is_some());
        }
    }

    #[test]
    fn what_an_app_leaves_behind_is_a_question_of_its_own() {
        let removed = |is_gone| Removed { is_gone, message: "Old Editor is uninstalled.".into() };
        let mut window = on_apps((1080., 760.));
        let data = suggestion("/h/.var/app/old", Category::AppData, 5_000_000, Safety::caution("Its settings.")).item;
        window.app.state.uninstalled(Ok(Some((removed(true), Some(data)))));
        window.rest();
        let question = window.app.state.question.as_ref().unwrap();
        assert!(!question.is_irreversible && question.typed.is_none(), "it goes to the Trash");
        assert!(says(&mut window, "Old Editor is uninstalled."));
        window.press(Key::Escape);

        window.app.state.uninstalled(Ok(None));
        window.rest();
        assert!(says(&mut window, "the administrator's password wasn't given") && window.app.state.error.is_none());
        window.app.state.uninstalled(Ok(Some((removed(false), None))));
        assert!(window.app.state.error.is_some() && window.app.state.question.is_none());
    }

    #[test]
    fn what_is_told_goes_with_the_next_thing_that_starts() {
        let mut window = on_apps((1080., 760.));
        window.app.state.notice = Some("Old Editor is uninstalled.".into());
        assert!(says(&mut window, "Old Editor is uninstalled."));
        window.click("Dismiss");
        window.rest();
        assert!(!says(&mut window, "Old Editor is uninstalled."));
        window.app.state.notice = Some("Again.".into());
        window.app.state.scan_nothing();
        assert!(window.app.state.notice.is_none());
    }

    fn on_duplicates(size: (f32, f32)) -> Window {
        let mut window = Window::new(size);
        window.app.state.copies = Some(Copies::new(duplicates::tests::found(3)));
        window.app.page = PageId::Duplicates;
        window.rest();
        window
    }

    fn going(window: &Window) -> Vec<String> {
        let plan = window.app.state.copies.as_ref().unwrap().plan();
        plan.into_iter().flat_map(|planned| planned.remove).map(|(path, _)| path).collect()
    }

    #[test]
    fn a_copy_goes_only_when_it_is_ticked_and_another_stays() {
        for size in [(1080., 1200.), (480., 1600.)] {
            let mut window = on_duplicates(size);
            assert!(says(&mut window, "3 sets of copies, 10 MB to gain") && says(&mut window, "Nothing ticked"));
            // The one that stays has no box, and neither has what's in the Trash.
            assert!(window.find("Remove /h/0/a/film.mov").is_none());
            assert!(window.find("Remove /h/0/.Trash/film.mov").is_none());
            window.click("Tick All Other Copies");
            window.rest();
            // In the last group a person has to say which stays.
            assert_eq!(going(&window).len(), 2);
            assert!(says(&mut window, "2 copies, 10 MB") && says(&mut window, "Pick the one that stays"));
            window.click("Untick All");
            window.click("All other copies of film.mov");
            window.rest();
            assert_eq!(going(&window).len(), 1);
            // Keeping the one that was to go takes it off.
            window.click("Keep This One");
            window.rest();
            assert!(going(&window).is_empty());
            assert!(window.find("Remove /h/0/a/film.mov").is_some());
        }
    }

    #[test]
    fn the_keyboard_does_the_same_with_the_copies() {
        let mut window = on_duplicates((1080., 900.));
        // The first group, the copy that stays, and another.
        for _ in 0..3 {
            window.press(Key::Down);
        }
        window.press(Key::Space);
        assert_eq!(going(&window).len(), 1);
        window.press(Key::Character('k'));
        assert!(going(&window).is_empty() && window.find("Remove /h/0/a/film.mov").is_some());
        window.press(Key::Enter);
        window.rest();
        assert_eq!(window.app.page, PageId::Explorer);
    }

    #[test]
    fn copies_are_only_moved_after_a_yes_and_leave_the_list_then() {
        let mut window = on_duplicates((1080., 900.));
        window.click("Tick All Other Copies");
        let label = format!("Move to {TRASH}…");
        window.click(&label);
        for _ in 0..400 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            window.draw(Input::default());
            if window.app.state.question.is_some() {
                break;
            }
        }
        window.rest();
        let title = window.app.state.question.as_ref().unwrap().title.clone();
        assert_eq!(title, format!("Move 2 copies to the {TRASH}?"));
        window.click("Cancel");
        window.rest();
        assert!(window.app.state.job.is_none() && going(&window).len() == 2);

        let outcome = |path: &str, error: Option<String>| {
            let item = suggestion(path, Category::Caches, 1, Safety::safe("")).item;
            Outcome { item, error, note: None, moves: Vec::new() }
        };
        let gone = going(&window);
        let outcomes = vec![outcome(&gone[0], None), outcome(&gone[1], Some("It changed".into()))];
        let report = CleanReport { outcomes, record: None, problem: None, freed: 0 };
        window.app.state.copies.as_mut().unwrap().took(&report);
        window.rest();
        let left = &window.app.state.copies.as_ref().unwrap().report.groups;
        assert_eq!(left.iter().map(|group| group.copies.len()).collect::<Vec<_>>(), [2, 3, 3]);
        assert!(going(&window).is_empty());
    }

    #[test]
    fn what_was_ticked_while_the_copies_were_checked_is_not_asked_about() {
        let mut window = on_duplicates((1080., 900.));
        window.click("All other copies of film.mov");
        window.app.state.check_copies();
        window.app.state.copies = Some(Copies::new(duplicates::tests::found(3)));
        for _ in 0..400 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            window.draw(Input::default());
            if window.app.state.job.is_none() {
                break;
            }
        }
        assert!(window.app.state.job.is_none() && window.app.state.question.is_none());
    }

    #[test]
    fn nothing_is_compared_before_someone_asks() {
        for size in [(1080., 760.), (480., 420.)] {
            let mut window = Window::new(size);
            window.press(Key::Shortcut('5'));
            window.rest();
            assert!(window.app.state.job.is_none() && window.find("Compare Large Files").is_some());
            window.app.state.copies = Some(Copies::new(duplicates::tests::found(0)));
            window.rest();
            let again = window.find("Compare Again").unwrap();
            assert!(says(&mut window, "No copies left over") && again.y + again.height <= size.1, "{again:?}");
        }
    }

    fn on_performance(size: (f32, f32)) -> Window {
        let mut window = Window::new(size);
        window.app.performance = performance::tests::still();
        window.app.page = PageId::Performance;
        window.rest();
        window
    }

    #[test]
    fn nothing_is_measured_behind_another_window_or_on_another_page() {
        let mut window = on_performance((1080., 2600.));
        assert!(says(&mut window, ballast_app::performance::PAUSED) && !window.app.performance.is_watching());
        window.app.performance.watch_nothing();
        window.ui.window_in_front = true;
        window.draw(Input::default());
        assert!(window.app.performance.is_watching());
        window.press(Key::Shortcut('2'));
        assert!(!window.app.performance.is_watching());
    }

    #[test]
    fn an_app_is_only_ended_after_a_yes() {
        for size in [(1080., 2600.), (480., 3400.)] {
            let mut window = on_performance(size);
            window.app.performance.look_for("mail");
            window.rest();
            assert!(says(&mut window, "1 app found"));
            // The first is what slows it down, the second the app that was found.
            let buttons = |window: &Window, name: &str| -> Vec<Rect> {
                window.ui.semantics().iter().filter(|n| n.label.as_ref() == name).map(|n| n.bounds).collect()
            };
            let force = buttons(&window, "Force Quit…");
            assert_eq!((force.len(), buttons(&window, "Quit…").len()), (2, 2));
            window.click_at(force[1].x + 9., force[1].y + 9.);
            window.rest();
            assert_eq!(window.app.state.question.as_ref().unwrap().title, "Force Mail to quit?");
            window.click("Force Quit");
            window.rest();
            assert!(window.app.state.question.is_some(), "what isn't saved is lost, so there's a box to tick");
            window.click("Cancel");
            window.rest();
            let quit = buttons(&window, "Quit…");
            window.click_at(quit[1].x + 9., quit[1].y + 9.);
            window.rest();
            window.click("Quit");
            // What has that number here began at another time, so nothing is
            // sent to it.
            for _ in 0..200 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                window.draw(Input::default());
                if window.app.state.error.is_some() {
                    break;
                }
            }
            let error = window.app.state.error.clone().unwrap_or_default();
            assert!(error.contains("(PID 4000) has already ended"), "{error:?}");
        }
    }

    #[test]
    fn the_past_is_shown_for_what_was_measured() {
        let mut window = on_performance((1080., 2600.));
        assert!(window.find("Heat").is_some() && says(&mut window, "90% at most, 45% on average"));
        window.click("Network");
        window.rest();
        assert!(says(&mut window, "3.0 MB/s at most") && says(&mut window, "Down") && says(&mut window, "Up"));
        let plot = window.ui.semantics().iter().find(|node| node.label.starts_with("Network since")).unwrap().bounds;
        let pointer = Some([plot.x + plot.width / 2., plot.y + 20.]);
        window.draw(Input { pointer, ..Input::default() });
        let commands = window.draw(Input { pointer, ..Input::default() });
        let is_there = |c: &DrawCommand| matches!(c, DrawCommand::Text { text, .. } if text.contains("3.0 MB/s down"));
        assert!(commands.iter().any(is_there));
    }

    #[test]
    fn load_that_lasts_leads_here_from_home() {
        let mut window = home((1080., 1200.));
        let mut busy = loaded();
        busy.inputs.load.memory_is_critical = true;
        window.app.state.take(busy);
        window.rest();
        window.click("Show Activity");
        window.rest();
        assert_eq!(window.app.page, PageId::Performance);
    }

    fn on_health(size: (f32, f32)) -> Window {
        let mut window = Window::new(size);
        window.app.state.health = Some(health::tests::report(1));
        window.app.page = PageId::Health;
        window.rest();
        window
    }

    fn says(window: &mut Window, text: &str) -> bool {
        let commands = window.draw(Input::default());
        commands.iter().any(|c| matches!(c, DrawCommand::Text { text: shown, .. } if shown.contains(text)))
    }

    #[test]
    fn the_names_beside_a_narrow_sidebar_are_all_there() {
        let mut window = Window::new((480., 420.));
        window.app.go_to(PageId::Performance);
        window.press(Key::Tab);
        window.press(Key::Tab);
        window.rest();
        let commands = window.draw(Input::default());
        let size = |c: &DrawCommand| match c {
            DrawCommand::Text { text, bounds, style, .. } if text.as_ref() == "Performance" && style.size == 12. => {
                Some(bounds.width)
            }
            _ => None,
        };
        let width = commands.iter().find_map(size).expect("the page's name");
        assert!(width > 70., "{width}");
    }

    #[test]
    fn nothing_about_the_packages_is_sent_before_a_yes() {
        for size in [(1080., 1400.), (480., 1800.)] {
            let mut window = on_health(size);
            assert!(says(&mut window, "1 check needs attention") && says(&mut window, "300 packages found"));
            window.click("Check Online…");
            window.rest();
            let question = window.app.state.question.as_ref().unwrap();
            assert!(question.texts[0].contains("300 packages to osv.dev"));
            assert!(window.app.state.job.is_none());
            window.click("Cancel");
            window.rest();
            assert!(window.app.state.question.is_none() && window.app.state.job.is_none());
        }
    }

    #[test]
    fn what_would_be_sent_can_be_looked_through() {
        let mut window = on_health((1080., 1400.));
        assert!(!says(&mut window, "package-7"));
        window.click("Show Packages");
        window.rest();
        assert!(says(&mut window, "package-7") && !says(&mut window, "package-299"), "only what can be seen");
        window.click("Hide Packages");
        window.rest();
        assert!(!says(&mut window, "package-7"));
    }

    #[test]
    fn a_known_vulnerability_has_its_page_and_shows_on_home() {
        let mut window = on_health((1080., 1600.));
        window.app.state.vulnerabilities = Some(health::tests::answer());
        window.rest();
        assert!(says(&mut window, "2 known, asked"));
        assert!(window.find("Open the page of GHSA-1 for left-pad 1.2.3").is_some());
        assert!(window.find("Open the page of ../other for left-pad 1.2.3").is_none(), "not a name");
        window.app.state.take(loaded());
        let titles: Vec<&str> = window.app.state.findings.iter().map(|f| f.title.as_str()).collect();
        assert!(titles.contains(&"2 known vulnerabilities in your packages"), "{titles:?}");
        assert!(titles.contains(&"Setting 0 is off"), "{titles:?}");
        window.app.state.forget_vulnerabilities();
        assert!(!window.app.state.findings.iter().any(|f| f.title.contains("vulnerabilities")));
    }

    #[test]
    fn home_leads_to_health() {
        let mut window = home((1080., 1200.));
        window.click("Health: 4 checks passed");
        window.rest();
        assert_eq!(window.app.page, PageId::Health);
        window.app.state.health = Some(health::tests::report(2));
        window.app.state.take(loaded());
        window.app.page = PageId::Home;
        window.rest();
        assert!(window.find("Health: 2 checks passed, 2 need attention").is_some());
        window.click("Show Checks");
        window.rest();
        assert_eq!(window.app.page, PageId::Health);
    }

    #[test]
    fn what_needs_an_index_keeps_what_is_loaded() {
        let mut state = State::empty(Waker::new(|| {}));
        state.take(loaded());
        let first = state.loaded.clone().unwrap();
        state.change_plan(|plan, list| plan.tick_safe(list));
        state.take(loaded());
        assert!(!Arc::ptr_eq(&first, state.loaded.as_ref().unwrap()) && state.plan.chosen.len() == 3);
    }
}
