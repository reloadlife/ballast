//! Large files with the same contents: pick which copy stays.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ballast_app::cleanup::Tick;
use ballast_app::duplicates::{self as words, COMPARING, Choices, Planned, cant_keep};
use ballast_app::engine::CleanReport;
use ballast_app::text::TRASH;
use ballast_core::duplicates::{Copy, Group, Report};
use bhoo::{Frame, Key, PickList, PickListState, PickRow, Rect, TextStyle};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MARGIN, MEDIUM, Scroller, Space, TALL, TEXT, TICK};

const LIST: u64 = 2001;
const WORKING: u64 = 2002;
const STOP: u64 = 2003;
const COMPARE: u64 = 2004;
const MOVE: u64 = 2005;
const TOOLS: u64 = 2010;

const INSET: f32 = 12.;
const BETWEEN: f32 = 8.;
/// Over and under what's in a row.
const AIR: f32 = 8.;
/// From one group to the next.
const APART: f32 = 12.;
const LATER: TextStyle = TextStyle { align: 2, ..TEXT };

/// What was found, and what's decided about it.
pub struct Copies {
    pub report: Arc<Report>,
    choices: Choices,
    /// Worked out when something changes, and not for every frame: how many
    /// copies go and what they free, and what there is to gain.
    total: (usize, i64),
    gain: i64,
}

impl Copies {
    pub fn new(report: Report) -> Self {
        let mut copies = Self { report: Arc::new(report), choices: Choices::default(), total: (0, 0), gain: 0 };
        copies.change(|_, _| {});
        copies
    }

    fn change(&mut self, change: impl FnOnce(&mut Choices, &[Group])) {
        let groups = &self.report.groups;
        change(&mut self.choices, groups);
        (self.total, self.gain) = (words::total(&self.plan()), self.choices.reclaimable(groups));
    }

    pub fn plan(&self) -> Vec<Planned> {
        self.choices.plan(&self.report.groups)
    }

    /// Takes what a cleanup removed off the list.
    pub fn took(&mut self, cleaned: &CleanReport) {
        let gone = cleaned.outcomes.iter().filter(|outcome| outcome.succeeded());
        let gone: HashSet<&str> = gone.map(|outcome| outcome.item.path.as_str()).collect();
        if self.report.groups.iter().flat_map(|group| &group.copies).any(|copy| gone.contains(copy.path.as_str())) {
            *self = Self::new(words::without(&self.report, &gone));
        }
    }
}

/// What a row of the list is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    /// What was compared.
    Details,
    /// Room between two groups, and under the last one.
    Room,
    Group(usize),
    /// This one of the group's copies.
    Copy(usize, usize),
}

/// What was clicked. Done after the frame is drawn.
enum Action {
    Compare,
    Stop,
    PickAll,
    UntickAll,
    TickGroup(usize, bool),
    Tick(usize, String, bool),
    Keep(usize, String),
    Explore(String),
    Move,
}

#[derive(Default)]
pub struct Duplicates {
    /// What the rows were made from.
    shown: Option<(Arc<Report>, f32)>,
    rows: Vec<Row>,
    tops: Vec<f32>,
    headings: Vec<usize>,
    list: PickListState,
    scroll: Scroller,
}

