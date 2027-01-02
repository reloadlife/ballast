//! Snapshots other tools made, what they take, and removing them through the
//! tool that made each. Asked for when the page is first opened, after a
//! removal and on a click.

use std::collections::HashMap;
use std::sync::Arc;

use ballast_app::cleanup::Tick;
use ballast_app::snapshots::{self as words, Ticked};
use ballast_app::text;
use ballast_core::snapshots::{self, Snapshot, Step, Survey};
use ballast_core::text::plain;
use ballast_core::{format, platform};
use bhoo::{Frame, Key, PickList, PickListState, PickRow, Rect, TextStyle};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MARGIN, MEDIUM, Scroller, Space, TALL, TEXT, TICK};

const LIST: u64 = 2400;
const PLAIN: u64 = 2401;
const STOP: u64 = 2402;
const REMOVE: u64 = 2403;
const BY_HAND: u64 = 2404;
const TOOLS: u64 = 2410;

const INSET: f32 = 12.;
const BETWEEN: f32 = 8.;
/// Above and below what a row says.
const AIR: f32 = 10.;
const MARK: f32 = 18.;
/// With less than this, a snapshot's id is on a line of its own.
const WIDE: f32 = 620.;
const SIZE: TextStyle = TextStyle { align: 2, ..MEDIUM };

// MARK: What there is

/// What was found, and which of it is ticked.
pub struct Snapshots {
    survey: Arc<Survey>,
    /// Whether any says what it takes.
    has_sizes: bool,
    ticked: Ticked,
    /// What would go, oldest first.
    pub steps: Vec<Step>,
    /// The command that came with the app, for an administrator.
    command: String,
    /// What removes the same, where the app itself may not.
    by_hand: Option<String>,
    /// What shows the rest. None for an administrator, who sees it.
    show_all: Option<String>,
}

impl Snapshots {
    pub fn new(survey: Survey) -> Self {
        let command = text::command();
        let show_all = (!platform::is_administrator()).then(|| text::as_administrator(&command, &["snapshots"]));
        let (ticked, steps) = (Ticked::default(), Vec::new());
        let has_sizes = survey.snapshots.iter().any(|snapshot| snapshot.bytes.is_some());
        Self { survey: Arc::new(survey), has_sizes, ticked, steps, command, by_hand: None, show_all }
    }

    fn change(&mut self, change: impl FnOnce(&mut Ticked, &Survey)) {
        change(&mut self.ticked, &self.survey);
        self.steps = self.ticked.steps(&self.survey).unwrap_or_default();
        self.by_hand = snapshots::need_administrator(&self.steps).then(|| words::by_hand(&self.command, &self.steps));
    }

    fn can_remove_any(&self) -> bool {
        self.survey.snapshots.iter().any(Snapshot::can_remove)
    }
}

// MARK: The page

enum Action {
    LookAgain,
    OneOlder,
    UntickAll,
    Turn(usize),
    Copy(String),
    Ask,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    /// Empty, between two surfaces and after the last.
    Room,
    /// What all snapshots of a place take.
    Taken(usize),
    Unread(usize),
    ShowAll,
    Snapshot(usize),
}

