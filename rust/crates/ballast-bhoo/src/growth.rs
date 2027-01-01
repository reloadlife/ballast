//! Free space over time, and the folders that grew, from what each scan
//! wrote down.

use std::collections::HashMap;

use ballast_app::cleanup::can_tick;
use ballast_app::free_space::{self, FreeSpace};
use ballast_app::growth as words;
use ballast_app::{text, tools};
use ballast_core::cleaner::PlanItem;
use ballast_core::growth::{Period, Row, Summary, name};
use ballast_core::{Result, format};
use bhoo::{Background, Color, ControlOptions, Frame, PointerShape, Rect, Role, TextStyle};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MEDIUM, SMALL, Scroller, Space, TEXT};

const PAGE: u64 = 7000;
const CHART: u64 = 7001;
const PERIODS: u64 = 7010;

const SECTION: f32 = 24.;
/// Inside a surface, and between the parts of a row.
const INSET: f32 = 16.;
const MARK: f32 = 18.;
const PLOT: f32 = 150.;
/// Of the bar that shows a row's share of the biggest one.
const BAR: f32 = 90.;
/// With less than this, rows have no bar, and the periods go under the words.
const WIDE: f32 = 620.;

/// What was clicked. Done after everything is drawn, for the next frame.
enum Clicked {
    Period(Period),
    Explore(String),
    /// Adds it to Clean Up, or takes it off.
    Toggle(String),
}

/// What one look at the history found.
struct Read {
    summary: Summary,
    free: Option<FreeSpace>,
}

fn read(period: Option<Period>) -> Result<Read> {
    Ok(Read { summary: tools::growth(period)?.unwrap_or_default(), free: free_space::read() })
}

#[derive(Default)]
pub struct Growth {
    period: Option<Period>,
    /// None until the history has been read.
    found: Option<Read>,
    reading: Option<Background<Result<Read>>>,
    /// After which work it was read: each can add to it.
    read_after: Option<u64>,
    /// Whether each folder may be cleaned, a moment later than the list.
    judged: HashMap<String, PlanItem>,
    judging: Option<Background<Result<HashMap<String, PlanItem>>>>,
    error: Option<String>,
    scroll: Scroller,
}

impl Growth {
    /// The page was opened: what the `ballast` command did meanwhile shows.
    pub fn look_again(&mut self) {
        self.read_after = None;
    }

    fn listen(&mut self, state: &State) {
        if let Some(reading) = &self.reading {
            let (found, is_done) = (reading.take(), reading.is_done());
            if found.is_some() || is_done {
                self.reading = None;
            }
            match found {
                Some(Ok(found)) => {
                    let rows = found.summary.report.as_ref().map(|report| report.grew.clone()).unwrap_or_default();
                    (self.found, self.error) = (Some(found), None);
                    self.judging = (!rows.is_empty()).then(|| state.read(move || words::judge(&rows)));
                }
                Some(Err(error)) => self.error = Some(error.to_string()),
                None => {}
            }
        }
        if let Some(judging) = &self.judging {
            let (judged, is_done) = (judging.take(), judging.is_done());
            if judged.is_some() || is_done {
                self.judging = None;
            }
            // Without a verdict nothing can be added, and that's all.
            if let Some(Ok(judged)) = judged {
                self.judged = judged;
            }
        }
        if self.reading.is_none() && self.read_after != Some(state.ended) && !state.is_changing_files() {
            self.read_after = Some(state.ended);
            let period = self.period;
            self.reading = Some(state.read(move || read(period)));
        }
    }

    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        self.listen(state);
        let p = &look.palette;
        let (found, judged, error, mut clicked) = (&self.found, &self.judged, &self.error, None);
        self.scroll.show(frame, PAGE, area, state.are_arrows_free, |frame, mut space| {
            let Some(Read { summary, free }) = found else {
                let surface = space.top(LINE + INSET * 2., SECTION);
                ui::surface(frame, look, surface);
                let note = error.as_deref().unwrap_or(words::READING);
                ui::text(frame, Space(surface).inset(INSET, INSET).0, note, TEXT, p.quiet);
                return space;
            };
            if let Some(free) = free {
                chart(frame, look, &mut space, free);
            }
            clicked = header(frame, look, &mut space, summary);
            let rows = summary.report.as_ref().map_or(&[][..], |report| &report.grew);
            if rows.is_empty() {
                let surface = space.top(200., 0.);
                ui::surface(frame, look, surface);
                let (icon, title, text) = words::nothing(summary);
                ui::empty(frame, look, Space(surface).inset(INSET, 0.).0, icon, title, &text);
            } else {
                clicked = list(frame, look, (&mut space, area), rows, judged, state).or(clicked.take());
            }
            space
        });
        match clicked {
            Some(Clicked::Period(period)) => {
                self.period = Some(period);
                self.look_again();
            }
            Some(Clicked::Explore(path)) => state.show_in_explorer(path),
            Some(Clicked::Toggle(path)) => {
                if let Some(item) = self.judged.get(&path) {
                    toggle(state, item.clone());
                }
            }
            None => return,
        }
        frame.request_animation();
    }
}

