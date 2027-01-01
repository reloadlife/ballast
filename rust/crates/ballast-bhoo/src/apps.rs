//! Installed apps, when each was last opened where the system says so, and
//! uninstalling one through what installed it.

use std::collections::HashMap;
use std::sync::Arc;

use ballast_app::apps::{self as words, Show};
use ballast_core::format;
use ballast_core::programs::{Listing, Program};
use ballast_core::sync::unix_now;
use ballast_core::text::plain;
use bhoo::{Frame, Key, PickList, PickListState, PickRow, Rect, TextEditor, TextStyle};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MARGIN, MEDIUM, Space, TALL, TEXT};

const LIST: u64 = 2101;
const SEARCH: u64 = 2102;
const CLEAR: u64 = 2103;
const AGAIN: u64 = 2104;
const COPY: u64 = 2105;
const SHOWS: u64 = 2110;

const INSET: f32 = 16.;
const BETWEEN: f32 = 12.;
/// Over and under what's in a row.
const AIR: f32 = 8.;
const SEARCH_WIDTH: f32 = 230.;
const SIZE: TextStyle = TextStyle { align: 2, ..MEDIUM };
const UNINSTALL: &str = "Uninstall…";

/// What a row of the list is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    /// What isn't in the list, and why.
    Note(usize),
    Room,
    /// The program with this number in the listing.
    App(usize),
}

/// What the rows were made from.
#[derive(Clone)]
struct Shown {
    listing: Arc<Listing>,
    show: Show,
    query: String,
    months: i64,
    width: f32,
}

/// What was clicked. Done after the frame is drawn.
enum Action {
    Again,
    Show(Show),
    Uninstall(usize),
    Copy(String),
}

pub struct Apps {
    show: Show,
    search: TextEditor,
    shown: Option<Shown>,
    notes: Vec<String>,
    rows: Vec<Row>,
    tops: Vec<f32>,
    headings: Vec<usize>,
    list: PickListState,
}

impl Default for Apps {
    fn default() -> Self {
        Self {
            show: Show::Unused,
            search: TextEditor::new(""),
            shown: None,
            notes: Vec::new(),
            rows: Vec::new(),
            tops: Vec::new(),
            headings: Vec::new(),
            list: PickListState::default(),
        }
    }
}

