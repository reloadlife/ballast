//! What's in each folder, as a map and as a list.

use std::path::PathBuf;

use ballast_app::cleanup;
use ballast_app::engine::{self, DiskId, Place};
use ballast_app::explorer::{BigFile, FolderPage, Hit, Showing, Sort, View, band, export_name, front, hidden_crumbs};
use ballast_app::text::{self, plural};
use ballast_app::tools;
use ballast_core::cleaner::PlanItem;
use ballast_core::{Result, format, paths, platform};
use bhoo::{
    Background, Color, FileDialog, FileDialogKind, Frame, Key, PickList, PickListState, PickRow, Rect, TextEditor,
    TextStyle, TreemapTile,
};

use crate::files;
use crate::state::State;
use crate::ui::{self, BOLD, Button, CONTROL, GAP, LINE, Look, MEDIUM, Space, TEXT};

pub const SEARCH: u64 = 1;
const MAP: u64 = 2;
const LIST: u64 = 3;
const FOLDERS: u64 = 10;
const LARGE: u64 = 11;
const HOTSPOTS: u64 = 12;
const EXPORT: u64 = 13;
const ADD: u64 = 14;
const UP: u64 = 16;
const OPEN: u64 = 17;
const REVEAL: u64 = 18;
const COPY: u64 = 19;
const CLEAR: u64 = 20;
const LEAVE: u64 = 21;
const COLUMNS: u64 = 30;
const CRUMBS: u64 = 100;

const ROW: f32 = 38.;
const COLUMN_HEADER: f32 = 30.;
/// Seconds to wait before looking for what was typed, and before judging
/// what was selected: a held key shouldn't look every folder up.
const TYPING: f64 = 0.2;
const RESTING: f64 = 0.12;

/// What a read on another thread found.
enum News {
    Folder(Box<FolderPage>, After),
    Found(Vec<Hit>),
    Files(Option<Vec<BigFile>>),
    Hotspots(Vec<Hit>),
}

/// What a folder was opened for.
#[derive(Clone, Copy, PartialEq)]
enum After {
    /// Going there. Going up leaves the selection on the folder it was in.
    Going { from: Option<i64> },
    /// The index is a new one, and the list stays what it was.
    Scanning { showing: Showing },
}

/// What was clicked. Done after everything is drawn, for the next frame.
enum Action {
    Open(Place),
    /// From another drive to the disk Ballast runs on.
    LeaveDrive,
    OpenSelected,
    Back,
    Clear,
    Folders,
    Show(Showing),
    Sort(Sort),
    Select(usize),
    Export,
    Add,
    Reveal(String),
    Copy(String),
}

#[derive(Default)]
pub struct Explorer {
    view: View,
    list: PickListState,
    /// The keys are on one of the map's tiles, and not only the focus.
    is_map_walked: bool,
    search: TextEditor,
    /// When to look for what was typed.
    search_at: Option<f64>,
    /// The verdict on what's selected, once it's known.
    judged: Option<PlanItem>,
    judge_at: Option<f64>,
    judging: Option<Background<Option<PlanItem>>>,
    /// The read that's going on; a newer one replaces it.
    reading: Option<Background<Result<News>>>,
    /// Where to save, and what: a folder, or the hotspots.
    asking: Option<(Background<Vec<PathBuf>>, DiskId, Option<String>)>,
    saving: Option<Background<std::result::Result<String, String>>>,
    error: Option<String>,
    notice: Option<String>,
    /// Which index this was read from. None until the first frame has looked.
    index: Option<u64>,
    /// The disk all of this is from.
    disk: DiskId,
    disk_name: String,
}

