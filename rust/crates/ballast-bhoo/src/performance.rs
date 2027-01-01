//! What the computer is busy with, while this page is open and the window is
//! in front. Nothing is measured otherwise.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use ballast_app::past_load::{self, Metric, Past};
use ballast_app::performance::{self as words, Sort, Trail, Watch};
use ballast_core::monitor::groups::{Culprit, Group, Severity};
use ballast_core::monitor::history::{Event, Range};
use ballast_core::monitor::snapshot::Snapshot;
use ballast_core::monitor::stop::Action;
use ballast_core::monitor::thermal::Thermals;
use ballast_core::monitor::{missing_sensors, text as amounts};
use ballast_core::{Result, dates, format};
use bhoo::{Background, Frame, Key, Rect, TextEditor, TextStyle};

use crate::chart::{self, Chart};
use crate::state::State;
use crate::ui::{self, BOLD, Button, CONTROL, GAP, HEADING, HERO, LINE, Look, MEDIUM, Scroller, Space, TEXT};

const PAGE: u64 = 9000;
const CHART: u64 = 9001;
const SEARCH: u64 = 9002;
const CLEAR: u64 = 9003;
const SORTS: u64 = 9010;
const RANGES: u64 = 9020;
const METRICS: u64 = 9030;
const COPY: u64 = 9040;

/// Seconds between two readings.
const PAUSE: f64 = 2.;
/// The first reading has nothing to compare with.
const FIRST: Duration = Duration::from_millis(400);
/// A window that was minimized doesn't ask any more.
const UNASKED: Duration = Duration::from_secs(10);
/// Seconds after which the history has something new: that's how often what
/// waits is written.
const HISTORY: f64 = 120.;
const LISTED: usize = 30;

const SECTION: f32 = 24.;
/// Inside a surface, and between the parts of a row.
const INSET: f32 = 16.;
const MARK: f32 = 18.;
const ROW: f32 = 38.;
const PLOT: f32 = 120.;
const FIGURE: TextStyle = TextStyle { align: 2, ..MEDIUM };
const LATER: TextStyle = TextStyle { align: 2, ..TEXT };
/// With less than this, buttons go under the words they're for.
const WIDE: f32 = 620.;

/// What was clicked. Done after everything is drawn, for the next frame.
enum Clicked {
    Sort(Sort),
    Range(Range),
    Metric(Metric),
    End(Group, Action),
    Copy(String),
}

/// A thread that measures when it's asked to. It ends when nobody asks.
struct Watching {
    ask: Sender<()>,
    news: Background<Snapshot>,
    /// When to ask for the next one. None while it's measuring.
    next: Option<f64>,
}

impl Watching {
    fn start(state: &State) -> Self {
        let (ask, asked) = mpsc::channel();
        let news = state.start(move |report| {
            let mut watch = Watch::default();
            watch.sample(false);
            std::thread::sleep(FIRST);
            loop {
                report.send(watch.sample(true));
                // The window asks for each one. One that's minimized draws
                // nothing, so it doesn't, and then nothing is measured.
                if asked.recv_timeout(UNASKED).is_err() {
                    break;
                }
            }
            watch.save();
        });
        Self { ask, news, next: None }
    }
}

pub struct Performance {
    watching: Option<Watching>,
    /// Not before this, when it couldn't be started.
    again_at: f64,
    now: Option<Snapshot>,
    trail: Trail,

    range: Range,
    metric: Metric,
    past: Option<Past>,
    reading: Option<Background<Result<Past>>>,
    read_again_at: f64,

    sort: Sort,
    search: TextEditor,
    scroll: Scroller,
}

impl Default for Performance {
    fn default() -> Self {
        Self {
            watching: None,
            again_at: 0.,
            now: None,
            trail: Trail::default(),
            range: Range::Hour,
            metric: Metric::Processor,
            past: None,
            reading: None,
            read_again_at: 0.,
            sort: Sort::Processor,
            search: TextEditor::new(""),
            scroll: Scroller::default(),
        }
    }
}