impl Apps {
    pub fn find(&self, frame: &mut Frame<'_>) {
        frame.request_focus(SEARCH);
    }

    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        let mut actions = Vec::new();
        frame.within(area, |frame| {
            let mut space = Space(area);
            self.head(frame, look, &mut space, state, &mut actions);
            by_hand(frame, look, &mut space, state, &mut actions);
            self.content(frame, look, space, state, &mut actions);
        });
        if !actions.is_empty() {
            frame.request_animation();
        }
        for action in actions {
            match action {
                Action::Again => state.look_for_apps(),
                Action::Show(show) => self.show = show,
                Action::Uninstall(at) => state.look_up_app(at),
                Action::Copy(command) => frame.copy_text(command),
            }
        }
    }

    fn head(
        &mut self,
        frame: &mut Frame<'_>,
        look: &Look,
        space: &mut Space,
        state: &State,
        actions: &mut Vec<Action>,
    ) {
        let p = &look.palette;
        let mut column = Space(space.column().0);
        column.top(16., 0.);
        // While something goes on, that's why nothing can be uninstalled.
        let record = match &state.job {
            Some(job) => format!("{}…", job.progress.title.trim_end_matches('…')),
            None => words::record(state.apps.as_deref()),
        };
        let words_width = column.0.width - CONTROL - GAP;
        let lines = frame.paragraph_lines(&record, words_width, TEXT).max(1) as f32;
        let mut line = Space(column.top(TALL + LINE * lines, GAP));
        let again = Button { label: "Look Again", icon: Some("refresh-cw"), is_icon_only: true, ..Button::default() };
        let again = Button { is_disabled: state.job.is_some() || state.is_looking_for_apps(), ..again };
        if again.show(frame, look, AGAIN, Rect { height: CONTROL, ..line.right(CONTROL, GAP) }) {
            actions.push(Action::Again);
        }
        let title = line.top(TALL, 0.);
        ui::text(frame, title, "Apps", HEADING, p.text);
        frame.paragraph(line.0, &record, p.quiet, TEXT, LINE);

        let choices = words::choices(state.apps.as_deref(), state.preferences.stale_months);
        let buttons: Vec<_> = (SHOWS..)
            .zip(&choices)
            .map(|(id, (show, label))| (id, Button { label, chosen: Some(self.show == *show), ..Button::default() }))
            .collect();
        let width = column.0.width;
        let is_wide = ui::flow_width(frame, &buttons) + GAP + SEARCH_WIDTH <= width;
        let mut ways = Space(Rect { height: f32::MAX, ..column.0 });
        if let Some(at) = ui::flow(frame, look, &mut ways, &buttons) {
            actions.push(Action::Show(choices[at].0));
        }
        let field = if is_wide {
            Space(column.top(CONTROL, GAP)).right(SEARCH_WIDTH, 0.)
        } else {
            column.top(ui::flow_height(frame, width, &buttons), 8.);
            column.top(CONTROL, GAP)
        };
        let answer = ui::search_field(frame, look, (SEARCH, CLEAR), field, "Filter apps", &mut self.search);
        let is_left = frame.focused_id() == Some(SEARCH) && frame.pressed_key(Key::Escape);
        if answer.is_cleared || is_left && !self.search.is_empty() {
            self.search.set_text("");
            frame.request_animation();
        }
        // On to what was found.
        if answer.is_submitted
            && let Some(first) = self.rows.iter().position(|row| matches!(row, Row::App(_)))
        {
            self.list.select(Some(first));
            frame.request_focus(LIST);
        }
        space.top(column.0.y - space.0.y, 0.);
    }

    /// Works the rows out again when what they show changed.
    fn refresh(&mut self, frame: &Frame<'_>, width: f32, listing: &Arc<Listing>, months: i64) {
        let query = self.search.text();
        let is_same = |shown: &Shown| {
            Arc::ptr_eq(&shown.listing, listing)
                && (shown.show, shown.months, shown.query.as_str()) == (self.show, months, query)
        };
        let is_same_list = self.shown.as_ref().is_some_and(is_same);
        if is_same_list && self.shown.as_ref().is_some_and(|shown| shown.width == width) {
            return;
        }
        let shown = Shown { listing: listing.clone(), show: self.show, query: query.to_owned(), months, width };
        self.notes = words::notes(listing, self.show);
        let mut known = HashMap::new();
        let words_width = words_width(frame, width);
        let mut top = 0.;
        (self.rows, self.tops) = (Vec::new(), vec![top]);
        let mut add = |row, height| {
            self.rows.push(row);
            top += height;
            self.tops.push(top);
        };
        for (at, note) in self.notes.iter().enumerate() {
            add(Row::Note(at), frame.paragraph_lines(note, width, TEXT).max(1) as f32 * LINE);
        }
        if !self.notes.is_empty() {
            add(Row::Room, GAP);
        }
        let apps = words::shown(&listing.programs, self.show, query, months, unix_now());
        for at in apps {
            let program = &listing.programs[at];
            let why = words::blocked(program).map_or(0, |why| {
                *known.entry(why).or_insert_with_key(|why| frame.paragraph_lines(why, words_width, TEXT).max(1))
            });
            let facts = frame.paragraph_lines(&words::facts(program), words_width, TEXT).max(1);
            let lines = 1 + facts + usize::from(!program.others.is_empty()) + why;
            add(Row::App(at), AIR * 2. + LINE * lines as f32);
        }
        add(Row::Room, MARGIN);
        self.headings = (0..self.rows.len()).filter(|&row| !matches!(self.rows[row], Row::App(_))).collect();
        self.shown = Some(shown);
        if !is_same_list {
            self.list.scroll_to_top();
            self.list.move_selection(None);
        }
    }

    fn content(&mut self, frame: &mut Frame<'_>, look: &Look, space: Space, state: &State, actions: &mut Vec<Action>) {
        let (column, months) = (space.column().0, state.preferences.stale_months);
        let Some(listing) = &state.apps else {
            return ui::text(frame, Rect { height: LINE, ..column }, words::READING, TEXT, look.palette.quiet);
        };
        self.refresh(frame, column.width, listing, months);
        if self.headings.len() == self.rows.len() {
            let title = words::nothing(Some(listing), self.show, self.search.text(), months);
            ui::empty(frame, look, column, "app-window", &title, &self.notes.join(" "));
            return;
        }
        let is_arrow = frame.pressed_key(Key::Down) || frame.pressed_key(Key::Up);
        if state.are_arrows_free && is_arrow {
            frame.request_focus(LIST);
        }
        let list = PickList {
            label: "Apps",
            height: space.0.height,
            row_height: LINE,
            count: self.rows.len(),
            tops: &self.tops,
            headings: &self.headings,
            margin: column.x - space.0.x,
            plain: true,
        };
        let is_busy = state.job.is_some() || state.is_looking_for_apps();
        let (rows, notes, mut answer) = (&self.rows, &self.notes, None);
        frame.within(space.0, |frame| {
            answer = Some(frame.pick_list(LIST, list, &mut self.list, |frame, part| match rows[part.index] {
                Row::Room => {}
                Row::Note(at) => frame.paragraph(part.bounds, &notes[at], look.palette.quiet, TEXT, LINE),
                Row::App(at) => {
                    let is_app = |row: Option<&Row>| matches!(row, Some(Row::App(_)));
                    let before = part.index.checked_sub(1).and_then(|row| rows.get(row));
                    let ends = (!is_app(before), !is_app(rows.get(part.index + 1)));
                    if app_row(frame, look, part, ends, &listing.programs[at], is_busy) {
                        actions.push(Action::Uninstall(at));
                    }
                }
            }));
        });
        let Some(answer) = answer else { return };
        if answer.changed {
            frame.request_animation();
        }
        // By key only: a double click is too easily made for this.
        if let Some(Row::App(at)) = answer.opened.filter(|_| answer.clicked.is_none()).map(|row| self.rows[row])
            && !is_busy
            && words::blocked(&listing.programs[at]).is_none()
        {
            actions.push(Action::Uninstall(at));
        }
    }
}