/// On the list and ticked, or off it again.
fn toggle(state: &mut State, item: PlanItem) {
    let is_on = state.plan.ticks.has(&item);
    state.change_plan(|plan, list| {
        if is_on {
            plan.unpick(&item.path, list);
            plan.tick(&[item], false, list);
        } else {
            plan.pick(item, None, list);
        }
    });
}

// MARK: Free space

fn chart(frame: &mut Frame<'_>, look: &Look, space: &mut Space, free: &FreeSpace) {
    let p = &look.palette;
    space.paragraph(frame, free_space::TITLE, HEADING, p.text, 0.);
    let note = space.top(LINE, GAP);
    let surface = space.top(PLOT + LINE + INSET * 2., SECTION);
    ui::surface(frame, look, surface);

    let sizes = free.sizes();
    let most = sizes.last().copied().unwrap_or(1).max(1) as f64;
    let names: Vec<String> = sizes.iter().map(|size| FreeSpace::size(*size)).collect();
    let side = names.iter().map(|name| frame.text_width(name, SMALL)).fold(0., f32::max).ceil() + 1.;
    let mut place = Space(Space(surface).inset(INSET, INSET).0);
    let under = place.bottom(LINE, 0.);
    let right = place.right(side, GAP);
    let plot = place.0;
    let at = |across: f64, size: i64| {
        let up = (size as f64 / most).clamp(0., 1.);
        [plot.x + across as f32 * plot.width, plot.y + plot.height - up as f32 * plot.height]
    };
    let points = free.points();
    let line: Vec<[f32; 2]> =
        free.line(plot.width as usize).iter().map(|i| at(free.across(points[*i].at), points[*i].free)).collect();

    // One tone, so that where two parts meet doesn't show.
    let fill = mixed(p.shoal, p.depth[3], 0.14);
    let bottom = plot.y + plot.height;
    for pair in line.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        frame.paint_quad([from, to, [to[0], bottom], [from[0], bottom]], fill);
    }
    for (size, name) in sizes.iter().zip(&names) {
        let y = at(0., *size)[1].round();
        frame.paint_rect(Rect { y, height: 1., ..plot }, 0., p.contour);
        let place = Rect { y: y - LINE / 2., height: LINE, ..right };
        ui::text(frame, place, name, SMALL, p.quiet);
    }
    for pair in line.windows(2) {
        frame.paint_line(pair[0], pair[1], 1.75, p.depth[3]);
    }
    let dot = |frame: &mut Frame<'_>, [x, y]: [f32; 2], size: f32| {
        let place = Rect { x: x - size / 2., y: y - size / 2., width: size, height: size };
        frame.paint_rect(place, size / 2., p.ink());
    };
    for point in points.iter().filter(|point| point.freed > 0) {
        dot(frame, at(free.across(point.at), point.free), 6.);
    }
    for (time, name) in free.times((plot.width / 90.).clamp(2., 6.) as usize) {
        let width = frame.text_width(&name, SMALL).ceil() + 1.;
        let x = at(free.across(time), 0)[0] - width / 2.;
        let x = x.clamp(plot.x, (plot.x + plot.width - width).max(plot.x));
        ui::text(frame, Rect { x, width, ..under }, &name, SMALL, p.quiet);
    }

    // The keyboard has nothing to do here: the label says it.
    let options = ControlOptions { role: Role::Group, tab_stop: false, ..ControlOptions::default() };
    let response = frame.control(CHART, plot, &free.summary(), options);
    let pointed = frame.pointer().filter(|_| response.hovered);
    let pointed = pointed.map(|[x, _]| points[free.nearest(f64::from((x - plot.x) / plot.width))]);
    if let Some(point) = pointed {
        let spot = at(free.across(point.at), point.free);
        frame.paint_rect(Rect { x: spot[0].round(), width: 1., ..plot }, 0., p.depth[2]);
        dot(frame, spot, 8.);
    }
    let says = pointed.map_or_else(|| free.note(), |point| point.says());
    ui::text(frame, note, &says, TEXT, p.quiet);
}