impl Explorer {
    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        self.follow(frame, state);
        self.listen(frame);
        self.hand_over_arrows(frame, state);
        let mut actions = Vec::new();
        frame.within(area, |frame| self.page(frame, look, area, Space(area).inset(24., 16.), state, &mut actions));
        self.keys(frame, &mut actions);
        if !actions.is_empty() {
            frame.request_animation();
        }
        for action in actions {
            self.act(frame, action, state);
        }
        for at in [self.search_at, self.judge_at].into_iter().flatten() {
            frame.wake_at(at);
        }
    }

    /// Goes where another page asked for, and reads a new index again.
    fn follow(&mut self, frame: &mut Frame<'_>, state: &mut State) {
        let is_new = self.index != Some(state.index);
        if self.disk != state.disk {
            // Nothing on show is from this one, not even the folders' numbers.
            self.disk = state.disk.clone();
            self.view = View { sort: self.view.sort, ..View::default() };
            self.select(frame, None);
            state.explore.get_or_insert(Place::Top);
        }
        if is_new || state.explore.is_some() {
            let drive = state.drives.as_ref().and_then(|drives| drives.name(&self.disk));
            self.disk_name = drive.map_or_else(platform::volume_name, str::to_owned);
        }
        if is_new {
            (self.view.files, self.view.hotspots) = (None, None);
        }
        let is_first = self.index.replace(state.index).is_none();
        if let Some(place) = state.explore.take() {
            self.search.set_text("");
            self.search_at = None;
            self.view.showing = Showing::Folder;
            if std::mem::take(&mut state.show_large_files) {
                let disk = self.disk.clone();
                self.read(frame, move || {
                    let page = engine::open_folder(&disk, &place)?;
                    Ok(News::Folder(Box::new(page), After::Scanning { showing: Showing::LargeFiles }))
                });
            } else {
                self.go(frame, place, After::Going { from: None });
            }
            frame.request_focus(LIST);
        } else if is_first {
            self.go(frame, Place::Top, After::Going { from: None });
        } else if is_new {
            // A full scan numbers folders anew, so the path is what stays.
            let place = self.view.page.as_ref().map_or(Place::Top, |p| Place::Path(p.path.clone()));
            let (disk, after) = (self.disk.clone(), After::Scanning { showing: self.view.showing });
            self.read(frame, move || {
                let page = engine::open_folder(&disk, &place).or_else(|_| engine::open_folder(&disk, &Place::Top))?;
                Ok(News::Folder(Box::new(page), after))
            });
        }
    }

    // MARK: Reading

    fn read(&mut self, frame: &Frame<'_>, work: impl FnOnce() -> Result<News> + Send + 'static) {
        self.reading = Some(frame.background(move |report| report.send(work())));
    }

    fn open(&mut self, frame: &Frame<'_>, place: Place) {
        self.go(frame, place, After::Going { from: self.view.page.as_ref().map(|p| p.id) });
    }

    fn go(&mut self, frame: &Frame<'_>, place: Place, after: After) {
        let disk = self.disk.clone();
        self.read(frame, move || {
            let page = engine::open_folder(&disk, &place)?;
            Ok(News::Folder(Box::new(page), after))
        });
    }

    fn show_list(&mut self, frame: &Frame<'_>, showing: Showing) {
        self.view.showing = showing;
        self.select(frame, None);
        self.list.scroll_to_top();
        let disk = self.disk.clone();
        match showing {
            Showing::LargeFiles if self.view.files.is_none() => {
                self.read(frame, move || engine::large_files(&disk).map(News::Files));
            }
            Showing::Hotspots if self.view.hotspots.is_none() => {
                self.read(frame, move || tools::hotspots(&disk).map(News::Hotspots));
            }
            _ => {}
        }
    }

    fn find(&mut self, frame: &Frame<'_>) {
        let query = self.search.text().trim().to_owned();
        if !query.is_empty() {
            let disk = self.disk.clone();
            self.read(frame, move || engine::search(&disk, &query).map(News::Found));
        } else if self.view.showing == Showing::Search {
            // What's still being looked for is no longer wanted.
            self.reading = None;
            self.view.showing = Showing::Folder;
            self.select(frame, None);
        }
    }

    fn clear(&mut self, frame: &Frame<'_>) {
        self.search.set_text("");
        self.search_at = None;
        self.find(frame);
    }

    fn select(&mut self, frame: &Frame<'_>, row: Option<usize>) {
        self.list.select(row);
        self.selected(frame);
    }

    /// The selection changed: its verdict comes a moment later.
    fn selected(&mut self, frame: &Frame<'_>) {
        (self.judged, self.judging) = (None, None);
        self.judge_at = self.list.selected().map(|_| frame.time() + RESTING);
    }

    /// Takes in what other threads found since the last frame, and starts
    /// what was put off until now.
    fn listen(&mut self, frame: &mut Frame<'_>) {
        let now = frame.time();
        if self.search_at.is_some_and(|at| at <= now) {
            self.search_at = None;
            self.find(frame);
        }
        if self.judge_at.is_some_and(|at| at <= now) {
            self.judge_at = None;
            if let Some(row) = self.list.selected().and_then(|i| self.view.row(i)) {
                self.judging =
                    Some(frame.background(move |report| report.send(engine::judge(&row.path, row.bytes).ok())));
            }
        }
        if let Some(judged) = self.judging.as_ref().and_then(Background::take) {
            (self.judged, self.judging) = (judged, None);
        }
        if let Some(result) = self.reading.as_ref().and_then(Background::take) {
            self.reading = None;
            match result {
                Ok(news) => {
                    self.error = None;
                    self.take(frame, news);
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        if let Some((asking, disk, folder)) = &self.asking {
            let file = asking.take().and_then(|files| files.into_iter().next());
            if let Some(file) = file {
                let (disk, folder) = (disk.clone(), folder.clone());
                self.asking = None;
                self.saving = Some(frame.background(move |report| report.send(save(&disk, folder.as_deref(), &file))));
            } else if asking.is_done() {
                self.asking = None;
            }
        }
        if let Some(saved) = self.saving.as_ref().and_then(Background::take) {
            self.saving = None;
            (self.notice, self.error) = match saved {
                Ok(done) => (Some(done), None),
                Err(error) => (None, Some(error)),
            };
        }
    }

    fn take(&mut self, frame: &Frame<'_>, news: News) {
        match news {
            News::Folder(page, After::Going { from }) => {
                self.notice = None;
                self.view.showing = Showing::Folder;
                self.view.open(*page);
                let at = self.view.row_of(from);
                self.list.scroll_to_top();
                self.select(frame, at);
            }
            News::Folder(page, After::Scanning { showing }) => {
                self.view.open(*page);
                if showing == Showing::Search {
                    self.find(frame);
                } else {
                    self.show_list(frame, showing);
                }
            }
            News::Found(hits) => {
                self.view.hits = hits;
                self.view.showing = Showing::Search;
                self.list.scroll_to_top();
                self.select(frame, None);
            }
            News::Files(None) => self.error = Some("Big files are listed after the next scan.".into()),
            News::Files(files) => self.view.files = files,
            News::Hotspots(found) => self.view.hotspots = Some(found),
        }
    }

    // MARK: Actions

    /// Up and Down go to the list before anything has the keyboard, and after
    /// a click in the map. Who walks over the map with the keys stays there.
    fn hand_over_arrows(&self, frame: &mut Frame<'_>, state: &State) {
        let is_free = state.are_arrows_free || frame.focused_id() == Some(MAP) && !self.is_map_walked;
        let is_arrow = frame.pressed_key(Key::Down) || frame.pressed_key(Key::Up);
        if is_free && is_arrow && self.view.count() > 0 {
            frame.request_focus(LIST);
        }
    }

    fn keys(&mut self, frame: &mut Frame<'_>, actions: &mut Vec<Action>) {
        match frame.focused_id() {
            Some(SEARCH) => {
                if frame.pressed_key(Key::Escape) && !self.search.is_empty() {
                    actions.push(Action::Back);
                }
            }
            Some(LIST | MAP) | None if frame.pressed_key(Key::Character('\u{8}')) => actions.push(Action::Back),
            _ => {}
        }
    }

    fn act(&mut self, frame: &mut Frame<'_>, action: Action, state: &mut State) {
        match action {
            Action::Open(place) => self.open(frame, place),
            Action::LeaveDrive => (state.disk, state.explore) = (DiskId::Startup, Some(Place::Top)),
            Action::OpenSelected => {
                if let Some(id) = self.list.selected().and_then(|i| self.view.row(i)).and_then(|r| r.folder) {
                    self.open(frame, Place::Row(id));
                }
            }
            Action::Back => match self.view.showing {
                // What was typed may not have been looked for yet.
                _ if !self.search.is_empty() => self.clear(frame),
                Showing::Folder => {
                    if let Some(id) = self.view.page.as_ref().and_then(FolderPage::parent) {
                        self.open(frame, Place::Row(id));
                    }
                }
                _ => self.show_list(frame, Showing::Folder),
            },
            Action::Clear => {
                self.clear(frame);
                frame.request_focus(SEARCH);
            }
            Action::Folders => {
                if matches!(self.view.showing, Showing::LargeFiles | Showing::Hotspots) {
                    self.show_list(frame, Showing::Folder);
                }
            }
            Action::Show(showing) => self.show_list(frame, showing),
            Action::Sort(sort) => {
                self.view.sort_by(sort);
                self.select(frame, None);
            }
            Action::Select(row) => {
                frame.request_focus(LIST);
                self.select(frame, Some(row));
            }
            Action::Export => {
                let is_folder = self.view.showing == Showing::Folder;
                let folder = self.view.page.as_ref().map(|p| p.path.clone()).filter(|_| is_folder);
                let dialog = FileDialog {
                    kind: FileDialogKind::SaveFile,
                    title: "Export This List".into(),
                    directory: Some(paths::native(paths::home())),
                    file_name: export_name(folder.as_deref()),
                    ..FileDialog::default()
                };
                self.asking = Some((frame.file_dialog(dialog), self.disk.clone(), folder));
            }
            Action::Add => {
                if let Some(item) = self.judged.clone() {
                    let drive = state.volume(&self.disk);
                    state.change_plan(|plan, list| plan.pick(item, drive, list));
                }
            }
            Action::Reveal(path) => {
                // The file manager can take its time, and nothing waits for it.
                std::thread::spawn(move || {
                    if let Err(error) = files::show(&paths::native(&path)) {
                        eprintln!("ballast: {error}");
                    }
                });
            }
            Action::Copy(path) => frame.copy_text(path),
        }
    }

    // MARK: Drawing

    fn page(
        &mut self,
        frame: &mut Frame<'_>,
        look: &Look,
        window: Rect,
        mut space: Space,
        state: &State,
        actions: &mut Vec<Action>,
    ) {
        self.header(frame, look, &mut space, actions);
        let line = space.top(CONTROL, GAP);
        self.crumbs(frame, look, line, actions);
        self.messages(frame, look, &mut space);
        self.details(frame, look, &mut space, state, actions);
        // A short window has room for the list only.
        if self.view.showing == Showing::Folder && window.height > 560. && !self.view.tiles.is_empty() {
            let place = space.top((window.height * 0.34).min(340.), GAP);
            let pointed = self.map(frame, look, place, actions);
            let note = space.top(LINE, GAP);
            ui::text(frame, note, &self.view.about_tile(pointed), TEXT, look.palette.quiet);
        }
        self.rows(frame, look, space, actions);
    }

    fn header(&mut self, frame: &mut Frame<'_>, look: &Look, space: &mut Space, actions: &mut Vec<Action>) {
        let is_wide = space.0.width > 720.;
        let mut line = Space(space.top(32., GAP));
        let field = if is_wide { line.right(260., GAP) } else { space.top(32., GAP) };
        let showing = self.view.showing;
        let (is_files, is_hotspots) = (showing == Showing::LargeFiles, showing == Showing::Hotspots);
        let can_export = is_hotspots || showing == Showing::Folder && self.view.page.is_some();
        let tab = |label, icon, is_on| Button { label, icon: Some(icon), chosen: Some(is_on), ..Button::default() };
        let only = |label, icon, is_disabled| Button {
            label,
            icon: Some(icon),
            is_icon_only: true,
            is_disabled,
            ..Button::default()
        };
        let hint = "Folders that hold much themselves, wherever they are";
        for (id, button, action) in [
            (FOLDERS, tab("Folders", "layout-grid", !is_files && !is_hotspots), Action::Folders),
            (LARGE, tab("Large Files", "file", is_files), Action::Show(Showing::LargeFiles)),
            (HOTSPOTS, Button { hint, ..tab("Hotspots", "flame", is_hotspots) }, Action::Show(Showing::Hotspots)),
            (EXPORT, only("Export This List…", "download", !can_export || self.asking.is_some()), Action::Export),
        ] {
            let width = button.width(frame);
            let place = Rect { height: CONTROL, ..line.left(width, 4.) };
            if button.show(frame, look, id, place) {
                actions.push(action);
            }
        }
        self.search_field(frame, look, field, actions);
    }

    fn search_field(&mut self, frame: &mut Frame<'_>, look: &Look, place: Rect, actions: &mut Vec<Action>) {
        let answer = ui::search_field(frame, look, (SEARCH, CLEAR), place, "Search folders", &mut self.search);
        if answer.is_cleared {
            actions.push(Action::Clear);
        }
        if answer.is_changed {
            self.search_at = Some(frame.time() + TYPING);
        }
        // On to what was found.
        if answer.is_submitted && self.view.count() > 0 {
            actions.push(Action::Select(0));
        }
    }

    fn crumbs(&self, frame: &mut Frame<'_>, look: &Look, line: Rect, actions: &mut Vec<Action>) {
        let p = &look.palette;
        let mut line = Space(line);
        if let Some((title, note)) = self.view.title(self.search.text()) {
            let width = (frame.text_width(&title, BOLD) + 4.).min(line.0.width);
            let place = line.left(width, 8.);
            ui::text(frame, place, &title, BOLD, p.text);
            return ui::text(frame, line.0, &note, TEXT, p.quiet);
        }
        let Some(page) = &self.view.page else { return };
        let up = Button {
            label: "Enclosing Folder (Backspace)",
            icon: Some("arrow-up"),
            is_icon_only: true,
            is_disabled: page.parent().is_none(),
            ..Button::default()
        };
        if up.show(frame, look, UP, line.right(CONTROL, 8.)) {
            actions.push(Action::Back);
        }
        let sum = format!("{} · {} files", format::bytes(page.bytes), format::count(page.files));
        let width = frame.text_width(&sum, TEXT) + 4.;
        let place = line.right(width, GAP);
        ui::text(frame, place, &sum, TextStyle { align: 2, ..TEXT }, p.quiet);
        if self.disk != DiskId::Startup {
            let here = platform::volume_name();
            let is_tight = line.0.width < 320.;
            let icon = is_tight.then_some("hard-drive");
            let leave = Button { label: &here, icon, is_link: !is_tight, is_icon_only: is_tight, ..Button::default() };
            let width = leave.width(frame);
            if leave.show(frame, look, LEAVE, line.left(width, 4.)) {
                actions.push(Action::LeaveDrive);
            }
            let place = line.left(13., 4.);
            ui::icon(frame, "chevron-right", place, 13., p.quiet);
        }
        let count = page.trail.len();
        let hidden = hidden_crumbs(count);
        for (i, crumb) in page.trail.iter().enumerate() {
            if i > 0 && i < hidden {
                continue;
            }
            if i > 0 {
                let place = line.left(13., 4.);
                ui::icon(frame, "chevron-right", place, 13., p.quiet);
            }
            if i > 0 && i == hidden {
                let place = line.left(14., 4.);
                ui::text(frame, place, "…", TEXT, p.quiet);
                continue;
            }
            let name = if i == 0 { &self.disk_name } else { &crumb.name };
            if i + 1 == count {
                let place = Space(line.0).inset(4., 0.).0;
                ui::text(frame, place, name, BOLD, p.text);
                break;
            }
            let link = Button { label: name, is_link: true, ..Button::default() };
            // A long name leaves room for the folders in it.
            let width = link.width(frame).min(line.0.width / 2.);
            let place = line.left(width, 4.);
            if link.show(frame, look, CRUMBS + i as u64, place) {
                actions.push(Action::Open(Place::Row(crumb.id)));
            }
        }
    }

    /// What went wrong, or was done.
    fn messages(&self, frame: &mut Frame<'_>, look: &Look, space: &mut Space) {
        let p = &look.palette;
        let error = self.error.as_ref().map(|text| ("circle-alert", p.hazard, text));
        let notice = self.notice.as_ref().map(|text| ("circle-check", p.safe, text));
        for (name, color, text) in [error, notice].into_iter().flatten() {
            let mut line = Space(space.top(LINE, GAP));
            let left = line.left(16., 8.);
            ui::icon(frame, name, left, 16., color);
            ui::text(frame, line.0, text, TEXT, p.quiet);
        }
    }

    /// The tile the pointer or the keyboard is on.
    fn map(&mut self, frame: &mut Frame<'_>, look: &Look, place: Rect, actions: &mut Vec<Action>) -> Option<usize> {
        let p = &look.palette;
        let largest = self.view.page.as_ref().map_or(1, FolderPage::largest);
        let sizes: Vec<String> = self.view.tiles.iter().map(|t| format::bytes(t.bytes)).collect();
        let tiles: Vec<TreemapTile<'_>> = self
            .view
            .tiles
            .iter()
            .zip(&sizes)
            .map(|(tile, size)| {
                let band = band(tile.bytes, largest);
                TreemapTile {
                    label: &tile.name,
                    detail: size,
                    value: tile.bytes as f64,
                    colors: Some(match tile.entry {
                        Some(_) => (p.depth[band], p.on_depth[band]),
                        None => (p.land, p.on_depth[0]),
                    }),
                    front: front(tile.bytes, largest),
                    enabled: true,
                }
            })
            .collect();
        let row = self.list.selected();
        let selected = row.and_then(|row| self.view.tiles.iter().position(|t| t.entry == Some(row)));
        let theme = frame.theme();
        // What's selected has the one color that stands out.
        frame.set_theme(bhoo::Theme { primary: p.accent, radius: 3., ..theme });
        let mut answer = None;
        frame.within(place, |frame| {
            answer = Some(frame.treemap(MAP, "What fills this folder", place.height, &tiles, selected));
        });
        frame.set_theme(theme);
        let answer = answer?;
        self.is_map_walked = frame.keyboard_focused(answer.response);
        let entry = |tile: Option<usize>| self.view.tiles.get(tile?)?.entry;
        if let Some(row) = entry(answer.clicked)
            && self.list.selected() != Some(row)
        {
            self.select(frame, Some(row));
        }
        if answer.opened.and_then(|tile| self.view.tiles.get(tile)?.entry).is_some() {
            actions.push(Action::OpenSelected);
        }
        answer.pointed
    }

    fn rows(&mut self, frame: &mut Frame<'_>, look: &Look, mut space: Space, actions: &mut Vec<Action>) {
        let p = &look.palette;
        let count = self.view.count();
        let is_wide = space.0.width > 620.;
        let header = space.top(COLUMN_HEADER, 0.);
        let rule = Rect { y: header.y + header.height - 1., height: 1., ..header };
        frame.paint_rect(rule, 0., p.contour);
        // The list keeps this much free for its scrollbar when it needs one.
        let gutter = if count as f32 * ROW > space.0.height { 12. } else { 0. };
        let columns = Columns::new(Rect { width: header.width - gutter, ..header }, is_wide);
        let can_sort = self.view.showing == Showing::Folder;
        let titles = [
            (Some(columns.name), "Name", Sort::Name, false),
            (columns.changed, "Changed", Sort::Changed, true),
            (Some(columns.size), "Size", Sort::Size, true),
        ];
        for (i, (place, title, sort, is_right)) in titles.into_iter().enumerate() {
            let Some(place) = place else { continue };
            let is_on = can_sort && self.view.sort == sort;
            let label = if is_on { format!("{title} ↓") } else { title.to_owned() };
            let link = Button { label: &label, is_link: true, is_disabled: !can_sort, ..Button::default() };
            let width = link.width(frame);
            // Its text lines up with what's under it, so its edges stand out.
            let x = if is_right { place.x + place.width - width + 4. } else { place.x - 4. };
            if link.show(frame, look, COLUMNS + i as u64, Rect { x, width, ..place }) {
                actions.push(Action::Sort(sort));
            }
        }
        if count == 0 {
            let (title, text) = self.view.nothing(self.reading.is_some());
            ui::empty(frame, look, space.0, "folder-open", title, &text);
            return;
        }
        let largest = self.view.largest();
        let list = PickList {
            label: "Folders and files",
            height: space.0.height,
            row_height: ROW,
            count,
            ..PickList::default()
        };
        let (view, state) = (&self.view, &mut self.list);
        let mut answer = None;
        frame.within(space.0, |frame| {
            answer = Some(frame.pick_list(LIST, list, state, |frame, part| {
                row(frame, look, view, part, largest, is_wide);
            }));
        });
        if let Some(answer) = answer {
            if answer.changed {
                self.selected(frame);
                frame.request_animation();
            }
            if answer.opened.is_some() {
                actions.push(Action::OpenSelected);
            }
        }
    }

    /// What's selected: its verdict, and what can be done with it.
    fn details(&self, frame: &mut Frame<'_>, look: &Look, space: &mut Space, state: &State, actions: &mut Vec<Action>) {
        let p = &look.palette;
        let Some(row) = self.list.selected().and_then(|i| self.view.row(i)) else { return };
        let verdict = self.judged.as_ref();
        let reason = verdict.map_or("Checking…".to_owned(), |item| {
            format!("{}. {}", cleanup::verdict(item.safety.level), item.safety.reason)
        });
        let open = Button { label: "Open", ..Button::default() };
        let only = |label, icon| Button { label, icon: Some(icon), is_icon_only: true, ..Button::default() };
        let (reveal, copy) = (only("Show in File Manager", "external-link"), only("Copy Path", "copy"));
        let open_width = if row.folder.is_some() { open.width(frame) + 8. } else { 0. };
        let is_added = verdict.is_some_and(|item| state.plan.ticks.has(item));
        let add = Button {
            label: if is_added { "Added to Clean Up" } else { "Add to Clean Up" },
            icon: Some(if is_added { "check" } else { "plus" }),
            is_disabled: is_added || !verdict.is_some_and(cleanup::can_tick),
            ..Button::default()
        };
        let add_width = add.width(frame);
        let buttons = open_width + CONTROL * 2. + 8. * 2. + add_width;
        let is_wide = space.0.width > 720.;
        let words = space.0.width - GAP * 2. - 18. - GAP - if is_wide { buttons + GAP } else { 0. };
        // As many lines as it takes, and never more for one that isn't known.
        let lines = frame.paragraph_lines(&reason, words, TEXT).clamp(1, 4) as f32;
        let text_height = LINE * (1. + lines);
        let height = GAP * 2. + if is_wide { text_height.max(CONTROL) } else { text_height + GAP + CONTROL };
        let place = space.bottom(height, GAP);
        frame.paint_rect(place, 8., p.shoal);
        let mut inner = Space(place).inset(GAP, GAP);
        let mut line = if is_wide {
            let side = inner.right(buttons, GAP);
            Space(Rect { y: side.y + (side.height - CONTROL) / 2., height: CONTROL, ..side })
        } else {
            Space(inner.bottom(CONTROL, GAP))
        };
        let left = Rect { height: LINE, ..inner.left(18., GAP) };
        if let Some(item) = verdict {
            ui::verdict(frame, look, item.safety.level, left, 18.);
        }
        let path = text::path(&row.path);
        let title = inner.top(LINE, 0.);
        ui::text(frame, title, &path, MEDIUM, p.text);
        frame.paragraph(inner.0, &reason, p.quiet, TEXT, LINE);
        if row.folder.is_some() {
            let place = line.left(open_width - 8., 8.);
            if open.show(frame, look, OPEN, place) {
                actions.push(Action::OpenSelected);
            }
        }
        if reveal.show(frame, look, REVEAL, line.left(CONTROL, 8.)) {
            actions.push(Action::Reveal(row.path));
        }
        if copy.show(frame, look, COPY, line.left(CONTROL, 8.)) {
            actions.push(Action::Copy(path));
        }
        if add.show(frame, look, ADD, line.left(add_width, 8.)) {
            actions.push(Action::Add);
        }
    }
}

/// Writes the folders on show as a table, and says what it did.
fn save(disk: &DiskId, folder: Option<&str>, file: &std::path::Path) -> std::result::Result<String, String> {
    let file = paths::from_native(file).ok_or("This file name can't be used.")?;
    let count = tools::export(disk, folder, &file).map_err(|e| e.to_string())?;
    Ok(format!("{} written to {}.", plural(count, "folder"), text::path(&file)))
}

/// Where the parts of a row go. The titles above use the same.
struct Columns {
    icon: Rect,
    name: Rect,
    share: Option<Rect>,
    changed: Option<Rect>,
    size: Rect,
}

impl Columns {
    fn new(row: Rect, is_wide: bool) -> Self {
        let mut space = Space(row).inset(GAP, 0.);
        let size = space.right(84., GAP);
        let changed = is_wide.then(|| space.right(120., GAP));
        let share = is_wide.then(|| space.right(90., GAP));
        Self { icon: space.left(16., GAP), name: space.0, share, changed, size }
    }
}

fn row(frame: &mut Frame<'_>, look: &Look, view: &View, part: PickRow, largest: i64, is_wide: bool) {
    let p = &look.palette;
    let Some(row) = view.row(part.index) else { return };
    let columns = Columns::new(part.bounds, is_wide);
    ui::icon(frame, row.icon(), columns.icon, 16., p.quiet);
    let width = if is_wide {
        // The note begins where the name ends.
        let width = frame.text_width(&row.name, TEXT).min(columns.name.width * 0.75) + 2.;
        let mut rest = Space(columns.name);
        rest.left(width, GAP);
        ui::text(frame, rest.0, &row.note, TEXT, p.quiet);
        width
    } else {
        columns.name.width
    };
    ui::text(frame, Rect { width, ..columns.name }, &row.name, TEXT, p.text);
    if let Some(place) = columns.share {
        let bar = Rect { y: place.y + (place.height - 4.) / 2., height: 4., ..place };
        ui::progress(frame, look, bar, Some(row.bytes.max(0) as f32 / largest as f32));
    }
    let right = |style: TextStyle| TextStyle { align: 2, ..style };
    if let Some(place) = columns.changed {
        ui::text(frame, place, &row.when(), right(TEXT), p.quiet);
    }
    let size: (String, Color) = (row.size(), p.text);
    ui::text(frame, columns.size, &size.0, right(MEDIUM), size.1);
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use ballast_app::explorer::{Crumb, Entry};
    use ballast_app::palette::Palette;
    use bhoo::{DrawCommand, Input, KeyInput, Ui, Waker};

    /// Without the disk's index being read.
    pub fn still() -> Explorer {
        Explorer { index: Some(0), ..Explorer::default() }
    }

    /// The top of a drive, without its index being read.
    pub fn on_drive(id: &str) -> Explorer {
        let mut page = Explorer { disk: DiskId::Drive(id.into()), disk_name: "Drive".into(), ..still() };
        page.view.open(FolderPage {
            id: 1,
            path: "/m".into(),
            bytes: 0,
            files: 0,
            is_locked: false,
            trail: vec![Crumb { id: 1, name: String::new() }],
            entries: Vec::new(),
            small_files: 0,
            small_bytes: 0,
        });
        page
    }

    /// The page in a window that isn't there.
    struct Window {
        ui: Ui,
        page: Explorer,
        state: State,
        size: (f32, f32),
        time: f64,
    }

    impl Window {
        fn new(size: (f32, f32)) -> Self {
            let entry = |id: i64, name: &str, bytes: i64| Entry {
                id: Some(id),
                name: name.into(),
                path: format!("/somewhere/{name}"),
                bytes,
                files: 3,
                changed: 0,
                is_locked: false,
            };
            let crumb = |id, name: &str| Crumb { id, name: name.into() };
            let mut entries = vec![entry(3, "books", 500), entry(4, "apples", 300)];
            entries.extend((5..60).map(|id| entry(id, &format!("folder {id}"), 1)));
            let mut page = Explorer { index: Some(0), disk_name: "Disk".into(), ..Explorer::default() };
            page.view.open(FolderPage {
                id: 2,
                path: "/somewhere".into(),
                bytes: 855,
                files: 200,
                is_locked: false,
                trail: vec![crumb(1, ""), crumb(2, "somewhere")],
                entries,
                small_files: 0,
                small_bytes: 0,
            });
            let mut window = Self { ui: Ui::default(), page, state: State::empty(Waker::new(|| {})), size, time: 1. };
            window.draw(Input::default());
            window
        }

        fn draw(&mut self, input: Input) -> Vec<DrawCommand> {
            self.time += 0.05;
            let window = Rect { x: 0., y: 0., width: self.size.0, height: self.size.1 };
            let look = Look { palette: Palette::new(false, ui::color) };
            let (page, state) = (&mut self.page, &mut self.state);
            state.are_arrows_free = self.ui.focused().is_none();
            let input = Input { time: self.time, ..input };
            self.ui.frame(input, window, 0., |frame| page.show(frame, &look, window, state)).to_vec()
        }

        fn click(&mut self, x: f32, y: f32) {
            let pointer = Some([x, y]);
            self.draw(Input { pointer, ..Input::default() });
            self.draw(Input { pointer, pressed: true, ..Input::default() });
            self.draw(Input { pointer, released: true, ..Input::default() });
            self.draw(Input { pointer, ..Input::default() });
        }

        fn press(&mut self, key: Key) {
            self.draw(Input {
                key: Some(KeyInput { key, pressed: true, repeat: false, shift: false }),
                ..Input::default()
            });
            self.draw(Input::default());
        }

        /// The middle of what is called this.
        fn place(&self, name: &str) -> (f32, f32) {
            let named = self.ui.semantics().iter().find(|node| node.label.as_ref() == name);
            let bounds = named.unwrap_or_else(|| panic!("{name} isn't there")).bounds;
            (bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.)
        }

        fn selected(&self) -> Option<String> {
            Some(self.page.view.row(self.page.list.selected()?)?.name)
        }
    }

    #[test]
    fn everything_stays_inside_windows_of_any_size() {
        for size in [(1080., 760.), (700., 560.), (480., 420.), (2000., 1400.)] {
            let mut window = Window::new(size);
            window.press(Key::Down);
            assert_eq!(window.selected().as_deref(), Some("books"), "{size:?}");
            for node in window.ui.semantics() {
                let b = node.bounds;
                let is_inside = b.x >= 0. && b.y >= 0. && b.x + b.width <= size.0 && b.y + b.height <= size.1;
                assert!(is_inside, "{} is at {b:?} in {size:?}", node.label);
            }
            let has_map = window.ui.semantics().iter().any(|node| node.id == MAP);
            assert_eq!(has_map, size.1 > 560., "{size:?}");
        }
    }

    #[test]
    fn the_map_the_list_and_the_keys_select_the_same() {
        let mut window = Window::new((1080., 760.));
        // The biggest is at the left of the map.
        window.click(60., 200.);
        assert_eq!(window.selected().as_deref(), Some("books"));
        let (x, y) = window.place("Folders and files");
        let top = y - window.ui.semantics().iter().find(|n| n.id == LIST).unwrap().bounds.height / 2.;
        window.click(x, top + ROW * 1.5);
        assert_eq!(window.selected().as_deref(), Some("apples"));
        window.press(Key::Down);
        assert_eq!(window.page.list.selected(), Some(2));
        window.click(60., 200.);
        window.press(Key::Down);
        assert_eq!(window.selected().as_deref(), Some("apples"));
        window.press(Key::Down);
        window.press(Key::Up);
        window.press(Key::Up);
        assert_eq!(window.selected().as_deref(), Some("books"));
    }

    #[test]
    fn columns_sort_and_typing_looks_only_after_a_pause() {
        let mut window = Window::new((1080., 760.));
        let (x, y) = window.place("Name");
        window.click(x, y);
        assert_eq!(window.page.view.row(0).unwrap().name, "apples");
        let (x, y) = window.place("Search folders");
        window.click(x, y);
        window.press(Key::Character('b'));
        assert!(window.page.search_at.is_some() && window.page.reading.is_none());
        // In the field it deletes, and the folder stays open.
        window.press(Key::Character('\u{8}'));
        assert!(window.page.reading.is_none());
        window.time += 1.;
        window.draw(Input::default());
        assert!(window.page.search_at.is_none() && window.page.view.showing == Showing::Folder);
    }

    #[test]
    fn a_page_at_rest_asks_for_no_frames() {
        let mut window = Window::new((1080., 760.));
        for _ in 0..60 {
            window.draw(Input::default());
        }
        assert!(!window.ui.needs_redraw() && window.ui.next_wakeup().is_none());
    }
}