impl Row {
    /// Whether the two are on one surface.
    fn goes_with(self, other: Option<&Self>) -> bool {
        use Row::{Room, ShowAll, Snapshot, Taken, Unread};
        match (self, other) {
            (Room, _) | (_, None | Some(Room)) => false,
            (Taken(_), Some(Taken(_))) | (Snapshot(_), Some(Snapshot(_))) => true,
            (Unread(_) | ShowAll, Some(Unread(_) | ShowAll)) => true,
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct Page {
    rows: Vec<Row>,
    tops: Vec<f32>,
    headings: Vec<usize>,
    /// What the rows are of, and for which width.
    shown: Option<(Arc<Survey>, f32)>,
    list: PickListState,
    scroll: Scroller,
}

impl Page {
    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        let mut actions = Vec::new();
        let removing = state.job.as_ref().filter(|job| job.progress.title == words::REMOVING);
        frame.within(area, |frame| {
            let mut space = Space(area);
            head(frame, look, &mut space, state, &mut actions);
            match &state.snapshots {
                _ if let Some(job) = removing => {
                    let mut space = space.column();
                    if ui::working(frame, look, &mut space, STOP, &job.progress, job.is_stopping()) {
                        actions.push(Action::Stop);
                    }
                }
                None => {
                    let mut space = space.column();
                    let surface = space.top(LINE + INSET * 2., 0.);
                    ui::surface(frame, look, surface);
                    ui::text(frame, Space(surface).inset(INSET, INSET).0, words::LOOKING, TEXT, look.palette.quiet);
                }
                Some(found) if found.survey.snapshots.is_empty() && found.survey.unread.is_empty() => {
                    ui::empty(frame, look, space.column().0, "camera", words::NONE, words::NONE_NOTE);
                }
                Some(found) => self.list(frame, look, space, (found, state), &mut actions),
            }
        });
        if !actions.is_empty() {
            frame.request_animation();
        }
        for action in actions {
            let change = |state: &mut State, change: &dyn Fn(&mut Ticked, &Survey)| {
                if let Some(found) = &mut state.snapshots {
                    found.change(change);
                }
            };
            match action {
                Action::LookAgain => state.look_for_snapshots(),
                Action::OneOlder => change(state, &|ticked, survey| ticked.one_older(survey)),
                Action::UntickAll => change(state, &|ticked, _| ticked.clear()),
                Action::Turn(at) => change(state, &|ticked, survey| {
                    let snapshot = &survey.snapshots[at];
                    if snapshot.can_remove() {
                        ticked.turn(snapshot, !ticked.has(snapshot));
                    }
                }),
                Action::Copy(command) => frame.copy_text(command),
                Action::Ask => state.ask_to_thin(),
                Action::Stop => state.stop(),
            }
        }
    }

    /// Works the rows out again when what they show changed.
    fn refresh(&mut self, frame: &Frame<'_>, width: f32, found: &Snapshots) {
        let survey = &found.survey;
        let is_same_list = self.shown.as_ref().is_some_and(|(shown, _)| Arc::ptr_eq(shown, survey));
        if is_same_list && self.shown.as_ref().is_some_and(|(_, shown)| *shown == width) {
            return;
        }
        let mut top = 0.;
        (self.rows, self.tops) = (Vec::new(), vec![top]);
        let mut add = |row, height| {
            self.rows.push(row);
            top += height;
            self.tops.push(top);
        };
        let lines = |text: &str, width| frame.paragraph_lines(text, width, TEXT).max(1) as f32 * LINE;
        let inner = width - INSET * 2.;
        for (at, place) in survey.space.iter().enumerate() {
            let (figure, notes) = words::space(place);
            let words = inner - MARK - GAP - figure_width(frame, &figure) - GAP;
            add(Row::Taken(at), AIR * 2. + LINE + notes.iter().map(|note| lines(note, words)).sum::<f32>());
        }
        if !survey.space.is_empty() {
            add(Row::Room, GAP);
        }
        for (at, unread) in survey.unread.iter().enumerate() {
            let command = unread.command.as_ref().map_or(0., |line| ui::command_height(frame, inner, &plain(line)));
            add(Row::Unread(at), AIR * 2. + lines(&words::unread(unread), inner) + command);
        }
        if let Some(line) = found.show_all.as_ref().filter(|_| !survey.unread.is_empty()) {
            let height = lines(words::SHOW_ALL, inner) + ui::command_height(frame, inner, line);
            add(Row::ShowAll, AIR * 2. + height);
        }
        if !survey.unread.is_empty() {
            add(Row::Room, GAP);
        }
        // A few sentences, for any number of snapshots.
        let mut known = HashMap::new();
        let (words, facts) = (words_width(frame, width, found.has_sizes), if width >= WIDE { LINE } else { LINE * 2. });
        for (at, snapshot) in survey.snapshots.iter().enumerate() {
            let why = words::stays(snapshot);
            let why = why.map_or(0., |why| *known.entry(why).or_insert_with_key(|why| lines(why, words)));
            add(Row::Snapshot(at), AIR * 2. + LINE + facts + why);
        }
        add(Row::Room, MARGIN - GAP);
        self.headings = (0..self.rows.len()).filter(|&row| !matches!(self.rows[row], Row::Snapshot(_))).collect();
        self.shown = Some((survey.clone(), width));
        if !is_same_list {
            self.list.scroll_to_top();
            self.list.move_selection(None);
            self.scroll.rewind();
        }
    }

    fn list(
        &mut self,
        frame: &mut Frame<'_>,
        look: &Look,
        mut space: Space,
        (found, state): (&Snapshots, &State),
        actions: &mut Vec<Action>,
    ) {
        if found.can_remove_any() {
            footer(frame, look, &mut space, found, state, actions);
        }
        let column = space.column().0;
        self.refresh(frame, column.width, found);
        let (rows, tops) = (&self.rows, &self.tops);
        let is_busy = state.job.is_some();
        let mut draw = |frame: &mut Frame<'_>, part: PickRow| {
            let (at, before) = (part.index, part.index.checked_sub(1));
            let ends = [before.and_then(|at| rows.get(at)), rows.get(at + 1)].map(|row| !rows[at].goes_with(row));
            row(frame, look, part, (rows[at], ends), (found, is_busy), actions);
        };
        // There's nothing to choose from: the keys only scroll.
        if found.survey.snapshots.is_empty() {
            self.scroll.roll(frame, PLAIN, space.0, (0., state.are_arrows_free), |frame, mut space| {
                let top = space.0.y;
                for (index, edge) in tops.windows(2).enumerate() {
                    let bounds = Rect { y: top + edge[0], height: edge[1] - edge[0], ..column };
                    draw(frame, PickRow { index, bounds, selected: false, hovered: false });
                }
                space.top(tops.last().copied().unwrap_or(0.), 0.);
                space
            });
            return;
        }
        let is_arrow = frame.pressed_key(Key::Down) || frame.pressed_key(Key::Up);
        if state.are_arrows_free && is_arrow {
            frame.request_focus(LIST);
        }
        let list = PickList {
            label: "Snapshots",
            height: space.0.height,
            row_height: LINE,
            count: rows.len(),
            tops,
            headings: &self.headings,
            margin: column.x - space.0.x,
            plain: true,
        };
        let mut answer = None;
        frame.within(space.0, |frame| answer = Some(frame.pick_list(LIST, list, &mut self.list, draw)));
        let Some(answer) = answer else { return };
        if answer.changed {
            // Back at the first one, what stands above them shows too.
            let first = rows.iter().position(|row| matches!(row, Row::Snapshot(_)));
            if first.is_some_and(|row| self.list.selected() == Some(row) && tops[row + 1] <= space.0.height) {
                self.list.scroll_to_top();
            }
            frame.request_animation();
        }
        if let Some(Row::Snapshot(at)) = answer.toggled.filter(|_| !is_busy).map(|row| rows[row]) {
            actions.push(Action::Turn(at));
        }
    }
}

// MARK: Around the list

fn head(frame: &mut Frame<'_>, look: &Look, space: &mut Space, state: &State, actions: &mut Vec<Action>) {
    let (p, found) = (&look.palette, state.snapshots.as_ref());
    let title = words::headline(found.map_or(0, |found| found.survey.snapshots.len()));
    let is_busy = state.job.is_some();
    let button = Button { is_disabled: is_busy, ..Button::default() };
    let older = Button { label: words::ONE_OLDER, hint: words::ONE_OLDER_HINT, ..button };
    let is_disabled = is_busy || found.is_none_or(|found| found.steps.is_empty());
    let none = Button { label: "Untick All", is_disabled, ..button };
    let is_disabled = is_busy || found.is_none();
    let again = Button { label: "Look Again", icon: Some("refresh-cw"), is_icon_only: true, is_disabled, ..button };
    let all = [(TOOLS, older), (TOOLS + 1, none), (TOOLS + 2, again)];
    let tools = if found.is_some_and(Snapshots::can_remove_any) { &all[..] } else { &all[2..] };
    let side = ui::flow_width(frame, tools) + 1.;

    let mut column = Space(space.column().0);
    column.top(MARGIN, 0.);
    let is_wide = column.0.width - side - GAP >= frame.text_width(words::NOTE, TEXT) || tools.len() == 1;
    let mut line = column;
    let mut right = Space(Rect { height: CONTROL, ..line.right(if is_wide { side } else { 0. }, GAP) });
    let place = line.top(TALL, 0.);
    ui::text(frame, place, &title, HEADING, p.text);
    line.paragraph(frame, words::NOTE, TEXT, p.quiet, GAP);
    column.top(line.0.y - column.0.y, 0.);
    let flow = if is_wide { &mut right } else { &mut column };
    let clicked = ui::flow(frame, look, flow, tools).map(|at| at + all.len() - tools.len());
    actions.extend(clicked.map(|tool| match tool {
        0 => Action::OneOlder,
        1 => Action::UntickAll,
        _ => Action::LookAgain,
    }));
    space.top(column.0.y - space.0.y, 0.);
}

/// What's ticked, and removing it, or what an administrator does instead.
fn footer(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    found: &Snapshots,
    state: &State,
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    let width = space.column().0.width;
    let about = frame.paragraph_lines(words::BY_HAND, width, TEXT).max(1) as f32 * LINE;
    let height = if found.by_hand.is_some() { TALL + about + CONTROL } else { CONTROL };
    let bar = space.bottom(height + GAP * 2. + 1., 0.);
    ui::hairline(frame, look, bar);
    let mut inner = Space(Rect { y: bar.y + 1. + GAP, height, ..bar }).column();
    let summary = words::summary(&found.steps);
    if let Some(command) = &found.by_hand {
        let line = inner.top(TALL, 0.);
        ui::text(frame, line, &summary, HEADING, p.text);
        inner.paragraph(frame, words::BY_HAND, TEXT, p.quiet, 0.);
        // With many of them it's longer than any window. All of it is copied.
        let shown = ui::shortened_in_the_middle(frame, command, inner.0.width - CONTROL - 8., MEDIUM);
        if ui::command(frame, look, &mut inner, BY_HAND, &shown) {
            actions.push(Action::Copy(command.clone()));
        }
        return;
    }
    let is_disabled = found.steps.is_empty() || state.job.is_some();
    let go = Button { label: "Remove…", is_primary: true, is_disabled, ..Button::default() };
    let width = go.width(frame);
    if go.show(frame, look, REMOVE, inner.right(width, GAP)) {
        actions.push(Action::Ask);
    }
    ui::text(frame, inner.0, &summary, HEADING, p.text);
}

// MARK: Parts of the rows

fn figure_width(frame: &Frame<'_>, figure: &str) -> f32 {
    frame.text_width(figure, SIZE).ceil() + 1.
}

/// What a snapshot's row has left for its words. They all end at one edge.
fn words_width(frame: &Frame<'_>, width: f32, has_sizes: bool) -> f32 {
    let size = if has_sizes { figure_width(frame, "888.88 MB") + GAP } else { 0. };
    width - INSET * 2. - TICK - BETWEEN - size
}

fn row(
    frame: &mut Frame<'_>,
    look: &Look,
    part: PickRow,
    (row, [is_first, is_last]): (Row, [bool; 2]),
    (found, is_busy): (&Snapshots, bool),
    actions: &mut Vec<Action>,
) {
    if row == Row::Room {
        return;
    }
    let p = &look.palette;
    let (top, bottom) = (if is_first { 8. } else { 0. }, if is_last { 8. } else { 0. });
    frame.paint_asym_rect(part.bounds, top, bottom, p.shoal);
    if part.selected {
        frame.paint_asym_rect(part.bounds, top, bottom, p.text.opacity(0.08));
    }
    let mut space = Space(part.bounds).inset(INSET, 0.);
    if !is_first && !matches!(row, Row::Unread(_) | Row::ShowAll) {
        ui::hairline(frame, look, space.0);
    }
    space = space.inset(0., AIR);
    let mut line = |frame: &mut Frame<'_>, space: &mut Space, what: &str, command: &str| {
        if ui::command(frame, look, space, ui::id_of(what, command), command) {
            actions.push(Action::Copy(command.to_owned()));
        }
    };
    match row {
        Row::Room => {}
        Row::Taken(at) => {
            let place = &found.survey.space[at];
            let (figure, notes) = words::space(place);
            let mark = Rect { height: LINE, ..space.left(MARK, GAP) };
            ui::icon(frame, "hard-drive", mark, MARK, p.depth[3]);
            let right = Rect { height: LINE, ..space.right(figure_width(frame, &figure), GAP) };
            ui::text(frame, right, &figure, SIZE, p.text);
            let top = space.top(LINE, 0.);
            ui::text(frame, top, &words::place(place), MEDIUM, p.text);
            notes.iter().for_each(|note| space.paragraph(frame, note, TEXT, p.quiet, 0.));
        }
        Row::Unread(at) => {
            let unread = &found.survey.unread[at];
            space.paragraph(frame, &words::unread(unread), TEXT, p.quiet, 0.);
            if let Some(command) = &unread.command {
                line(frame, &mut space, "unread", &plain(command));
            }
        }
        Row::ShowAll => {
            space.paragraph(frame, words::SHOW_ALL, TEXT, p.quiet, 0.);
            if let Some(command) = &found.show_all {
                line(frame, &mut space, "all", command);
            }
        }
        Row::Snapshot(at) => {
            if snapshot_row(frame, look, space, found, at, is_busy) {
                actions.push(Action::Turn(at));
            }
        }
    }
}

