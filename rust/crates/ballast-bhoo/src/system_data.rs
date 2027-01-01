//! What's outside the home folder and the apps, and deleted files that still
//! take space because a program has them open.

use ballast_app::system_data::{self as words, Row};
use ballast_app::tools;
use ballast_core::Result;
use ballast_core::system_data::Report;
use bhoo::{Background, Frame, Rect, TextStyle};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MEDIUM, Scroller, Space, TALL, TEXT};

const PAGE: u64 = 2300;
const AGAIN: u64 = 2301;
const MEASURE: u64 = 2302;

const MARK: f32 = 18.;
/// Inside a surface, and between the parts of a row.
const INSET: f32 = 16.;
const SECTION: f32 = 24.;
/// With less than this, a row's button goes under its size, and the page's
/// under its words.
const WIDE: f32 = 620.;
const SIZE: TextStyle = TextStyle { align: 2, ..MEDIUM };

/// What was clicked. Done after everything is drawn, for the next frame.
enum Clicked {
    Again,
    Measure,
    Explore(String),
}

/// A report in words, made once.
struct Shown {
    title: String,
    parts: Vec<Row>,
    /// None where there can't be any.
    open: Option<Vec<Row>>,
}

impl Shown {
    fn of(report: &Report) -> Self {
        Self { title: words::title(Some(report)), parts: words::parts(report), open: words::open_files(report) }
    }
}

#[derive(Default)]
pub struct SystemData {
    /// None until it has been added up.
    shown: Option<Shown>,
    reading: Option<Background<Result<Report>>>,
    /// After which work it was read. Opening the page again isn't a reason
    /// to: it can take many seconds of the system's own tools.
    read_after: Option<u64>,
    error: Option<String>,
    scroll: Scroller,
}

impl SystemData {
    fn listen(&mut self, state: &State) {
        if let Some(reading) = &self.reading {
            let (report, is_done) = (reading.take(), reading.is_done());
            if report.is_some() || is_done {
                self.reading = None;
            }
            match report {
                Some(Ok(report)) => (self.shown, self.error) = (Some(Shown::of(&report)), None),
                Some(Err(error)) => (self.shown, self.error) = (None, Some(error.to_string())),
                None => {}
            }
        }
        if self.reading.is_none() && self.read_after != Some(state.ended) && !state.is_changing_files() {
            self.read_after = Some(state.ended);
            self.reading = Some(state.read(tools::system_data));
        }
    }

    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        self.listen(state);
        let (shown, error, is_reading) = (&self.shown, &self.error, self.reading.is_some());
        let mut clicked = None;
        self.scroll.show(frame, PAGE, area, state.are_arrows_free, |frame, mut space| {
            clicked = head(frame, look, &mut space, shown.as_ref(), is_reading, state);
            let Some(shown) = shown else {
                note(frame, look, &mut space, error.as_deref().unwrap_or(words::READING));
                return space;
            };
            clicked = list(frame, look, (&mut space, area), &shown.parts).or(clicked.take());
            if let Some(open) = &shown.open {
                space.top(SECTION, 0.);
                space.paragraph(frame, words::OPEN, HEADING, look.palette.text, 0.);
                space.paragraph(frame, words::OPEN_NOTE, TEXT, look.palette.quiet, GAP);
                if open.is_empty() {
                    note(frame, look, &mut space, words::NONE_OPEN);
                } else {
                    list(frame, look, (&mut space, area), open);
                }
            }
            space
        });
        match clicked {
            Some(Clicked::Again) => self.read_after = None,
            Some(Clicked::Measure) => state.scan_locked(),
            Some(Clicked::Explore(path)) => state.show_in_explorer(path),
            None => return,
        }
        frame.request_animation();
    }
}

fn head(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    shown: Option<&Shown>,
    is_reading: bool,
    state: &State,
) -> Option<Clicked> {
    let p = &look.palette;
    let mut clicked = None;
    let is_busy = state.job.is_some();
    let again = Button { label: "Look Again", icon: Some("refresh-cw"), is_icon_only: true, ..Button::default() };
    let again = Button { is_disabled: is_reading || is_busy, ..again };
    let can_measure = words::can_measure(state.loaded.as_ref().map_or(0, |loaded| loaded.locked));
    let measure =
        Button { label: words::MEASURE, hint: words::MEASURE_HINT, is_disabled: is_busy, ..Button::default() };
    let measure = can_measure.then_some(measure);
    let is_wide = space.0.width >= WIDE;

    let mut line = *space;
    let place = Rect { height: CONTROL, ..line.right(CONTROL, GAP) };
    if again.show(frame, look, AGAIN, place) {
        clicked = Some(Clicked::Again);
    }
    if let Some(measure) = measure.as_ref().filter(|_| is_wide) {
        let place = Rect { height: CONTROL, ..line.right(measure.width(frame), INSET) };
        if measure.show(frame, look, MEASURE, place) {
            clicked = Some(Clicked::Measure);
        }
    }
    let title = shown.map_or_else(|| words::title(None), |shown| shown.title.clone());
    let top = line.top(TALL, 0.);
    ui::text(frame, top, &title, HEADING, p.text);
    line.paragraph(frame, words::NOTE, TEXT, p.quiet, INSET);
    space.top(line.0.y - space.0.y, 0.);
    if let Some(measure) = measure.as_ref().filter(|_| !is_wide) {
        let place = Rect { width: measure.width(frame), ..space.top(CONTROL, INSET) };
        if measure.show(frame, look, MEASURE, place) {
            clicked = Some(Clicked::Measure);
        }
    }
    clicked
}