impl Performance {
    /// Nobody is looking: what was noted is saved, and that's it.
    pub fn rest(&mut self) {
        (self.watching, self.read_again_at) = (None, 0.);
    }

    pub fn find(&self, frame: &mut Frame<'_>) {
        frame.request_focus(SEARCH);
    }

    fn listen(&mut self, frame: &mut Frame<'_>, state: &State) {
        if !frame.window_in_front() {
            return self.rest();
        }
        let now = frame.time();
        if self.watching.is_none() && now >= self.again_at {
            self.watching = Some(Watching::start(state));
        }
        if let Some(watching) = &mut self.watching {
            if let Some(snapshot) = watching.news.take() {
                self.trail.add(&snapshot);
                (self.now, watching.next) = (Some(snapshot), Some(now + PAUSE));
            }
            if watching.next.is_some_and(|next| now >= next) && watching.ask.send(()).is_ok() {
                watching.next = None;
            }
            let next = watching.next;
            if watching.news.is_done() {
                // It wasn't asked for a while, or couldn't be started.
                (self.watching, self.again_at) = (None, now + PAUSE);
                frame.wake_at(self.again_at);
            } else if let Some(next) = next {
                frame.wake_at(next);
            }
        } else {
            frame.wake_at(self.again_at);
        }
        if let Some(reading) = &self.reading {
            let (past, is_done) = (reading.take(), reading.is_done());
            if past.is_some() || is_done {
                self.reading = None;
                // Without a history the figures are as good.
                self.past = Some(past.and_then(Result::ok).unwrap_or_default());
            }
        } else if now >= self.read_again_at {
            self.read_again_at = now + HISTORY;
            let range = self.range;
            self.reading = Some(state.read(move || past_load::read(range)));
        }
    }

    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        self.listen(frame, state);
        let p = &look.palette;
        if frame.focused_id() == Some(SEARCH) && frame.pressed_key(Key::Escape) {
            self.search.set_text("");
            frame.request_animation();
        }
        let (now, trail, past) = (&self.now, &self.trail, &self.past);
        let (chosen, sort, search) = ((self.range, self.metric), self.sort, &mut self.search);
        let mut clicked = None;
        self.scroll.show(frame, PAGE, area, state.are_arrows_free, |frame, mut space| {
            space.paragraph(frame, words::TITLE, HEADING, p.text, 0.);
            let note = if frame.window_in_front() { words::WATCHING } else { words::PAUSED };
            space.paragraph(frame, note, TEXT, p.quiet, GAP);
            let Some(now) = now else {
                let surface = space.top(LINE + INSET * 2., 0.);
                ui::surface(frame, look, surface);
                ui::text(frame, Space(surface).inset(INSET, INSET).0, words::MEASURING, TEXT, p.quiet);
                return space;
            };
            tiles(frame, look, &mut space, now, trail);
            cores(frame, look, &mut space, &now.cpu.per_core);
            figures(frame, look, &mut space, now);
            if !now.culprits.is_empty() {
                clicked = culprits(frame, look, &mut space, &now.culprits);
            }
            clicked = apps(frame, look, (&mut space, area), &now.groups, sort, search).or(clicked.take());
            if let Some(past) = past {
                clicked = history(frame, look, &mut space, past, chosen).or(clicked.take());
            }
            clicked = heat(frame, look, (&mut space, area), &now.thermals).or(clicked.take());
            // As much under the last part as over the first.
            space.0.y -= SECTION;
            space
        });
        match clicked {
            Some(Clicked::Sort(sort)) => self.sort = sort,
            Some(Clicked::Range(range)) => (self.range, self.reading, self.read_again_at) = (range, None, 0.),
            Some(Clicked::Metric(metric)) => self.metric = metric,
            Some(Clicked::End(group, action)) => state.ask_to_end(group, action),
            Some(Clicked::Copy(command)) => frame.copy_text(command),
            None => return,
        }
        frame.request_animation();
    }
}

// MARK: Right now