/// Nothing here can ask for a password for this one: what to know, and the
/// command that does the same.
fn by_hand(frame: &mut Frame<'_>, look: &Look, space: &mut Space, state: &State, actions: &mut Vec<Action>) {
    let p = &look.palette;
    let Some((text, command)) = &state.by_hand else { return };
    let mut column = Space(space.column().0);
    let inside = column.0.width - INSET * 2.;
    let height = |text: &str, width, style| frame.paragraph_lines(text, width, style).max(1) as f32 * LINE;
    let about = height(text, inside, TEXT);
    let line = height(command, inside - CONTROL - 4., MEDIUM).max(CONTROL);
    let surface = column.top(GAP * 2. + about + 4. + line, GAP);
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, GAP);
    inner.paragraph(frame, text, TEXT, p.quiet, 4.);
    let copy = Button { label: "Copy the Command", icon: Some("copy"), is_icon_only: true, ..Button::default() };
    if copy.show(frame, look, COPY, Rect { height: CONTROL, ..inner.right(CONTROL, 4.) }) {
        actions.push(Action::Copy(command.clone()));
    }
    inner.top(if line > CONTROL { 0. } else { (CONTROL - LINE) / 2. }, 0.);
    frame.paragraph(inner.0, command, p.text, MEDIUM, LINE);
    space.top(column.0.y - space.0.y, 0.);
}

// MARK: Parts of the rows

/// Only its icon where the words need the room.
fn uninstall_button(width: f32) -> Button<'static> {
    let is_icon_only = width < 520.;
    Button { label: UNINSTALL, icon: is_icon_only.then_some("trash-2"), is_icon_only, ..Button::default() }
}

fn size_width(frame: &Frame<'_>) -> f32 {
    frame.text_width("888.8 MB", SIZE).ceil() + 1.
}

/// What a row has left for its words.
fn words_width(frame: &Frame<'_>, width: f32) -> f32 {
    width - INSET * 2. - uninstall_button(width).width(frame) - size_width(frame) - BETWEEN * 2.
}