/// Whether its box was clicked.
fn snapshot_row(
    frame: &mut Frame<'_>,
    look: &Look,
    mut space: Space,
    found: &Snapshots,
    at: usize,
    is_busy: bool,
) -> bool {
    let p = &look.palette;
    let snapshot = &found.survey.snapshots[at];
    let title = words::title(snapshot);
    let is_wide = space.0.width + INSET * 2. >= WIDE;
    let width = words_width(frame, space.0.width + INSET * 2., found.has_sizes);
    let mark = Rect { y: space.0.y - (TICK - LINE) / 2., height: TICK, ..space.left(TICK, BETWEEN) };
    let mut is_clicked = false;
    if snapshot.can_remove() {
        let tick = if found.ticked.has(snapshot) { Tick::On } else { Tick::Off };
        // Two can be called the same.
        let label = format!("{title}, {}", words::facts(snapshot));
        is_clicked = ui::tick_box(frame, look, ui::id_of("snapshot", &snapshot.id), mark, &label, tick, false);
    } else {
        ui::icon(frame, "lock", mark, 15., p.quiet);
    }
    if let Some(bytes) = snapshot.bytes {
        let side = Rect { height: LINE, ..space.0 };
        ui::text(frame, side, &format::bytes(bytes), SIZE, p.text);
    }
    space.0.width = width;
    let line = space.top(LINE, 0.);
    ui::text(frame, line, &title, MEDIUM, p.text);
    let facts = if is_wide { vec![words::facts(snapshot)] } else { vec![words::made(snapshot), plain(&snapshot.id)] };
    for fact in facts {
        let line = space.top(LINE, 0.);
        let fact = ui::shortened_in_the_middle(frame, &fact, line.width, TEXT);
        ui::text(frame, line, &fact, TEXT, p.quiet);
    }
    if let Some(why) = words::stays(snapshot) {
        space.paragraph(frame, &why, TEXT, p.quiet, 0.);
    }
    is_clicked && !is_busy
}