impl Duplicates {
    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        let mut actions = Vec::new();
        let is_comparing = state.job.as_ref().is_some_and(|job| job.progress.title == COMPARING);
        frame.within(area, |frame| match &state.copies {
            _ if is_comparing => self.working(frame, look, area, state, &mut actions),
            None => start(frame, look, area, state, &mut actions),
            Some(copies) if copies.report.groups.is_empty() => {
                nothing(frame, look, area, &copies.report, state, &mut actions);
            }
            Some(copies) => self.choosing(frame, look, area, (copies, state), &mut actions),
        });
        if !actions.is_empty() {
            frame.request_animation();
        }
        actions.into_iter().for_each(|action| act(action, state));
    }

    fn working(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &State, actions: &mut Vec<Action>) {
        let p = &look.palette;
        let Some(job) = &state.job else { return };
        self.scroll.show(frame, WORKING, area, state.are_arrows_free, |frame, mut space| {
            let surface = space.top(INSET * 2. + TALL + GAP + 4. + GAP + LINE + GAP + CONTROL, 0.);
            ui::surface(frame, look, surface);
            let mut inner = Space(surface).inset(INSET + 4., INSET);
            let line = inner.top(TALL, GAP);
            ui::text(frame, line, COMPARING, HEADING, p.text);
            let bar = inner.top(4., GAP);
            ui::progress(frame, look, bar, job.progress.fraction);
            let line = inner.top(LINE, GAP);
            ui::text(frame, line, &job.progress.detail, TEXT, p.quiet);
            let is_disabled = job.is_stopping();
            let label = if is_disabled { "Stopping…" } else { "Stop" };
            let stop = Button { label, is_disabled, ..Button::default() };
            if ui::flow(frame, look, &mut inner, &[(STOP, stop)]).is_some() {
                actions.push(Action::Stop);
            }
            space
        });
    }

    // MARK: The rows

    /// Works the rows out again when what they show changed.
    fn refresh(&mut self, frame: &Frame<'_>, width: f32, report: &Arc<Report>) {
        let is_same_list = self.shown.as_ref().is_some_and(|(shown, _)| Arc::ptr_eq(shown, report));
        if is_same_list && self.shown.as_ref().is_some_and(|(_, shown)| *shown == width) {
            return;
        }
        // A few sentences, for any number of copies.
        let mut known = HashMap::new();
        let words_width = words_width(frame, width);
        let mut top = 0.;
        (self.rows, self.tops) = (Vec::new(), vec![top]);
        let mut add = |row, height| {
            self.rows.push(row);
            top += height;
            self.tops.push(top);
        };
        add(Row::Details, frame.paragraph_lines(&words::details(report), width, TEXT).max(1) as f32 * LINE);
        for (at, group) in report.groups.iter().enumerate() {
            add(Row::Room, APART);
            add(Row::Group(at), AIR * 2. + LINE * 2.);
            for (i, copy) in group.copies.iter().enumerate() {
                let lines = cant_keep(group, copy).map_or(1, |why| {
                    *known.entry(why).or_insert_with(|| frame.paragraph_lines(why, words_width, TEXT).max(1))
                });
                add(Row::Copy(at, i), AIR * 2. + LINE + LINE * lines as f32);
            }
        }
        add(Row::Room, MARGIN);
        let is_heading = |&row: &usize| matches!(self.rows[row], Row::Details | Row::Room);
        self.headings = (0..self.rows.len()).filter(is_heading).collect();
        self.shown = Some((report.clone(), width));
        if !is_same_list {
            self.list.scroll_to_top();
            self.list.move_selection(None);
        }
    }

    fn choosing(
        &mut self,
        frame: &mut Frame<'_>,
        look: &Look,
        area: Rect,
        (copies, state): (&Copies, &State),
        actions: &mut Vec<Action>,
    ) {
        let mut space = Space(area);
        head(frame, look, &mut space, copies, state, actions);
        footer(frame, look, &mut space, copies, state, actions);
        let column = space.column().0;
        self.refresh(frame, column.width, &copies.report);

        let is_arrow = frame.pressed_key(Key::Down) || frame.pressed_key(Key::Up);
        if state.are_arrows_free && is_arrow {
            frame.request_focus(LIST);
        }
        let selected = self.list.selected().and_then(|row| self.rows.get(row)).copied();
        if frame.focused_id() == Some(LIST)
            && frame.pressed_key(Key::Character('k'))
            && let Some(Row::Copy(at, i)) = selected
        {
            actions.push(Action::Keep(at, copies.report.groups[at].copies[i].path.clone()));
        }
        let list = PickList {
            label: "Copies",
            height: space.0.height,
            row_height: LINE,
            count: self.rows.len(),
            tops: &self.tops,
            headings: &self.headings,
            margin: column.x - space.0.x,
            plain: true,
        };
        let (rows, mut answer) = (&self.rows, None);
        frame.within(space.0, |frame| {
            answer = Some(frame.pick_list(LIST, list, &mut self.list, |frame, part| {
                row(frame, look, part, (rows[part.index], rows.get(part.index + 1)), copies, actions);
            }));
        });
        let Some(answer) = answer else { return };
        if answer.changed {
            frame.request_animation();
        }
        if let Some(Row::Copy(at, i)) = answer.opened.map(|row| self.rows[row]) {
            actions.push(Action::Explore(copies.report.groups[at].copies[i].path.clone()));
        }
        match answer.toggled.map(|row| self.rows[row]) {
            Some(Row::Group(at)) => {
                let tick = copies.choices.tick(at, &copies.report.groups[at]);
                actions.push(Action::TickGroup(at, tick != Some(Tick::On)));
            }
            Some(Row::Copy(at, i)) => {
                let path = &copies.report.groups[at].copies[i].path;
                actions.push(Action::Tick(at, path.clone(), !copies.choices.goes(at, path)));
            }
            _ => {}
        }
    }
}