/// The two figures that say how busy it is, and how each got there over the
/// last two minutes.
fn tiles(frame: &mut Frame<'_>, look: &Look, space: &mut Space, now: &Snapshot, trail: &Trail) {
    const HEIGHT: f32 = INSET * 2. + LINE + 48. + LINE + 8. + 48.;
    let all = [
        ("Processor", now.cpu.percent(), words::cores(&now.cpu), &trail.cpu),
        ("Memory", now.memory.percent(), words::used(&now.memory), &trail.memory),
    ];
    let is_wide = space.0.width >= 520.;
    let mut line = Space(if is_wide { space.top(HEIGHT, INSET) } else { space.0 });
    let half = (space.0.width - INSET) / 2.;
    for (name, percent, note, trail) in all {
        let place = if is_wide { line.left(half, INSET) } else { space.top(HEIGHT, INSET) };
        tile(frame, look, place, (name, percent, &note), trail);
    }
}

fn tile(
    frame: &mut Frame<'_>,
    look: &Look,
    place: Rect,
    (name, percent, note): (&str, i64, &str),
    trail: &VecDeque<f32>,
) {
    let p = &look.palette;
    ui::surface(frame, look, place);
    let mut inner = Space(place).inset(INSET, INSET);
    ui::text(frame, inner.top(LINE, 0.), name, TEXT, p.quiet);
    let (large, sign) = (TextStyle { size: 48., ..HERO }, TextStyle { size: 24., ..BOLD });
    let figure = percent.to_string();
    let mut line = Space(inner.top(48., 0.));
    let number = line.left(frame.text_width(&figure, large).ceil() + 1., 3.);
    ui::text(frame, number, &figure, large, p.text);
    // The large face has no such sign, and it stands on the same line.
    ui::text(frame, Rect { y: line.0.y + 7., ..line.0 }, "%", sign, p.text);
    ui::text(frame, inner.top(LINE, 8.), note, TEXT, p.quiet);
    let Rect { x, y, width, height } = inner.0;
    // The line stays whole at 0 and at 100%.
    let at = |(across, down): (f32, f32)| [x + across, y + 1. + down];
    let points: Vec<[f32; 2]> = words::points(trail, width, height - 3.).into_iter().map(at).collect();
    chart::area(frame, look, &points, y + height);
    frame.paint_rect(Rect { y: y + height - 1., height: 1., ..inner.0 }, 0., p.contour);
    chart::line(frame, &points, p.depth[3]);
}

/// How busy each core is, side by side.
fn cores(frame: &mut Frame<'_>, look: &Look, space: &mut Space, cores: &[f64]) {
    const BARS: f32 = 36.;
    let p = &look.palette;
    if cores.is_empty() {
        return;
    }
    let surface = space.top(INSET * 2. + LINE + 8. + BARS, INSET);
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, INSET);
    ui::text(frame, inner.top(LINE, 8.), words::CORES, TEXT, p.quiet);
    let count = cores.len() as f32;
    // A computer with very many has no room for gaps.
    let gap = if inner.0.width / count >= 6. { 3. } else { 0. };
    let width = (inner.0.width + gap) / count - gap;
    for busy in cores {
        let bar = inner.left(width, gap);
        frame.paint_rect(bar, 2_f32.min(width / 2.), p.depth[0]);
        let height = (bar.height * busy.clamp(0., 1.) as f32).round();
        if height >= 1. {
            let full = Rect { y: bar.y + bar.height - height, height, ..bar };
            frame.paint_rect(full, 2_f32.min(height / 2.).min(width / 2.), p.depth[3]);
        }
    }
}