#[cfg(test)]
pub mod tests {
    use ballast_core::snapshots::{Space as Taken, Tool, Unread};

    use super::*;

    /// Made up, oldest first. The second and third are a pair, and the
    /// newest stays. As an administrator sees them, unless `by_hand` is set.
    pub fn found(count: usize) -> Snapshots {
        let of = |at: usize| {
            let mut made = Snapshot::example(&format!("snapper:root:{at}"), "/");
            (made.note, made.bytes) = (format!("before update {at}"), Some(10_000_000));
            made.pair =
                [(1, 2), (2, 1)].into_iter().find(|(one, _)| *one == at).map(|(_, two)| format!("snapper:root:{two}"));
            made.kept = (at + 1 == count)
                .then(|| "It's the newest one, and the one to go back to when something goes wrong.".into());
            made
        };
        let taken = Taken {
            place: "/".into(),
            bytes: Some(3_000_000_000),
            at_least: true,
            limit: None,
            note: Some("What several of them share isn't counted, so more than this can come back.".into()),
            on_startup_disk: true,
        };
        let command = Some("sudo zfs list -t snapshot".into());
        let unread = Unread { tool: Tool::ZfsAutoSnapshot, why: "Only an administrator sees them.".into(), command };
        let survey = Survey { snapshots: (0..count).map(of).collect(), space: vec![taken], unread: vec![unread] };
        Snapshots { show_all: Some("sudo ballast snapshots".into()), ..Snapshots::new(survey) }
    }

    pub fn none() -> Snapshots {
        Snapshots::new(Survey::default())
    }

    pub fn for_an_administrator(found: &mut Snapshots) {
        found.by_hand = None;
    }

    pub fn for_anyone_else(found: &mut Snapshots) {
        found.by_hand = Some(words::by_hand("ballast", &found.steps));
    }
}