fn act(action: Action, state: &mut State) {
    let change = |state: &mut State, change: &dyn Fn(&mut Choices, &[Group])| {
        if let Some(copies) = &mut state.copies {
            copies.change(change);
        }
    };
    match action {
        Action::Compare => state.compare_files(),
        Action::Stop => state.stop(),
        Action::PickAll => change(state, &|choices, groups| choices.pick_all(groups)),
        Action::UntickAll => change(state, &|choices, _| choices.clear()),
        Action::TickGroup(at, goes) => change(state, &|choices, groups| choices.set_group(at, &groups[at], goes)),
        Action::Tick(at, path, goes) => change(state, &|choices, groups| choices.set(at, &groups[at], &path, goes)),
        Action::Keep(at, path) => change(state, &|choices, groups| choices.keep(at, &groups[at], &path)),
        Action::Explore(path) => state.show_in_explorer(path),
        Action::Move => state.check_copies(),
    }
}

// MARK: Without a list

fn start(frame: &mut Frame<'_>, look: &Look, area: Rect, state: &State, actions: &mut Vec<Action>) {
    let compare = Button { label: "Compare Large Files", is_primary: true, ..Button::default() };
    plain(frame, look, area, state, ("copy-check", words::FIND, words::FIND_NOTE), compare, actions);
}

fn nothing(frame: &mut Frame<'_>, look: &Look, area: Rect, report: &Report, state: &State, actions: &mut Vec<Action>) {
    let again = Button { label: "Compare Again", ..Button::default() };
    plain(frame, look, area, state, ("circle-check", words::NONE, &words::none(report)), again, actions);
}

fn plain(
    frame: &mut Frame<'_>,
    look: &Look,
    area: Rect,
    state: &State,
    (icon, title, note): (&str, &str, &str),
    button: Button<'_>,
    actions: &mut Vec<Action>,
) {
    let under = ui::empty(frame, look, Space(area).column().0, icon, title, note);
    let button = Button { is_disabled: state.job.is_some(), ..button };
    let width = button.width(frame);
    if button.show(frame, look, COMPARE, ui::centered(Rect { height: CONTROL, ..under }, width)) {
        actions.push(Action::Compare);
    }
}

// MARK: Around the list

fn head(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    copies: &Copies,
    state: &State,
    actions: &mut Vec<Action>,
) {
    let title = words::headline(copies.report.groups.len(), copies.gain);
    let all =
        Button { label: "Tick All Other Copies", hint: "Ticks every copy but the one that stays", ..Button::default() };
    let none = Button { label: "Untick All", is_disabled: copies.total.0 == 0, ..Button::default() };
    let (icon, is_disabled) = (Some("refresh-cw"), state.job.is_some());
    let again = Button { label: "Compare Again", icon, is_icon_only: true, is_disabled, ..Button::default() };
    let tools = [(TOOLS, all), (TOOLS + 1, none), (TOOLS + 2, again)];
    let side = ui::flow_width(frame, &tools) + 1.;

    let mut column = Space(space.column().0);
    column.top(16., 0.);
    let is_wide = column.0.width - side - GAP >= frame.text_width(&title, HEADING);
    let mut line = Space(column.top(if is_wide { CONTROL } else { TALL }, BETWEEN));
    let mut right = Space(line.right(if is_wide { side } else { 0. }, 0.));
    ui::text(frame, line.0, &title, HEADING, look.palette.text);
    let flow = if is_wide { &mut right } else { &mut column };
    actions.extend(ui::flow(frame, look, flow, &tools).map(|tool| match tool {
        0 => Action::PickAll,
        1 => Action::UntickAll,
        _ => Action::Compare,
    }));
    space.top(column.0.y - space.0.y, 0.);
}