/// Words on a surface, where there's no list.
fn note(frame: &mut Frame<'_>, look: &Look, space: &mut Space, text: &str) {
    let lines = frame.paragraph_lines(text, space.0.width - INSET * 2., TEXT).max(1) as f32;
    let surface = space.top(LINE * lines + INSET * 2., 0.);
    ui::surface(frame, look, surface);
    Space(surface).inset(INSET, INSET).paragraph(frame, text, TEXT, look.palette.quiet, 0.);
}

fn list(frame: &mut Frame<'_>, look: &Look, (space, area): (&mut Space, Rect), rows: &[Row]) -> Option<Clicked> {
    let p = &look.palette;
    let is_wide = space.0.width >= WIDE;
    let size = rows.iter().map(|row| frame.text_width(&row.size, SIZE)).fold(0., f32::max).ceil() + 1.;
    // There's always room for the button, so that the sizes are on one edge.
    let has_button = rows.iter().any(|row| row.path.is_some());
    let button = if is_wide && has_button { GAP + CONTROL } else { 0. };
    let words = space.0.width - INSET * 2. - MARK - GAP - size - button - INSET;
    let height = |row: &Row| {
        let lines: usize = row.lines.iter().map(|line| frame.paragraph_lines(line, words, TEXT).max(1)).sum();
        let side = if row.path.is_some() && !is_wide { LINE + CONTROL } else { LINE };
        GAP * 2. + (LINE * (1 + lines) as f32).max(side)
    };
    let heights: Vec<f32> = rows.iter().map(height).collect();
    let surface = space.top(heights.iter().sum(), 0.);
    ui::surface(frame, look, surface);
    let (mut inner, mut clicked) = (Space(surface).inset(INSET, 0.), None);
    for (at, (row, height)) in rows.iter().zip(heights).enumerate() {
        let place = inner.top(height, 0.);
        if at > 0 {
            ui::hairline(frame, look, place);
        }
        if !ui::is_seen(place, area) {
            continue;
        }
        let mut line = Space(place).inset(0., GAP);
        let mark = Rect { height: LINE, ..line.left(MARK, GAP) };
        ui::icon(frame, row.icon, mark, MARK, p.depth[3]);
        let beside = (button > 0.).then(|| line.right(CONTROL, GAP));
        let mut side = Space(line.right(size, INSET));
        let top = side.top(LINE, 0.);
        ui::text(frame, top, &row.size, SIZE, p.text);
        if let Some(path) = &row.path {
            let explore = Button { label: "Show in Explorer", icon: Some("folder-tree"), ..Button::default() };
            let explore = Button { is_icon_only: true, ..explore };
            let under = Rect { x: side.0.x + size - CONTROL, width: CONTROL, height: CONTROL, ..side.0 };
            let place = beside.map_or(under, |b| Rect { y: b.y - (CONTROL - LINE) / 2., height: CONTROL, ..b });
            if explore.show(frame, look, ui::id_of("system", path), place) {
                clicked = Some(Clicked::Explore(path.clone()));
            }
        }
        let mut space = Space(Rect { width: words, ..line.0 });
        let top = space.top(LINE, 0.);
        ui::text(frame, top, &row.name, MEDIUM, p.text);
        for line in &row.lines {
            space.paragraph(frame, line, TEXT, p.quiet, 0.);
        }
    }
    clicked
}

#[cfg(test)]
pub mod tests {
    use ballast_core::open_deleted::Holder;
    use ballast_core::system_data::Part;

    use super::*;

    /// Two folders, something only the system knows about, and a program
    /// with deleted files. Nothing is added up.
    pub fn still() -> SystemData {
        let part = |name: &str, detail: &str, bytes, path: Option<&str>| Part {
            name: name.into(),
            detail: detail.into(),
            bytes,
            path: path.map(str::to_owned),
        };
        let logs = "sudo journalctl --vacuum-size=200M keeps the newest 200 MB.";
        let report = Report {
            total: 60_000_000_000,
            folders: vec![
                part("Installed software", "Programs from your package manager.", 40_000_000_000, Some("/usr")),
                part("System logs", logs, 15_000_000_000, Some("/var/log")),
                part("Not measured", "Space Ballast couldn't look inside: 3 locked folders.", 5_000_000_000, None),
            ],
            open_deleted: vec![Holder { pid: 7, name: "player".into(), bytes: 90_000_000, files: 2 }],
            ..Report::default()
        };
        SystemData { shown: Some(Shown::of(&report)), read_after: Some(0), ..SystemData::default() }
    }

    pub fn is_reading(page: &SystemData) -> bool {
        page.reading.is_some()
    }
}