/// One surface for all of them, drawn row by row. Returns whether its
/// button was clicked.
fn app_row(
    frame: &mut Frame<'_>,
    look: &Look,
    part: PickRow,
    (is_first, is_last): (bool, bool),
    program: &Program,
    is_busy: bool,
) -> bool {
    let p = &look.palette;
    let (top, bottom) = (if is_first { 8. } else { 0. }, if is_last { 8. } else { 0. });
    let strength = if part.selected { 0.08 } else { 0. };
    frame.paint_asym_rect(part.bounds, top, bottom, p.shoal);
    frame.paint_asym_rect(part.bounds, top, bottom, p.text.opacity(strength));
    let space = Space(part.bounds).inset(INSET, 0.);
    if !is_first {
        ui::hairline(frame, look, space.0);
    }
    let mut space = space.inset(0., AIR);
    let middle = |place: Rect, height: f32| Rect { y: place.y + (place.height - height) / 2., height, ..place };

    let why = words::blocked(program);
    let button = Button { is_disabled: is_busy || why.is_some(), ..uninstall_button(part.bounds.width) };
    let place = middle(space.right(button.width(frame), BETWEEN), CONTROL);
    let id = ui::id_of("uninstall", (&program.id, program.source, &program.path));
    let is_clicked = button.in_row(frame, look, id, place);
    let place = middle(space.right(size_width(frame), BETWEEN), LINE);
    if let Some(bytes) = program.bytes {
        ui::text(frame, place, &format::bytes(bytes), SIZE, p.text);
    }
    let line = space.top(LINE, 0.);
    ui::text(frame, line, &plain(&program.name), MEDIUM, p.text);
    space.paragraph(frame, &words::facts(program), TEXT, p.quiet, 0.);
    if let Some(others) = words::others(program) {
        let line = space.top(LINE, 0.);
        ui::text(frame, line, &others, TEXT, p.quiet);
    }
    if let Some(why) = why {
        frame.paragraph(space.0, &why, p.quiet, TEXT, LINE);
    }
    is_clicked
}

#[cfg(test)]
pub mod tests {
    use ballast_core::programs::{Also, Opened, Preview};

    use super::*;

    /// Apps nothing would find: one not opened for a year, one that's open,
    /// one that has to stay, and as many more as asked for.
    pub fn listing(more: usize) -> Listing {
        let opened = |days: i64| Some(Opened { at: unix_now() - days * 86_400, from: "GNOME", is_complete: true });
        let app = |name: &str, bytes, days: Option<i64>| {
            let mut app = Program::example(name, &name.to_lowercase());
            (app.bytes, app.last_opened, app.version) = (bytes, days.and_then(opened), "2.10.36-3ubuntu0.24".into());
            app
        };
        let mut old = app("Old Editor", Some(300_000_000), Some(365));
        old.others = vec!["Help".into(), "Something else in the same package with a rather long name".into()];
        let mut open = app("Browser", Some(900_000_000), Some(0));
        open.is_open = true;
        let mut needed = app("Files", None, None);
        needed.refusal = Some("The desktop needs this one, so Ballast leaves it to the package manager to say.".into());
        let more = (0..more).map(|i| app(&format!("App {i}"), Some(1_000), Some(500)));
        Listing { programs: [old, open, needed].into_iter().chain(more).collect(), problems: Vec::new() }
    }

    pub fn preview(program: &Program, also: usize, can_ask: bool) -> Preview {
        let names: Vec<String> = (0..also).map(|i| format!("plugin-{i}")).collect();
        let confirmation = [program.package.clone()].into_iter().chain(names.clone()).collect::<Vec<_>>().join(" ");
        Preview {
            program: program.clone(),
            removes: vec![program.package.clone()],
            also: names.into_iter().map(|package| Also { package, app: None }).collect(),
            notes: vec!["Settings in your home folder stay.".into()],
            command: can_ask.then(|| vec!["pkexec".into(), "apt-get".into(), "remove".into(), confirmation.clone()]),
            by_hand: format!("sudo apt-get remove {confirmation}"),
            confirmation,
        }
    }
}