fn footer(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    copies: &Copies,
    state: &State,
    actions: &mut Vec<Action>,
) {
    let bar = space.bottom(CONTROL + GAP * 2. + 1., 0.);
    ui::hairline(frame, look, bar);
    let mut line = Space(Rect { y: bar.y + 1. + GAP, height: CONTROL, ..bar }).column();
    let label = format!("Move to {TRASH}…");
    let is_disabled = copies.total.0 == 0 || state.job.is_some() || state.settings_error.is_some();
    let go = Button { label: &label, is_primary: true, is_disabled, ..Button::default() };
    let width = go.width(frame);
    if go.show(frame, look, MOVE, line.right(width, GAP)) {
        actions.push(Action::Move);
    }
    ui::text(frame, line.0, &words::summary(copies.total), HEADING, look.palette.text);
}

// MARK: Parts of the rows

const KEEP: Button<'_> = Button {
    label: "Keep This One",
    icon: None,
    is_icon_only: false,
    is_link: true,
    is_primary: false,
    is_destructive: false,
    chosen: None,
    is_disabled: false,
    hint: "Keep this copy instead (K)",
};

/// What a row has left for where a copy is.
fn words_width(frame: &Frame<'_>, width: f32) -> f32 {
    width - INSET * 2. - TICK - CONTROL - KEEP.width(frame) - BETWEEN * 3.
}

/// One surface for each group, drawn row by row.
fn row(
    frame: &mut Frame<'_>,
    look: &Look,
    part: PickRow,
    (row, next): (Row, Option<&Row>),
    copies: &Copies,
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    let space = Space(part.bounds);
    let (top, bottom) = match row {
        Row::Room => return,
        Row::Details => {
            return frame.paragraph(space.0, &words::details(&copies.report), p.quiet, TEXT, LINE);
        }
        Row::Group(_) => (8., 0.),
        Row::Copy(..) => (0., if matches!(next, Some(Row::Copy(..))) { 0. } else { 8. }),
    };
    let strength = if part.selected { 0.08 } else { 0. };
    frame.paint_asym_rect(space.0, top, bottom, p.shoal);
    frame.paint_asym_rect(space.0, top, bottom, p.text.opacity(strength));
    let space = space.inset(INSET, 0.);
    match row {
        Row::Group(at) => group_row(frame, look, space.inset(0., AIR), at, copies, actions),
        Row::Copy(at, i) => {
            ui::hairline(frame, look, space.0);
            copy_row(frame, look, space.inset(0., AIR), (at, i), copies, actions);
        }
        Row::Details | Row::Room => {}
    }
}

fn group_row(
    frame: &mut Frame<'_>,
    look: &Look,
    mut space: Space,
    at: usize,
    copies: &Copies,
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    let group = &copies.report.groups[at];
    let square = middle(space.left(TICK, BETWEEN), TICK);
    if let Some(tick) = copies.choices.tick(at, group) {
        let label = format!("All other copies of {}", words::name(group));
        if ui::tick_box(frame, look, ui::id_of("group", &group.hash), square, &label, tick, false) {
            actions.push(Action::TickGroup(at, tick != Tick::On));
        }
    }
    let gain = copies.choices.gain(at, group);
    let width = frame.text_width(&gain, LATER).ceil() + 1.;
    let right = middle(space.right(width, GAP), LINE);
    ui::text(frame, right, &gain, LATER, p.quiet);
    let line = space.top(LINE, 0.);
    let name = ui::shortened_in_the_middle(frame, words::name(group), line.width, MEDIUM);
    ui::text(frame, line, &name, MEDIUM, p.text);
    ui::text(frame, space.0, &words::count(group), TEXT, p.quiet);
}