fn figures(frame: &mut Frame<'_>, look: &Look, space: &mut Space, now: &Snapshot) {
    const LEAST: f32 = 130.;
    let p = &look.palette;
    let all = words::figures(now);
    let width = space.0.width - INSET * 2.;
    let columns = ((width + GAP) / (LEAST + GAP)).floor().clamp(1., all.len() as f32);
    let wide = (width + GAP) / columns - GAP;
    let lines: Vec<_> = all.chunks(columns as usize).collect();
    let height = |line: &[words::Figure]| LINE * if line.iter().any(|f| !f.note.is_empty()) { 3. } else { 2. };
    let total = lines.iter().map(|line| height(line)).sum::<f32>() + GAP * (lines.len() - 1) as f32;
    let surface = space.top(INSET * 2. + total, SECTION);
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, INSET);
    for figures in lines {
        let mut line = Space(inner.top(height(figures), GAP));
        for figure in figures {
            let mut place = Space(line.left(wide, GAP));
            ui::text(frame, place.top(LINE, 0.), figure.name, TEXT, p.quiet);
            ui::text(frame, place.top(LINE, 0.), &figure.value, MEDIUM, p.text);
            if !figure.note.is_empty() {
                ui::text(frame, place.top(LINE, 0.), &figure.note, TEXT, p.quiet);
            }
        }
    }
}

// MARK: Apps

fn culprits(frame: &mut Frame<'_>, look: &Look, space: &mut Space, list: &[Culprit]) -> Option<Clicked> {
    const ROW: f32 = GAP * 2. + LINE * 2.;
    let p = &look.palette;
    space.paragraph(frame, words::CULPRITS, HEADING, p.text, GAP);
    let surface = space.top(list.len() as f32 * ROW, SECTION);
    ui::surface(frame, look, surface);
    let (mut inner, mut clicked) = (Space(surface).inset(INSET, 0.), None);
    for (i, culprit) in list.iter().enumerate() {
        let place = inner.top(ROW, 0.);
        if i > 0 {
            ui::hairline(frame, look, place);
        }
        let mut line = Space(place).inset(0., GAP);
        let color = if culprit.severity == Severity::Critical { p.hazard } else { p.caution };
        let mark = Rect { height: LINE, ..line.left(MARK, GAP) };
        ui::icon(frame, "triangle-alert", mark, MARK, color);
        if culprit.group.can_stop {
            clicked = enders(frame, look, &mut line, "culprit", &culprit.group).or(clicked);
        }
        ui::text(frame, line.top(LINE, 0.), &culprit.group.name, MEDIUM, p.text);
        ui::text(frame, line.0, &culprit.summary, TEXT, p.quiet);
    }
    clicked
}

/// Quit, and Force Quit, at the right of a row.
fn enders(frame: &mut Frame<'_>, look: &Look, line: &mut Space, list: &str, group: &Group) -> Option<Clicked> {
    let quit = Button { label: "Quit…", is_link: true, ..Button::default() };
    let force = Button { label: "Force Quit…", icon: Some("x"), is_icon_only: true, ..Button::default() };
    let mut clicked = None;
    for (button, action) in [(force, Action::Force), (quit, Action::Quit)] {
        let place = line.right(button.width(frame), 4.);
        let place = Rect { y: place.y + (place.height - CONTROL) / 2., height: CONTROL, ..place };
        if button.show(frame, look, ui::id_of(list, (action == Action::Force, &group.id)), place) {
            clicked = Some(Clicked::End(group.clone(), action));
        }
    }
    line.right(GAP, 0.);
    clicked
}