/// The first colour with so much of the second in it.
fn mixed(under: Color, over: Color, share: f32) -> Color {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * share).round() as u8;
    Color(mix(under.0, over.0), mix(under.1, over.1), mix(under.2, over.2), 255)
}

// MARK: What grew

fn header(frame: &mut Frame<'_>, look: &Look, space: &mut Space, summary: &Summary) -> Option<Clicked> {
    let p = &look.palette;
    let button = |period: &Period| {
        let chosen = Some(summary.period == Some(*period));
        (PERIODS + *period as u64, Button { label: period.title(), chosen, ..Button::default() })
    };
    let periods: Vec<(u64, Button<'_>)> = summary.periods.iter().map(button).collect();
    let side = if periods.is_empty() { 0. } else { ui::flow_width(frame, &periods) + 1. };
    let is_wide = space.0.width >= WIDE && space.0.width - side - INSET >= 260.;
    let mut words = *space;
    let right = words.right(if is_wide { side } else { 0. }, if is_wide { INSET } else { 0. });
    words.paragraph(frame, words::TITLE, HEADING, p.text, 0.);
    words.paragraph(frame, &words::note(summary), TEXT, p.quiet, GAP);
    let height = words.0.y - space.0.y;
    let mut line = Space(Rect { height: f32::MAX, ..right });
    space.top(height, 0.);
    let clicked = if is_wide || periods.is_empty() {
        ui::flow(frame, look, &mut line, &periods)
    } else {
        ui::flow(frame, look, space, &periods)
    };
    clicked.map(|at| Clicked::Period(summary.periods[at]))
}

fn list(
    frame: &mut Frame<'_>,
    look: &Look,
    (space, area): (&mut Space, Rect),
    rows: &[Row],
    judged: &HashMap<String, PlanItem>,
    state: &State,
) -> Option<Clicked> {
    let notes: Vec<Option<String>> = rows.iter().map(words::besides).collect();
    let height = |note: &Option<String>| GAP * 2. + LINE * if note.is_some() { 3. } else { 2. };
    let surface = space.top(notes.iter().map(height).sum(), 0.);
    ui::surface(frame, look, surface);
    let most = rows.iter().map(|row| row.bytes).max().unwrap_or(0).max(1);
    let (mut inner, mut clicked) = (Space(surface), None);
    for (i, (row, note)) in rows.iter().zip(&notes).enumerate() {
        let place = inner.top(height(note), 0.);
        if i > 0 {
            ui::hairline(frame, look, Space(place).inset(INSET, 0.).0);
        }
        // Far more can have grown than fits in the window.
        if ui::is_seen(place, area) {
            let item = judged.get(&row.path).filter(|item| can_tick(item));
            let share = row.bytes as f32 / most as f32;
            clicked = show_row(frame, look, place, (row, note.as_deref(), share), item, state).or(clicked);
        }
    }
    clicked
}

fn show_row(
    frame: &mut Frame<'_>,
    look: &Look,
    place: Rect,
    (row, note, share): (&Row, Option<&str>, f32),
    item: Option<&PlanItem>,
    state: &State,
) -> Option<Clicked> {
    const FIGURE: TextStyle = TextStyle { align: 2, ..MEDIUM };
    const NOW: TextStyle = TextStyle { align: 2, ..TEXT };
    let p = &look.palette;
    let mut clicked = None;
    let (title, figure) = (name(&row.path), words::figure(row));
    let mut line = Space(place).inset(INSET, GAP);
    // There's always room for it, so that the figures are on one edge.
    let add = line.right(CONTROL, GAP);
    let bounds = Rect { x: place.x + 4., y: place.y + 4., width: add.x - place.x - 8., height: place.height - 8. };
    let label = format!("{title} grew by {}, {}", format::bytes(row.bytes), text::path(&row.path));
    let response = frame.control(ui::id_of("grew", &row.path), bounds, &label, ControlOptions::default());
    if response.hovered {
        frame.set_pointer_shape(PointerShape::Hand);
        frame.paint_rect(bounds, 6., p.contour);
    }
    if frame.keyboard_focused(response) {
        frame.paint_outline(bounds, 6., 2., p.depth[3]);
    }
    if response.clicked {
        clicked = Some(Clicked::Explore(row.path.clone()));
    }

    let mark = Rect { height: LINE, ..line.left(MARK, GAP) };
    ui::icon(frame, "folder", mark, MARK, p.depth[3]);
    let now = words::now(row);
    let width = frame.text_width(&figure, FIGURE).max(now.as_ref().map_or(0., |now| frame.text_width(now, NOW)));
    let mut side = Space(line.right(width.ceil().max(88.) + 1., INSET));
    let top = side.top(LINE, 0.);
    ui::text(frame, top, &figure, FIGURE, p.text);
    if let Some(now) = &now {
        ui::text(frame, side.top(LINE, 0.), now, NOW, p.quiet);
    }
    if place.width >= WIDE {
        let bar = line.right(BAR, INSET);
        let bar = Rect { y: bar.y + LINE / 2. - 2., height: 4., ..bar };
        ui::progress(frame, look, bar, Some(share));
    }
    let top = line.top(LINE, 0.);
    ui::text(frame, top, &title, MEDIUM, p.text);
    let middle = line.top(LINE, 0.);
    let path = ui::shortened_in_the_middle(frame, &text::path(&row.path), middle.width, TEXT);
    ui::text(frame, middle, &path, TEXT, p.quiet);
    if let Some(note) = note {
        ui::text(frame, line.top(LINE, 0.), note, TEXT, p.quiet);
    }

    if let Some(item) = item {
        let is_on = state.plan.ticks.has(item);
        let (label, icon) = if is_on { ("Remove from Clean Up", "check") } else { ("Add to Clean Up", "plus") };
        let button = Button { label, icon: Some(icon), is_icon_only: true, ..Button::default() };
        let place = Rect { y: add.y + (add.height - CONTROL) / 2., height: CONTROL, ..add };
        if button.show(frame, look, ui::id_of("add", &row.path), place) {
            clicked = Some(Clicked::Toggle(row.path.clone()));
        }
    }
    clicked
}

#[cfg(test)]
pub mod tests {
    use ballast_app::free_space::Point;
    use ballast_core::catalog::CleanAction;
    use ballast_core::growth::Report;
    use ballast_core::reclaim::Reclaim;
    use ballast_core::safety::Safety;

    use super::*;

    const GB: i64 = 1_000_000_000;

    fn grown(path: &str, bytes: i64, size: Option<i64>, inside: &[&str]) -> Row {
        let inside: Vec<String> = inside.iter().map(|path| (*path).to_owned()).collect();
        Row { path: path.into(), bytes, change: bytes, size, inside_count: inside.len(), inside }
    }

    fn verdict(path: &str, safety: Safety) -> (String, PlanItem) {
        let item = PlanItem {
            name: ballast_core::paths::name(path).into(),
            path: path.into(),
            bytes: GB,
            reclaim: Reclaim::exactly(GB),
            action: CleanAction::Remove,
            is_directory: true,
            safety,
            included: false,
        };
        (path.into(), item)
    }

    /// A week of readings, and three folders that grew. It reads nothing.
    pub fn still() -> Growth {
        let rows = vec![
            grown(
                "/h/Videos/a very long name that no window of any size has the room for in one line",
                9 * GB,
                None,
                &[],
            ),
            grown("/h/code", 4 * GB, Some(6 * GB), &["/h/code/a", "/h/code/b"]),
            grown("/var", GB, Some(3 * GB), &[]),
        ];
        let point = |i: i64| Point { at: 1_798_000_000 + i * 21_600, free: (i % 9 + 3) * GB, freed: i % 5 * GB };
        let summary = Summary {
            periods: Period::ALL.to_vec(),
            period: Some(Period::Day),
            report: Some(Report { since: 0., grew: rows, freed: GB }),
            today: None,
            days: 7,
            since: Some(0.),
        };
        let judged = [verdict("/h/code", Safety::safe("")), verdict("/var", Safety::blocked("The system's"))];
        Growth {
            found: Some(Read { summary, free: FreeSpace::of((0..28).map(point).collect()) }),
            judged: judged.into_iter().collect(),
            read_after: Some(0),
            ..Growth::default()
        }
    }
}
