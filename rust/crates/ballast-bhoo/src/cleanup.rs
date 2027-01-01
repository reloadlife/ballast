//! Everything that can go, on one page: tick, clean, see what came back.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use ballast_app::cleanup::{self, Filter, Line, Tick, View};
use ballast_app::consequences::Consequences;
use ballast_app::engine::{Loaded, Place};
use ballast_app::report::{restored, told};
use ballast_app::text::{self, TRASH, plural};
use ballast_core::artifacts::ArtifactKind;
use ballast_core::cleaner::{Outcome, PlanItem};
use ballast_core::format;
use bhoo::{ControlOptions, Frame, Key, PickList, PickListState, PickRow, PointerShape, Rect, TextEditor, TextStyle};

use crate::state::{Job, PageId, State};
use crate::ui::{
    self, BOLD, Button, CONTROL, GAP, HEADING, HERO, LINE, Look, MARGIN, MEDIUM, Scroller, Space, TALL, TEXT, TICK,
};

const SEARCH: u64 = 1001;
const CLEAR: u64 = 1002;
const LIST: u64 = 1003;
const EVERYTHING: u64 = 1004;
const WORKING: u64 = 1005;
const RESULT: u64 = 1006;
const FILTERS: u64 = 1010;
const TOOLS: u64 = 1020;
const WAYS: u64 = 1030;
const CLEAN: u64 = 1040;
const STOP: u64 = 1041;
const AFTER: u64 = 1050;

/// Inside a surface, to its sides, and between the parts of a row.
const INSET: f32 = 12.;
const BETWEEN: f32 = 8.;
/// Over and under what's in a row.
const AIR: f32 = 8.;
const VERDICT: f32 = 17.;
/// Sizes end on one edge.
const SIZE: TextStyle = TextStyle { align: 2, ..MEDIUM };

/// What a row of the list is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    /// Over what was added by hand.
    Head,
    Picked(usize),
    /// One of the lines.
    Line(usize),
    /// Room under the last section.
    End,
}

/// What a row is of, wherever it is now.
#[derive(Debug, Clone, PartialEq)]
enum Subject {
    Head,
    Item(String),
    Fold(ArtifactKind),
}

/// What was clicked. Done after the frame is drawn.
enum Action {
    Show(View),
    TickSafe,
    UntickAll,
    Measure,
    CheckAgain,
    Tick(Vec<PlanItem>, bool),
    Fold(ArtifactKind),
    Unpick(String),
    UnpickAll,
    Explore(String),
    Permanently(bool),
    Clean,
    Stop,
    Done,
    PutBack(String),
    EmptyTrash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Choosing,
    Working,
    Result,
}

/// What the rows were made from.
struct Shown {
    loaded: Option<Arc<Loaded>>,
    view: View,
    picked: Vec<String>,
    width: f32,
}

#[derive(Default)]
pub struct CleanUp {
    search: TextEditor,
    shown: Option<Shown>,
    lines: Vec<Line>,
    rows: Vec<Row>,
    tops: Vec<f32>,
    headings: Vec<usize>,
    list: PickListState,
    scroll: Scroller,
    mode: Mode,
}