fn apps(
    frame: &mut Frame<'_>,
    look: &Look,
    (space, area): (&mut Space, Rect),
    groups: &[Group],
    sort: Sort,
    search: &mut TextEditor,
) -> Option<Clicked> {
    let p = &look.palette;
    let (shown, more) = words::busiest(groups, sort, search.text(), LISTED);
    space.paragraph(frame, words::APPS, HEADING, p.text, 0.);
    space.paragraph(frame, &words::listed(shown.len(), more, search.text()), TEXT, p.quiet, GAP);

    let button = |id, label, of| (id, Button { label, chosen: Some(sort == of), ..Button::default() });
    let sorts = [button(SORTS, "By Processor", Sort::Processor), button(SORTS + 1, "By Memory", Sort::Memory)];
    let side = ui::flow_width(frame, &sorts) + 1.;
    let is_wide = space.0.width - side - INSET >= 180.;
    let mut line = Space(space.top(CONTROL, GAP));
    let right = line.right(if is_wide { side } else { 0. }, if is_wide { INSET } else { 0. });
    let field = Rect { width: line.0.width.min(300.), ..line.0 };
    let searched = ui::search_field(frame, look, (SEARCH, CLEAR), field, "Find an app", search);
    if searched.is_cleared {
        search.set_text("");
    }
    if searched.is_cleared || searched.is_changed {
        frame.request_animation();
    }
    let mut flow = if is_wide { Space(Rect { height: f32::MAX, ..right }) } else { *space };
    let clicked = ui::flow(frame, look, &mut flow, &sorts);
    if !is_wide {
        *space = flow;
    }
    let mut clicked = clicked.map(|at| Clicked::Sort([Sort::Processor, Sort::Memory][at]));
    if shown.is_empty() {
        space.top(SECTION - GAP, 0.);
        return clicked;
    }

    let surface = space.top(shown.len() as f32 * ROW, SECTION);
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, 0.);
    for (i, group) in shown.iter().map(|at| &groups[*at]).enumerate() {
        let place = inner.top(ROW, 0.);
        if i > 0 {
            ui::hairline(frame, look, place);
        }
        if ui::is_seen(place, area) {
            clicked = app(frame, look, Space(place), group).or(clicked);
        }
    }
    clicked
}

fn app(frame: &mut Frame<'_>, look: &Look, mut line: Space, group: &Group) -> Option<Clicked> {
    /// Of the two buttons, also where there are none: the system's, and
    /// other accounts', can't be ended.
    const ENDERS: f32 = 96.;
    let p = &look.palette;
    let mut side = Space(line.right(ENDERS, 0.));
    let clicked = if group.can_stop { enders(frame, look, &mut side, "app", group) } else { None };
    let middle = |place: Rect| Rect { y: place.y + (ROW - LINE) / 2., height: LINE, ..place };
    let place = middle(line.right(72., GAP));
    ui::text(frame, place, &amounts::memory(group.memory), FIGURE, p.text);
    let place = middle(line.right(60., GAP));
    ui::text(frame, place, &format!("{:.1}%", group.cpu), FIGURE, p.text);
    let count = group.processes.len();
    let times = if count > 1 { format!("×{count}") } else { String::new() };
    let beside = if count > 1 { frame.text_width(&times, TEXT).ceil() + 1. } else { 0. };
    let name = (frame.text_width(&group.name, TEXT).ceil() + 1.).min((line.0.width - beside - 8.).max(0.));
    let place = middle(line.left(name, 8.));
    ui::text(frame, place, &group.name, TEXT, p.text);
    ui::text(frame, middle(line.0), &times, TEXT, p.quiet);
    clicked
}

// MARK: Before