fn copy_row(
    frame: &mut Frame<'_>,
    look: &Look,
    mut space: Space,
    (at, i): (usize, usize),
    copies: &Copies,
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    let (group, choices) = (&copies.report.groups[at], &copies.choices);
    let copy: &Copy = &group.copies[i];
    let id = |what: &str| ui::id_of(what, &copy.path);
    let square = middle(space.left(TICK, BETWEEN), TICK);
    if choices.can_go(at, group, copy) {
        let goes = choices.goes(at, &copy.path);
        let (tick, label) = (if goes { Tick::On } else { Tick::Off }, format!("Remove {}", copy.path));
        if ui::tick_box(frame, look, id("remove"), square, &label, tick, false) {
            actions.push(Action::Tick(at, copy.path.clone(), !goes));
        }
    }
    let button = middle(space.right(CONTROL, BETWEEN), CONTROL);
    let (label, icon) = ("Show in Explorer", Some("folder-tree"));
    let way = Button { label, icon, is_icon_only: true, ..Button::default() };
    if way.in_row(frame, look, id("explore"), button) {
        actions.push(Action::Explore(copy.path.clone()));
    }
    let width = KEEP.width(frame);
    let right = middle(space.right(width, BETWEEN), CONTROL);
    if choices.kept(at, group) == Some(copy.path.as_str()) {
        let stays = frame.text_width("Stays", MEDIUM).ceil() + 1.;
        let mut right = Space(right);
        let words = right.right(stays + 4., 6.);
        let mark = right.right(15., 0.);
        ui::icon(frame, "check", mark, 15., p.depth[4]);
        ui::text(frame, words, "Stays", MEDIUM, p.text);
    } else {
        let keep = Button { is_disabled: cant_keep(group, copy).is_some(), ..KEEP };
        if keep.in_row(frame, look, id("keep"), right) {
            actions.push(Action::Keep(at, copy.path.clone()));
        }
    }
    let line = space.top(LINE, 0.);
    let place = ui::shortened_in_the_middle(frame, &words::place(group, copy), line.width, TEXT);
    ui::text(frame, line, &place, TEXT, p.text);
    let note = choices.note(at, group, copy);
    if space.0.height > LINE {
        frame.paragraph(space.0, &note, p.quiet, TEXT, LINE);
    } else {
        ui::text(frame, space.0, &note, TEXT, p.quiet);
    }
}

fn middle(place: Rect, height: f32) -> Rect {
    Rect { y: place.y + (place.height - height) / 2., height, ..place }
}

#[cfg(test)]
pub mod tests {
    use ballast_core::duplicates::Stamp;

    use super::*;

    /// Files that were never there: `/h/<group>/…`, and in the last group
    /// every copy is where a cleanup may take it.
    pub fn found(groups: usize) -> Report {
        // Of any file: nothing looks at these again.
        let file = ballast_core::paths::from_native(&std::env::current_exe().unwrap()).unwrap();
        let mut stamp = Stamp::of(&file).unwrap();
        stamp.identity.links = 1;
        let long = "in a folder with a name that is longer than any window is wide, and then some more of it";
        let group = |at: usize| {
            let is_last = at + 1 == groups;
            let places =
                [format!("/h/{at}/a/film.mov"), format!("/h/{at}/{long}/film.mov"), format!("/h/{at}/.Trash/film.mov")];
            let copy = |(i, path): (usize, String)| Copy {
                path,
                bytes: 5_000_000,
                modified: 1_700_000_000 + i as i64,
                sharing: None,
                may_be_cleaned: is_last,
                stamp,
            };
            let copies = places.into_iter().enumerate().map(copy).collect();
            Group::new(copies, 5_000_000, at.to_string(), "/h")
        };
        Report { groups: (0..groups).map(group).collect(), checked: 300, protected_files: 12, ..Report::default() }
    }
}