impl CleanUp {
    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        let mode = match (state.is_changing_files(), &state.report) {
            (true, _) => Mode::Working,
            (false, Some(_)) => Mode::Result,
            (false, None) => Mode::Choosing,
        };
        if mode != self.mode {
            self.mode = mode;
            self.scroll.rewind();
        }
        let mut actions = Vec::new();
        frame.within(area, |frame| match mode {
            Mode::Working => self.working(frame, look, area, state, &mut actions),
            Mode::Result => self.result(frame, look, area, state, &mut actions),
            Mode::Choosing => self.choosing(frame, look, area, state, &mut actions),
        });
        if !actions.is_empty() {
            frame.request_animation();
        }
        actions.into_iter().for_each(|action| self.act(action, state));
    }

    /// Ctrl+F.
    pub fn find(&self, frame: &mut Frame<'_>, state: &State) {
        if !state.is_changing_files() && state.report.is_none() {
            frame.request_focus(SEARCH);
        }
    }

    fn act(&mut self, action: Action, state: &mut State) {
        match action {
            Action::Show(view) => {
                if view.query.is_empty() {
                    self.search.set_text("");
                }
                state.view = view;
            }
            Action::TickSafe => state.change_plan(|plan, list| plan.tick_safe(list)),
            Action::UntickAll => state.change_plan(|plan, list| plan.untick_all(list)),
            Action::Measure => state.measure(),
            Action::CheckAgain => state.reload(true),
            Action::Tick(items, on) => state.change_plan(|plan, list| plan.tick(&items, on, list)),
            Action::Fold(kind) => {
                if !state.view.open.remove(&kind) {
                    state.view.open.insert(kind);
                }
            }
            Action::Unpick(path) => state.change_plan(|plan, list| plan.unpick(&path, list)),
            Action::UnpickAll => state.change_plan(|plan, list| plan.unpick_all(list)),
            Action::Explore(path) => {
                state.explore = Some(Place::Path(path));
                state.go = Some(PageId::Explorer);
            }
            Action::Permanently(permanently) => state.plan.permanently = permanently,
            Action::Clean => state.ask_to_clean(),
            Action::Stop => state.stop(),
            Action::Done => state.close_report(),
            Action::PutBack(record) => state.put_back(record),
            Action::EmptyTrash => state.ask_to_empty_trash(),
        }
    }

    // MARK: The rows

    /// Works the rows out again when what they show changed.
    fn refresh(&mut self, frame: &Frame<'_>, width: f32, state: &State) {
        let is_same_list = |shown: &Shown| match (&shown.loaded, &state.loaded) {
            (Some(shown), Some(now)) => Arc::ptr_eq(shown, now),
            (None, None) => true,
            _ => false,
        };
        let picked = &state.plan.picked;
        let is_same = self.shown.as_ref().is_some_and(|shown| {
            is_same_list(shown)
                && shown.view == state.view
                && shown.width == width
                && shown.picked.iter().eq(picked.iter().map(|item| &item.path))
        });
        if is_same {
            return;
        }
        let selected = self.list.selected().and_then(|row| self.key(row, self.shown.as_ref()?.loaded.as_ref(), None));
        let keeps_place = self
            .shown
            .as_ref()
            .is_some_and(|shown| (shown.view.filter, &shown.view.query) == (state.view.filter, &state.view.query));

        let is_listed = self.shown.as_ref().is_some_and(|shown| is_same_list(shown) && shown.view == state.view);
        if !is_listed {
            self.lines = cleanup::lines(state.list(), &state.view);
        }
        self.rows.clear();
        if !picked.is_empty() {
            self.rows.push(Row::Head);
            self.rows.extend((0..picked.len()).map(Row::Picked));
        }
        self.rows.extend((0..self.lines.len()).map(Row::Line));
        self.headings.clear();
        if !self.rows.is_empty() {
            self.rows.push(Row::End);
        }
        // Many say the same thing.
        let mut heights = HashMap::new();
        let mut top = 0.;
        self.tops = vec![top];
        for (i, row) in self.rows.iter().enumerate() {
            if matches!(row, Row::End)
                || matches!(row, Row::Line(at) if matches!(self.lines[*at], Line::Section { .. }))
            {
                self.headings.push(i);
            }
            top += match row {
                Row::Head => MARGIN + TALL + LINE + BETWEEN,
                Row::End => MARGIN,
                Row::Picked(at) => item_height(frame, width, &picked[*at], false, &mut heights),
                Row::Line(at) => match &self.lines[*at] {
                    Line::Section { category, count, reclaim } => {
                        let (advice, _) = section_widths(frame, width, &tally(*count, reclaim));
                        let lines = frame.paragraph_lines(category.advice(), advice, TEXT).max(1) as f32;
                        MARGIN + TALL + LINE * lines + BETWEEN
                    }
                    Line::Fold { .. } => AIR * 2. + LINE * 2.,
                    Line::Item { index, is_inside } => {
                        item_height(frame, width, &state.list()[*index].item, *is_inside, &mut heights)
                    }
                },
            };
            self.tops.push(top);
        }

        let old = self.shown.replace(Shown {
            loaded: state.loaded.clone(),
            view: state.view.clone(),
            picked: picked.iter().map(|item| item.path.clone()).collect(),
            width,
        });
        drop(old);
        if !keeps_place {
            self.list.scroll_to_top();
            self.list.move_selection(None);
        } else if let Some(selected) = selected {
            // A folder that's put away leaves its row to the fold.
            let find = |key: &Subject| {
                let key = Some(key);
                (0..self.rows.len()).find(|row| self.key(*row, state.loaded.as_ref(), Some(picked)).as_ref() == key)
            };
            let to = find(&selected).or_else(|| match &selected {
                Subject::Item(path) => {
                    let known = state.list().iter().find(|known| known.item.path == *path)?;
                    find(&Subject::Fold(known.found.kind?))
                }
                _ => None,
            });
            // What was taken off leaves it to the next one.
            self.list.move_selection(to.or(self.list.selected()));
        }
    }

    /// `picked` is known while the rows are fresh, and from `shown` before.
    fn key(&self, row: usize, loaded: Option<&Arc<Loaded>>, picked: Option<&[PlanItem]>) -> Option<Subject> {
        Some(match self.rows.get(row)? {
            Row::Head => Subject::Head,
            Row::Picked(at) => Subject::Item(match picked {
                Some(picked) => picked.get(*at)?.path.clone(),
                None => self.shown.as_ref()?.picked.get(*at)?.clone(),
            }),
            Row::Line(at) => match self.lines.get(*at)? {
                Line::Fold { kind, .. } => Subject::Fold(*kind),
                Line::Item { index, .. } => Subject::Item(loaded?.list.get(*index)?.item.path.clone()),
                Line::Section { .. } => return None,
            },
            Row::End => return None,
        })
    }

    /// The thing a row is for, unless it's for several.
    fn item<'a>(&self, row: usize, state: &'a State) -> Option<&'a PlanItem> {
        match self.rows.get(row)? {
            Row::Picked(at) => state.plan.picked.get(*at),
            Row::Line(at) => match self.lines.get(*at)? {
                Line::Item { index, .. } => Some(&state.list().get(*index)?.item),
                _ => None,
            },
            _ => None,
        }
    }

    fn fold(&self, row: usize) -> Option<(ArtifactKind, bool)> {
        match self.rows.get(row)? {
            Row::Line(at) => match self.lines.get(*at)? {
                Line::Fold { kind, is_open, .. } => Some((*kind, *is_open)),
                _ => None,
            },
            _ => None,
        }
    }

    /// Ticks everything a row stands for, or takes the ticks off again.
    fn toggle(&self, row: usize, state: &State) -> Option<Action> {
        let items: Vec<PlanItem> = match self.rows.get(row)? {
            Row::Head => state.plan.picked.clone(),
            Row::Line(at) => match self.lines.get(*at)? {
                Line::Fold { items, .. } => items.iter().map(|i| state.list()[*i].item.clone()).collect(),
                _ => vec![self.item(row, state)?.clone()],
            },
            _ => vec![self.item(row, state)?.clone()],
        };
        let can_tick = items.iter().filter(|item| cleanup::can_tick(item));
        let is_on = state.plan.ticks.state(can_tick) == Tick::On;
        Some(Action::Tick(items, !is_on))
    }

    // MARK: Choosing

    fn choosing(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &State, actions: &mut Vec<Action>) {
        // Thresholds are of the window, the sidebar included.
        let window = (area.x + area.width, area.y + area.height);
        let mut space = Space(area);
        self.filters(frame, look, window, &mut space, state, actions);
        footer(frame, look, window.0, &mut space, state, actions);
        let column = space.column().0;
        self.refresh(frame, column.width, state);
        if self.rows.is_empty() {
            return nothing(frame, look, column, state, actions);
        }

        let is_arrow = frame.pressed_key(Key::Down) || frame.pressed_key(Key::Up);
        if state.are_arrows_free && is_arrow {
            frame.request_focus(LIST);
        }
        if frame.focused_id() == Some(LIST) {
            self.keys(frame, state, actions);
        }
        let list = PickList {
            label: "What can go",
            height: space.0.height,
            row_height: LINE,
            count: self.rows.len(),
            tops: &self.tops,
            headings: &self.headings,
            margin: column.x - space.0.x,
            plain: true,
        };
        let (mut rows, mut answer) = (std::mem::take(&mut self.list), None);
        frame.within(space.0, |frame| {
            answer = Some(frame.pick_list(LIST, list, &mut rows, |frame, part| {
                self.row(frame, look, part, state, actions);
            }));
        });
        self.list = rows;
        let Some(answer) = answer else { return };
        if answer.changed {
            frame.request_animation();
        }
        let fold = |row| self.fold(row).map(|(kind, _)| Action::Fold(kind));
        if let Some(row) = answer.clicked {
            actions.extend(fold(row));
        } else if let Some(row) = answer.opened {
            actions.extend(fold(row));
        }
        if let Some(item) = answer.opened.and_then(|row| self.item(row, state)) {
            actions.push(Action::Explore(item.path.clone()));
        }
        actions.extend(answer.toggled.and_then(|row| self.toggle(row, state)));
    }

    /// What the list's own keys don't do.
    fn keys(&mut self, frame: &mut Frame<'_>, state: &State, actions: &mut Vec<Action>) {
        let Some(row) = self.list.selected() else { return };
        let (left, right) = (frame.pressed_key(Key::Left), frame.pressed_key(Key::Right));
        if let Some((kind, is_open)) = self.fold(row) {
            if left && is_open || right && !is_open {
                actions.push(Action::Fold(kind));
            }
        } else if left
            && matches!(self.rows[row], Row::Line(at) if matches!(self.lines[at], Line::Item { is_inside: true, .. }))
        {
            let fold = (0..row).rev().find(|row| self.fold(*row).is_some());
            self.list.select(fold);
        }
        let takes_off = frame.pressed_key(Key::Character('\u{8}')) || frame.pressed_key(Key::Character('\u{7f}'));
        if takes_off && let (Row::Picked(_), Some(item)) = (self.rows[row], self.item(row, state)) {
            actions.push(Action::Unpick(item.path.clone()));
        }
    }

    fn filters(
        &mut self,
        frame: &mut Frame<'_>,
        look: &Look,
        window: (f32, f32),
        space: &mut Space,
        state: &State,
        actions: &mut Vec<Action>,
    ) {
        let p = &look.palette;
        let (view, is_busy) = (&state.view, state.is_loading() || state.job.is_some());
        let counts = Filter::ALL.map(|filter| cleanup::count(state.list(), filter));
        let mut column = Space(space.column().0);
        column.top(16., 0.);

        let labels: Vec<String> =
            Filter::ALL.iter().zip(counts).map(|(filter, count)| format!("{} {count}", filter.title())).collect();
        let chips: Vec<(u64, Button<'_>)> = (FILTERS..)
            .zip(Filter::ALL.iter().zip(&labels))
            .map(|(id, (filter, label))| {
                (id, Button { label, chosen: Some(*filter == view.filter), ..Button::default() })
            })
            .collect();
        let is_wide = window.0 > 980.;
        let mut line = column;
        let beside = is_wide.then(|| line.right(230., BETWEEN));
        if let Some(chosen) = ui::flow(frame, look, &mut line, &chips) {
            actions.push(Action::Show(View { filter: Filter::ALL[chosen], ..view.clone() }));
        }
        column.top(line.0.y - column.0.y, 0.);
        let field = match beside {
            Some(beside) => Rect { height: CONTROL, ..beside },
            None => column.top(CONTROL, GAP),
        };
        const LABEL: &str = "Filter by name or path";
        let answer = ui::search_field(frame, look, (SEARCH, CLEAR), field, LABEL, &mut self.search);
        let is_left = frame.focused_id() == Some(SEARCH) && frame.pressed_key(Key::Escape);
        if answer.is_cleared || is_left && !self.search.is_empty() {
            actions.push(Action::Show(View { query: String::new(), ..view.clone() }));
        } else if answer.is_changed {
            actions.push(Action::Show(View { query: self.search.text().into(), ..view.clone() }));
        }
        // On to what was found.
        if answer.is_submitted
            && let Some(first) = (0..self.rows.len()).find(|row| !self.headings.contains(row))
        {
            self.list.select(Some(first));
            frame.request_focus(LIST);
        }

        let tools = [
            Button { label: "Tick All Safe", is_disabled: counts[1] == 0, ..Button::default() },
            Button { label: "Untick All", ..Button::default() },
            Button {
                label: "Measure",
                is_disabled: is_busy || counts[0] == 0,
                hint: "Turns “up to” into a figure: finds out what nothing else shares. Can take a while",
                ..Button::default()
            },
            Button {
                label: if state.is_loading() { "Checking…" } else { "Check Again" },
                icon: Some("refresh-cw"),
                is_disabled: is_busy,
                hint: "Looks again at which apps are open, and asks Docker and other running tools",
                ..Button::default()
            },
        ];
        let mut tools: Vec<(u64, Button<'_>)> = (TOOLS..).zip(tools).collect();
        // A low window needs its room for the list.
        let is_low = window.1 < 560.;
        tools[3].1.is_icon_only = is_low;
        let tools_width = ui::flow_width(frame, &tools);
        let note = view.filter.note();
        let beside = column.0.width - tools_width - BETWEEN;
        let clicked = if beside >= 220. {
            let mut line = column;
            let mut right = Space(line.right(tools_width + 1., BETWEEN));
            let lines = frame.paragraph_lines(note, beside, TEXT).max(1) as f32 * LINE;
            let place = Rect { y: line.0.y + ((CONTROL - lines) / 2.).max(0.), height: lines, ..line.0 };
            frame.paragraph(place, note, p.quiet, TEXT, LINE);
            column.top(lines.max(CONTROL), GAP);
            ui::flow(frame, look, &mut right, &tools)
        } else {
            if !is_low {
                column.paragraph(frame, note, TEXT, p.quiet, GAP);
            }
            ui::flow(frame, look, &mut column, &tools)
        };
        actions.extend(clicked.map(|tool| match tool {
            0 => Action::TickSafe,
            1 => Action::UntickAll,
            2 => Action::Measure,
            _ => Action::CheckAgain,
        }));
        space.top(column.0.y - space.0.y, 0.);
        let rule = space.top(1., 0.);
        ui::hairline(frame, look, rule);
    }

    fn row(&self, frame: &mut Frame<'_>, look: &Look, part: PickRow, state: &State, actions: &mut Vec<Action>) {
        let p = &look.palette;
        let place = part.bounds;
        let next = self.rows.get(part.index + 1);
        let (is_first, is_last) = match self.rows[part.index] {
            Row::Head => return self.head(frame, look, part, state, actions),
            Row::End => return,
            Row::Picked(at) => (at == 0, !matches!(next, Some(Row::Picked(_)))),
            Row::Line(at) => {
                if let Line::Section { category, count, reclaim } = &self.lines[at] {
                    let title = category.title(state.preferences.stale_months);
                    return section(frame, look, place, &title, category.advice(), &tally(*count, reclaim));
                }
                let is_section = |at: Option<usize>| {
                    at.and_then(|at| self.lines.get(at)).is_none_or(|line| matches!(line, Line::Section { .. }))
                };
                (is_section(at.checked_sub(1)), is_section(Some(at + 1)))
            }
        };
        // One surface for each section, drawn row by row.
        let (top, bottom) = (if is_first { 8. } else { 0. }, if is_last { 8. } else { 0. });
        frame.paint_asym_rect(place, top, bottom, p.shoal);
        let fold = self.fold(part.index);
        let strength = match part {
            PickRow { selected: true, .. } => 0.08,
            PickRow { hovered: true, .. } => 0.04,
            _ => 0.,
        };
        frame.paint_asym_rect(place, top, bottom, p.text.opacity(strength));
        if part.hovered && fold.is_some() {
            frame.set_pointer_shape(PointerShape::Hand);
        }
        let space = Space(place).inset(INSET, 0.);
        if !is_first {
            ui::hairline(frame, look, space.0);
        }
        let space = space.inset(0., AIR);
        if fold.is_some() {
            self.fold_row(frame, look, space, part.index, state, actions);
        } else if let Some(item) = self.item(part.index, state) {
            let (is_inside, is_picked) = match self.rows[part.index] {
                Row::Line(at) => (matches!(self.lines[at], Line::Item { is_inside: true, .. }), false),
                _ => (false, true),
            };
            item_row(frame, look, space, item, (is_inside, is_picked), state, actions);
        }
    }

    /// Over what was added by hand, with one box for all of it.
    fn head(&self, frame: &mut Frame<'_>, look: &Look, part: PickRow, state: &State, actions: &mut Vec<Action>) {
        let p = &look.palette;
        let mut space = Space(part.bounds).inset(INSET, 0.);
        space.top(MARGIN, 0.);
        if part.selected {
            let place = Rect { height: TALL + LINE + BETWEEN, ..part.bounds };
            let place = Rect { y: space.0.y - BETWEEN / 2., ..place };
            frame.paint_rect(place, 6., p.text.opacity(0.08));
        }
        space.bottom(BETWEEN, 0.);
        let ticks = &state.plan.ticks;
        let tick = ticks.state(state.plan.picked.iter().filter(|item| cleanup::can_tick(item)));
        let square = space.left(TICK, BETWEEN);
        if ui::tick_box(frame, look, LIST << 20, square, "All of these", tick, false) {
            actions.extend(self.toggle(part.index, state));
        }
        let drop = Button { label: "Take All off the List", icon: Some("x"), is_icon_only: true, ..Button::default() };
        let button = space.right(CONTROL, BETWEEN);
        let button = Rect { y: button.y + (button.height - CONTROL) / 2., height: CONTROL, ..button };
        if drop.in_row(frame, look, (LIST << 20) + 1, button) {
            actions.push(Action::UnpickAll);
        }
        let count = plural(state.plan.picked.len(), "item");
        let width = frame.text_width(&count, TEXT).ceil() + 1.;
        let right = space.right(width, BETWEEN);
        ui::text(frame, right, &count, TEXT, p.quiet);
        let line = space.top(TALL, 0.);
        ui::text(frame, line, "To look through", HEADING, p.text);
        ui::text(frame, space.0, "Added from the Explorer. Tick what can go.", TEXT, p.quiet);
    }

    fn fold_row(
        &self,
        frame: &mut Frame<'_>,
        look: &Look,
        mut space: Space,
        row: usize,
        state: &State,
        actions: &mut Vec<Action>,
    ) {
        let p = &look.palette;
        let Row::Line(at) = self.rows[row] else { return };
        let Line::Fold { kind, items, is_open } = &self.lines[at] else { return };
        let list = state.list();
        let tick = state.plan.ticks.state(items.iter().map(|i| &list[*i].item));
        let square = space.left(TICK, BETWEEN);
        if ui::tick_box(frame, look, id_of(kind.key(), 0), square, &format!("All {}", kind.title()), tick, false) {
            actions.extend(self.toggle(row, state));
        }
        let chevron = space.left(VERDICT, BETWEEN);
        ui::icon(frame, if *is_open { "chevron-down" } else { "chevron-right" }, chevron, 16., p.quiet);
        // In line with the figures of what's inside.
        space.right(CONTROL, BETWEEN);
        let figure = format::bytes(cleanup::total(list, items).most());
        let width = size_width(frame, &figure);
        let right = space.right(width, BETWEEN);
        ui::text(frame, right, &figure, SIZE, p.text);
        let line = space.top(LINE, 0.);
        ui::text(frame, line, kind.title(), MEDIUM, p.text);
        let what = format!("{} · back with {}", plural(items.len(), "folder"), kind.rebuild());
        ui::text(frame, space.0, &what, TEXT, p.quiet);
    }

    // MARK: Working

    fn working(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &State, actions: &mut Vec<Action>) {
        let p = &look.palette;
        let Some(job) = &state.job else { return };
        let Job { items, done, .. } = job;
        let (count, is_stopping) = (items.len(), job.is_stopping());
        self.scroll.show(frame, WORKING, area, state.are_arrows_free, |frame, mut space| {
            let title = if is_stopping { "Stopping after this item…" } else { &job.progress.title };
            space.paragraph(frame, title, HEADING, p.text, 16.);
            let bar = space.top(4., 16.);
            ui::progress(frame, look, bar, job.progress.fraction);
            if count == 0 {
                space.paragraph(frame, &job.progress.detail, TEXT, p.quiet, 16.);
            } else {
                let detail = format!("{done} of {} done", plural(count, "item"));
                space.paragraph(frame, &detail, TEXT, p.quiet, 16.);
                let rows = items.iter().enumerate().skip(done.saturating_sub(3)).take(60);
                const ROW: f32 = 34.;
                let surface = space.top(rows.len() as f32 * ROW, 16.);
                ui::surface(frame, look, surface);
                let mut inner = Space(surface).inset(INSET, 0.);
                for (i, item) in rows {
                    let (mark, color) = match i {
                        _ if i < *done => ("circle-check", p.depth[3]),
                        _ if i == *done => ("chevron-right", p.accent),
                        _ => ("circle", p.depth[1]),
                    };
                    let ink = if i > *done { p.quiet } else { p.text };
                    let mut line = Space(inner.top(ROW, 0.));
                    let left = line.left(VERDICT, GAP);
                    ui::icon(frame, mark, left, VERDICT, color);
                    let figure = format::bytes(item.bytes);
                    let width = size_width(frame, &figure);
                    let right = line.right(width, GAP);
                    ui::text(frame, right, &figure, SIZE, ink);
                    ui::text(frame, line.0, &text::path(&item.name), TEXT, ink);
                }
            }
            if job.cancel.is_some() {
                let hint = format!("What's in the {TRASH} already can be put back.");
                let label = "Stop After This Item";
                let stop = Button { label, is_disabled: is_stopping, hint: &hint, ..Button::default() };
                if ui::flow(frame, look, &mut space, &[(STOP, stop)]).is_some() {
                    actions.push(Action::Stop);
                }
            }
            space
        });
    }

    // MARK: Result

    fn result(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &State, actions: &mut Vec<Action>) {
        let p = &look.palette;
        let Some(report) = &state.report else { return };
        let told = told(report, state.put_back.as_ref());
        self.scroll.show(frame, RESULT, area, state.are_arrows_free, |frame, mut space| {
            let (mark, color) = if told.has_problem { ("triangle-alert", p.caution) } else { ("circle-check", p.safe) };
            let mut line = Space(space.top(LINE, 4.));
            let left = line.left(19., BETWEEN);
            ui::icon(frame, mark, left, 19., color);
            ui::text(frame, line.0, told.title, BOLD, color);
            if let Some(figure) = &told.figure {
                let line = space.top(66., 4.);
                ui::text(frame, line, figure, TextStyle { size: 64., ..HERO }, p.text);
            }
            if !told.meaning.is_empty() {
                space.paragraph(frame, &told.meaning, TEXT, p.quiet, 4.);
            }
            if let Some(count) = &told.count {
                space.paragraph(frame, count, TEXT, p.quiet, 4.);
            }
            space.top(16., 0.);

            if let Some(put_back) = &state.put_back {
                let title = restored(put_back);
                let inside = space.inset(16., 0.).0.width;
                let lines = |text: &String| frame.paragraph_lines(text, inside, TEXT).max(1) as f32 * LINE + 4.;
                let height = 32. + LINE + put_back.problems.iter().map(lines).sum::<f32>();
                let surface = space.top(height, 20.);
                ui::surface(frame, look, surface);
                let mut inner = Space(surface).inset(16., 16.);
                let mut line = Space(inner.top(LINE, 4.));
                let left = line.left(16., BETWEEN);
                ui::icon(frame, "undo-2", left, 16., p.depth[3]);
                ui::text(frame, line.0, &title, MEDIUM, p.text);
                for problem in &put_back.problems {
                    inner.paragraph(frame, problem, TEXT, p.quiet, 4.);
                }
            }
            for note in &told.notes {
                let mut line = space;
                let left = Rect { height: LINE, ..line.left(16., BETWEEN) };
                ui::icon(frame, "info", left, 16., p.quiet);
                line.paragraph(frame, note, TEXT, p.quiet, 20.);
                space.top(line.0.y - space.0.y, 0.);
            }

            let failed: Vec<&Outcome> = report.outcomes.iter().filter(|o| !o.succeeded()).take(100).collect();
            if !failed.is_empty() {
                space.paragraph(frame, "Not cleaned", HEADING, p.text, GAP);
                let inside = space.inset(16., 0.).0.width;
                let why = |outcome: &Outcome| outcome.error.clone().unwrap_or_default();
                let words = |frame: &Frame<'_>, outcome: &Outcome| {
                    LINE + frame.paragraph_lines(&why(outcome), inside, TEXT).max(1) as f32 * LINE
                };
                let height = failed.iter().map(|outcome| words(frame, outcome) + 16.).sum();
                let surface = space.top(height, 20.);
                ui::surface(frame, look, surface);
                let mut inner = Space(surface).inset(16., 0.);
                for (i, outcome) in failed.into_iter().enumerate() {
                    if i > 0 {
                        ui::hairline(frame, look, inner.0);
                    }
                    inner.top(8., 0.);
                    let line = inner.top(LINE, 0.);
                    ui::text(frame, line, &text::path(&outcome.item.name), MEDIUM, p.text);
                    inner.paragraph(frame, &why(outcome), TEXT, p.quiet, 8.);
                }
            }

            let empty = format!("Empty {TRASH}…");
            let mut buttons = vec![Button { label: "Done", is_primary: true, ..Button::default() }];
            if told.can_put_back {
                buttons.push(Button { label: "Put Back", icon: Some("undo-2"), ..Button::default() });
                buttons.push(Button { label: &empty, ..Button::default() });
            }
            let is_busy = state.job.is_some();
            buttons.iter_mut().skip(1).for_each(|button| button.is_disabled = is_busy);
            let buttons: Vec<(u64, Button<'_>)> = (AFTER..).zip(buttons).collect();
            actions.extend(ui::flow(frame, look, &mut space, &buttons).map(|button| match button {
                0 => Action::Done,
                1 => Action::PutBack(report.record.clone().unwrap_or_default()),
                _ => Action::EmptyTrash,
            }));
            space
        });
    }
}

fn nothing(frame: &mut Frame<'_>, look: &Look, place: Rect, state: &State, actions: &mut Vec<Action>) {
    let has_list = state.loaded.is_some();
    let (title, note, is_narrowed) =
        cleanup::nothing(&state.view, has_list, state.is_loading(), state.settings_error.is_some());
    let name = if has_list { "circle-check" } else { "info" };
    let under = ui::empty(frame, look, place, name, &title, &note);
    let everything = Button { label: "Show Everything", ..Button::default() };
    let width = everything.width(frame);
    let place = ui::centered(Rect { height: CONTROL, ..under }, width);
    if is_narrowed && everything.show(frame, look, EVERYTHING, place) {
        actions.push(Action::Show(View::default()));
    }
}

/// What's ticked, what happens to it, and the way on.
fn footer(
    frame: &mut Frame<'_>,
    look: &Look,
    window: f32,
    space: &mut Space,
    state: &State,
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    let (chosen, permanently) = (&state.plan.chosen, state.plan.permanently);
    let consequences = Consequences::of(chosen, permanently);
    let is_irreversible = consequences.is_irreversible();
    let to_trash = format!("Move to {TRASH}");
    let ways = [
        Button { label: &to_trash, chosen: Some(!permanently), ..Button::default() },
        Button { label: "Delete Now", chosen: Some(permanently), ..Button::default() },
    ];
    let clean = Button {
        label: "Clean…",
        is_primary: !is_irreversible,
        is_destructive: is_irreversible,
        is_disabled: chosen.is_empty() || state.job.is_some() || state.settings_error.is_some(),
        ..Button::default()
    };
    let widths = ways.map(|way| way.width(frame));
    let (ways_width, clean_width) = (widths[0] + widths[1], clean.width(frame));
    let controls = ways_width + GAP + clean_width;

    let width = space.column().0.width;
    let is_wide = window > 820.;
    let summary = if chosen.is_empty() {
        "Tick what can go. You confirm before anything happens.".to_owned()
    } else {
        consequences.summary()
    };
    let words_width = if is_wide { width - controls - GAP } else { width };
    let lines = frame.paragraph_lines(&summary, words_width, TEXT).max(1) as f32 * LINE;
    // A long name for the Trash, in a small window.
    let is_stacked = controls > width;
    let controls_height = if is_stacked { CONTROL * 2. + BETWEEN } else { CONTROL };
    let words_height = 30. + lines;
    let height = if is_wide { words_height.max(controls_height) } else { words_height + GAP + controls_height };
    let bar = space.bottom(height + GAP * 2. + 1., 0.);
    ui::hairline(frame, look, bar);
    let mut column = Space(Rect { y: bar.y + 1. + GAP, height, ..bar }).column();

    let mut words = column;
    let mut right = if is_wide {
        words = Space(column.left(words_width, GAP));
        let y = column.0.y + (height - CONTROL) / 2.;
        Space(Rect { y, height: CONTROL, ..column.0 })
    } else {
        Space(column.bottom(controls_height, GAP))
    };
    let mut line = Space(words.top(30., 0.));
    if chosen.is_empty() {
        ui::text(frame, line.0, "Nothing ticked", HEADING, p.text);
    } else {
        let (prefix, figure) = consequences.figure();
        if !prefix.is_empty() {
            let width = frame.text_width(prefix, TEXT).ceil() + 1.;
            let place = line.left(width, BETWEEN);
            ui::text(frame, Rect { y: place.y + 8., height: LINE, ..place }, prefix, TEXT, p.quiet);
        }
        if let Some(figure) = figure {
            ui::text(frame, line.0, &figure, TextStyle { size: 30., ..HERO }, p.text);
        }
    }
    frame.paragraph(words.0, &summary, p.quiet, TEXT, LINE);

    let mut both = Space(right.top(CONTROL, BETWEEN));
    let mut place = Space(both.left(ways_width, GAP));
    frame.paint_rect(place.0, 8., p.contour);
    for (i, way) in ways.into_iter().enumerate() {
        if way.show(frame, look, WAYS + i as u64, place.left(widths[i], 0.)) {
            actions.push(Action::Permanently(i == 1));
        }
    }
    let place = if is_stacked { right.left(clean_width, 0.) } else { both.left(clean_width, 0.) };
    if clean.show(frame, look, CLEAN, place) {
        actions.push(Action::Clean);
    }
}

// MARK: Parts of the rows

/// The same for a thing wherever its row is: what's under the pointer can
/// move between a press and its release.
fn id_of(what: &str, part: u64) -> u64 {
    let mut hasher = DefaultHasher::new();
    (what, part).hash(&mut hasher);
    hasher.finish()
}

fn size_width(frame: &Frame<'_>, figure: &str) -> f32 {
    (frame.text_width(figure, SIZE).ceil() + 1.).max(76.)
}

/// "3 items · up to 2 GB"
fn tally(count: usize, reclaim: &ballast_core::reclaim::Reclaim) -> String {
    let size = reclaim.phrase().map_or(String::new(), |phrase| format!(" · {phrase}"));
    format!("{}{size}", plural(count, "item"))
}

/// Of the advice, and of the tally at its right.
fn section_widths(frame: &Frame<'_>, width: f32, tally: &str) -> (f32, f32) {
    let right = frame.text_width(tally, TEXT).ceil() + 1.;
    (width - 8. - right - 16., right)
}

fn section(frame: &mut Frame<'_>, look: &Look, place: Rect, title: &str, advice: &str, tally: &str) {
    let p = &look.palette;
    let (_, right) = section_widths(frame, place.width, tally);
    let mut space = Space(place).inset(4., 0.);
    space.top(MARGIN, 0.);
    space.bottom(BETWEEN, 0.);
    let right = space.right(right, 16.);
    let last = Rect { y: right.y + right.height - LINE, height: LINE, ..right };
    ui::text(frame, last, tally, TEXT, p.quiet);
    let line = space.top(TALL, 0.);
    ui::text(frame, line, title, HEADING, p.text);
    frame.paragraph(space.0, advice, p.quiet, TEXT, LINE);
}

/// What's left of a row for the words, once the rest has its place.
fn words_width(frame: &Frame<'_>, width: f32, item: &PlanItem, is_inside: bool) -> f32 {
    let inside = if is_inside { 24. } else { 0. };
    let figure = size_width(frame, &cleanup::figure(item));
    width - INSET * 2. - inside - TICK - VERDICT - figure - CONTROL - BETWEEN * 4.
}

fn item_height(
    frame: &Frame<'_>,
    width: f32,
    item: &PlanItem,
    is_inside: bool,
    known: &mut HashMap<(String, u32), f32>,
) -> f32 {
    let words = words_width(frame, width, item, is_inside);
    let reason = cleanup::reason(item);
    let lines = *known
        .entry((reason, words.to_bits()))
        .or_insert_with_key(|(reason, _)| frame.paragraph_lines(reason, words, TEXT).max(1) as f32);
    let path = if item.name.contains('/') { 0. } else { LINE };
    AIR * 2. + 3. + LINE + path + LINE * lines
}

fn item_row(
    frame: &mut Frame<'_>,
    look: &Look,
    mut space: Space,
    item: &PlanItem,
    (is_inside, is_picked): (bool, bool),
    state: &State,
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    if is_inside {
        space.left(24., 0.);
    }
    let level = cleanup::shown_level(item);
    let verdict = cleanup::verdict(level);
    let on_line = |place: Rect, height: f32| Rect { y: place.y + (TICK - height) / 2., height, ..place };
    let square = on_line(space.left(TICK, BETWEEN), TICK);
    if cleanup::can_tick(item) {
        let is_on = state.plan.ticks.has(item);
        let tick = if is_on { Tick::On } else { Tick::Off };
        let label = format!("{}, {verdict}", item.name);
        if ui::tick_box(frame, look, id_of(&item.path, 0), square, &label, tick, false) {
            actions.push(Action::Tick(vec![item.clone()], !is_on));
        }
    }
    let mark = on_line(space.left(VERDICT, BETWEEN), TICK);
    let id = id_of(&item.path, 1);
    let response = frame.control(id, mark, verdict, ControlOptions { tab_stop: false, ..ControlOptions::default() });
    ui::verdict(frame, look, level, mark, VERDICT);
    frame.tooltip(id ^ (1 << 40), response, verdict);

    let button = on_line(space.right(CONTROL, BETWEEN), CONTROL);
    let (label, name) = if is_picked { ("Take Off the List", "x") } else { ("Show in Explorer", "folder-tree") };
    let way = Button { label, icon: Some(name), is_icon_only: true, ..Button::default() };
    if way.in_row(frame, look, id_of(&item.path, 2), button) {
        let path = item.path.clone();
        actions.push(if is_picked { Action::Unpick(path) } else { Action::Explore(path) });
    }
    let figure = cleanup::figure(item);
    let width = size_width(frame, &figure);
    let right = on_line(space.right(width, BETWEEN), TICK);
    ui::text(frame, right, &figure, SIZE, p.text);

    space.top(3., 0.);
    let line = space.top(LINE, 0.);
    // Folders found by their place are named by it already.
    if item.name.contains('/') {
        let name = shortened_in_the_middle(frame, &text::path(&item.name), line.width, MEDIUM);
        ui::text(frame, line, &name, MEDIUM, p.text);
    } else {
        ui::text(frame, line, &item.name, MEDIUM, p.text);
        let line = space.top(LINE, 0.);
        ui::text(frame, line, &text::path(&item.path), TEXT, p.quiet);
    }
    frame.paragraph(space.0, &cleanup::reason(item), p.quiet, TEXT, LINE);
}

/// Both ends of a path say what it is.
fn shortened_in_the_middle(frame: &Frame<'_>, text: &str, width: f32, style: TextStyle) -> String {
    if frame.text_width(text, style) <= width {
        return text.to_owned();
    }
    let letters: Vec<char> = text.chars().collect();
    let keep = |count: usize| -> String {
        let (start, end) = (count.div_ceil(2), count / 2);
        letters[..start].iter().chain(['…'].iter()).chain(&letters[letters.len() - end..]).collect()
    };
    let (mut fits, mut too_many) = (0, letters.len());
    while too_many - fits > 1 {
        let middle = (fits + too_many) / 2;
        if frame.text_width(&keep(middle), style) <= width { fits = middle } else { too_many = middle }
    }
    keep(fits)
}