fn history(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    past: &Past,
    (range, metric): (Range, Metric),
) -> Option<Clicked> {
    let p = &look.palette;
    let ranges = Range::ALL.map(|one| {
        let button = Button { label: one.title(), chosen: Some(one == range), ..Button::default() };
        (RANGES + one as u64, button)
    });
    let side = ui::flow_width(frame, &ranges) + 1.;
    let is_wide = space.0.width >= WIDE;
    let mut head = Space(space.top(CONTROL, if is_wide { GAP } else { 0. }));
    let right = head.right(if is_wide { side } else { 0. }, 0.);
    head.paragraph(frame, past_load::TITLE, HEADING, p.text, 0.);
    let mut flow = if is_wide { Space(Rect { height: f32::MAX, ..right }) } else { *space };
    let chosen = ui::flow(frame, look, &mut flow, &ranges);
    if !is_wide {
        *space = flow;
    }
    let mut clicked = chosen.map(|at| Clicked::Range(Range::ALL[at]));

    let metrics = past.metrics();
    if metrics.is_empty() {
        let lines = frame.paragraph_lines(past_load::COLLECTING, space.0.width - INSET * 2., TEXT).max(1) as f32;
        let surface = space.top(lines * LINE + INSET * 2., SECTION);
        ui::surface(frame, look, surface);
        let mut inner = Space(surface).inset(INSET, INSET);
        inner.paragraph(frame, past_load::COLLECTING, TEXT, p.quiet, 0.);
    } else {
        // One that isn't in this range gives way to one that is.
        let metric = if metrics.contains(&metric) { metric } else { metrics[0] };
        let button = |one: &Metric| {
            let chosen = Some(*one == metric);
            (METRICS + *one as u64, Button { label: one.title(), chosen, ..Button::default() })
        };
        let buttons: Vec<_> = metrics.iter().map(button).collect();
        let inside = space.0.width - INSET * 2.;
        let height = ui::flow_height(frame, inside, &buttons) + GAP + LINE + 8. + Chart::height(PLOT);
        let surface = space.top(height + INSET * 2., SECTION);
        ui::surface(frame, look, surface);
        let mut inner = Space(Rect { height: f32::MAX, ..Space(surface).inset(INSET, INSET).0 });
        let chosen = ui::flow(frame, look, &mut inner, &buttons);
        clicked = chosen.map(|at| Clicked::Metric(metrics[at])).or(clicked);
        let note = inner.top(LINE, 8.);
        let place = inner.top(Chart::height(PLOT), 0.);
        plot(frame, look, (note, place), past, metric);
    }
    if !past.events.is_empty() {
        space.paragraph(frame, past_load::STOOD_OUT, HEADING, p.text, GAP);
        events(frame, look, space, &past.events);
    }
    clicked
}

fn plot(frame: &mut Frame<'_>, look: &Look, (note, place): (Rect, Rect), past: &Past, metric: Metric) {
    let p = &look.palette;
    // The second line has the strongest other colour, and a name.
    let colors = [p.depth[3], p.accent];
    let amounts = past.amounts(metric);
    let top = amounts.last().copied().unwrap_or(1.);
    let names: Vec<String> = amounts.iter().map(|amount| metric.amount(*amount)).collect();
    let chart = Chart::new(frame, place, &names);
    let lines = [0, 1].map(|line| -> Vec<Vec<[f32; 2]>> {
        let place = |part: Vec<[f64; 2]>| part.into_iter().map(|[across, up]| chart.at(across, up)).collect();
        past.line(metric, line).into_iter().map(place).collect()
    });
    if metric.lines().is_none() {
        lines[0].iter().for_each(|part| chart.area(frame, look, part));
    }
    chart.amounts(frame, look, amounts.iter().map(|amount| amount / top).zip(&names));
    for (parts, color) in lines.iter().zip(colors) {
        for part in parts {
            chart::line(frame, part, color);
            if let [alone] = part[..] {
                chart::dot(frame, alone, 3., color);
            }
        }
    }
    let times = past.times(chart.count()).into_iter().map(|(time, name)| (past.across(time), name));
    chart.times(frame, look, times);

    let pointed = chart.pointed(frame, CHART, &past.summary(metric)).and_then(|at| past.nearest(metric, at));
    if let Some((across, heights, _)) = &pointed {
        chart.marker(frame, look, *across);
        for (up, color) in heights.iter().zip(colors) {
            if let Some(up) = up {
                chart::dot(frame, chart.at(*across, *up), 8., color);
            }
        }
    }
    let mut note = Space(note);
    // From the right edge, so the second one first.
    let names = metric.lines().into_iter().flat_map(|names| [(names[1], colors[1]), (names[0], colors[0])]);
    for (name, color) in names {
        let width = frame.text_width(name, TEXT).ceil() + 1.;
        let mut key = Space(note.right(width + 14., GAP));
        let mark = key.left(8., 6.);
        chart::dot(frame, [mark.x + 4., mark.y + LINE / 2.], 8., color);
        ui::text(frame, key.0, name, TEXT, p.text);
    }
    let says = pointed.map_or_else(|| past.note(metric), |(_, _, says)| says);
    ui::text(frame, note.0, &says, TEXT, p.quiet);
}

fn events(frame: &mut Frame<'_>, look: &Look, space: &mut Space, list: &[Event]) {
    const AGO: f32 = 110.;
    let p = &look.palette;
    let surface = space.top(list.len() as f32 * ROW, SECTION);
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, 0.);
    for (i, event) in list.iter().enumerate() {
        let place = inner.top(ROW, 0.);
        if i > 0 {
            ui::hairline(frame, look, place);
        }
        let mut line = Space(place).inset(0., (ROW - LINE) / 2.);
        let color = if event.severity == Severity::Critical { p.hazard } else { p.caution };
        let mark = line.left(MARK, GAP);
        ui::icon(frame, "triangle-alert", mark, MARK - 2., color);
        let ago = line.right(AGO, GAP);
        ui::text(frame, ago, &dates::ago(event.at), LATER, p.quiet);
        let figure = line.right(frame.text_width(&event.summary, LATER).ceil() + 1., GAP);
        ui::text(frame, figure, &event.summary, LATER, p.quiet);
        ui::text(frame, line.0, &event.app, MEDIUM, p.text);
    }
}

// MARK: Heat

/// Every sensor and fan. Holding a fan stays with the command line, which
/// needs an administrator and gives it back however it ends.
fn heat(frame: &mut Frame<'_>, look: &Look, (space, area): (&mut Space, Rect), now: &Thermals) -> Option<Clicked> {
    let p = &look.palette;
    let missing = missing_sensors().unwrap_or_default();
    space.paragraph(frame, words::HEAT, HEADING, p.text, if missing.is_empty() { GAP } else { 0. });
    if !missing.is_empty() {
        space.paragraph(frame, missing, TEXT, p.quiet, GAP);
    }
    let sensor = |one: &ballast_core::monitor::thermal::Sensor| {
        ("thermometer", one.label.clone(), words::sensor(one), format!("{:.0} °C", one.celsius))
    };
    let fan = |one: &ballast_core::monitor::thermal::Fan| {
        ("fan", one.name.clone(), words::mode(one), format!("{} RPM", format::count(one.rpm)))
    };
    let rows: Vec<_> = now.sensors.iter().map(sensor).chain(now.fans.iter().map(fan)).collect();
    if rows.is_empty() {
        let surface = space.top(LINE + INSET * 2., SECTION);
        ui::surface(frame, look, surface);
        ui::text(frame, Space(surface).inset(INSET, INSET).0, words::NO_HEAT, TEXT, p.quiet);
        return None;
    }
    let hold = words::hold_command(&now.fans);
    let surface = space.top(rows.len() as f32 * ROW, if hold.is_some() { GAP } else { SECTION });
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, 0.);
    for (i, (icon, name, note, figure)) in rows.iter().enumerate() {
        let place = inner.top(ROW, 0.);
        if i > 0 {
            ui::hairline(frame, look, place);
        }
        if !ui::is_seen(place, area) {
            continue;
        }
        let mut line = Space(place).inset(0., (ROW - LINE) / 2.);
        let mark = line.left(MARK, GAP);
        ui::icon(frame, icon, mark, MARK, p.depth[3]);
        let right = line.right(86., GAP);
        ui::text(frame, right, figure, FIGURE, p.text);
        // The name matters more, where there isn't room for both.
        let wanted = frame.text_width(name, TEXT).ceil() + 1.;
        let left = line.left(wanted, GAP);
        ui::text(frame, left, name, TEXT, p.text);
        ui::text(frame, line.0, note, LATER, p.quiet);
    }
    let command = hold?;
    space.paragraph(frame, words::HOLD, TEXT, p.quiet, 0.);
    let mut line = Space(space.top(CONTROL, SECTION));
    let copy = Button { label: "Copy Command", icon: Some("copy"), is_icon_only: true, ..Button::default() };
    let width = (frame.text_width(&command, MEDIUM).ceil() + 1.).min(line.0.width - CONTROL - GAP);
    let place = Space(line.left(width, GAP)).inset(0., (CONTROL - LINE) / 2.).0;
    ui::text(frame, place, &command, MEDIUM, p.text);
    copy.show(frame, look, COPY, line.left(CONTROL, 0.)).then_some(Clicked::Copy(command))
}

#[cfg(test)]
pub mod tests {
    use ballast_core::monitor::groups::Kind;
    use ballast_core::monitor::snapshot::{Battery, Program};
    use ballast_core::monitor::thermal::{Fan, Sensor, SensorGroup};

    use super::*;

    impl Performance {
        pub fn is_watching(&self) -> bool {
            self.watching.is_some()
        }

        /// As if a reading was on its way, which never comes.
        pub fn watch_nothing(&mut self) {
            let (ask, asked) = mpsc::channel();
            let (news, report) = Background::pair(bhoo::Waker::default());
            std::mem::forget((asked, report));
            (self.watching, self.read_again_at) = (Some(Watching { ask, news, next: None }), f64::MAX);
        }

        pub fn look_for(&mut self, text: &str) {
            self.search.set_text(text);
        }
    }

    /// A busy laptop. It measures nothing.
    pub fn still() -> Performance {
        let program =
            |name: &str| Program { name: name.into(), path: format!("/opt/{name}"), own: true, ..Program::default() };
        let group = |name: &str, pid: u32, cpu: f64, can_stop: bool| {
            let process =
                ballast_core::monitor::snapshot::Process { pid, program: program(name).into(), ..Default::default() };
            let processes = vec![process.clone(), process];
            let (id, name) = (format!("/opt/{name}"), name.into());
            Group { id, name, primary: pid, cpu, memory: u64::from(pid) << 20, can_stop, processes, ..Group::default() }
        };
        let long = "An app with a name that is longer than any window is wide, whatever it does there";
        let mut groups = vec![group(long, 900, 312.4, true), group("Mail", 4_000, 5., true)];
        groups.extend((0..60).map(|i| group(&format!("service-{i}"), 10 + i, 0.1, i % 2 == 0)));
        let mut now = Snapshot { gpu: Some(0.4), uptime: 90_000., ..Snapshot::default() };
        now.cpu.per_core = (0..16).map(|i| f64::from(i) / 15.).collect();
        now.cpu.load = Some([9.6, 4., 2.]);
        (now.memory.total, now.memory.used, now.memory.swap_total) = (16 << 30, 12 << 30, 2 << 30);
        now.battery = Some(Battery { percent: 64, minutes_left: Some(95), ..Battery::default() });
        let (severity, kind) = (Severity::Critical, Kind::Cpu);
        now.culprits = vec![Culprit { group: groups[0].clone(), severity, kind, summary: "312% CPU".into() }];
        now.groups = groups;
        let sensor = |i: i32| Sensor {
            key: format!("k{i}"),
            label: format!("A sensor with quite a long name, number {i}"),
            group: SensorGroup::Cpu,
            celsius: 60. + f64::from(i),
            limit: Some(100.),
        };
        now.thermals.sensors = (0..6).map(sensor).collect();
        now.thermals.fans =
            vec![Fan { name: "Fan 1".into(), rpm: 1_200, max_rpm: 4_000, can_set: true, ..Fan::default() }];
        let mut trail = Trail::default();
        for i in 0..70 {
            now.cpu.total = f64::from(i % 10) / 10.;
            trail.add(&now);
        }
        Performance { now: Some(now), trail, past: Some(past()), ..Performance::default() }
    }

    fn past() -> Past {
        let point = |i: i64| ballast_core::monitor::history::Point {
            at: 1_798_000_000 + i * 15,
            cpu: (i % 10) as f64 / 10.,
            down: 3e6,
            cpu_celsius: Some(50.),
            battery: Some(50),
            ..Default::default()
        };
        let event = Event {
            at: 1_798_000_000,
            app: "A compiler with a name that is longer than any window is wide, and then some more".into(),
            summary: "312% CPU".into(),
            severity: Severity::Critical,
            cpu: 312.,
            memory: 0,
        };
        Past::of((0..240).map(point).collect(), vec![event])
    }
}
