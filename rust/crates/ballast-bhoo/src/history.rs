//! The last cleanups, newest first, and Put Back while their things are
//! still in the Trash.

use std::collections::HashSet;

use ballast_app::engine::{self, Past};
use ballast_app::history as words;
use ballast_app::report::{back, restored};
use bhoo::{Background, Frame, Rect, TextStyle};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MEDIUM, Scroller, Space, TEXT};

const PAGE: u64 = 3000;

const MARK: f32 = 19.;
/// Inside the surface, and between the parts of a row.
const INSET: f32 = 16.;
/// Of the line that shows the items.
const LINK: f32 = 24.;
/// Between two items, and over them.
const BETWEEN: f32 = 4.;
const SIZE: TextStyle = TextStyle { align: 2, ..MEDIUM };

enum Action {
    Toggle(String),
    PutBack(String),
}

#[derive(Default)]
pub struct History {
    /// None until the log and the Trash have been read.
    past: Option<Vec<Past>>,
    reading: Option<Background<Vec<Past>>>,
    /// After which work it was read: each can change what's in the Trash.
    read_after: Option<u64>,
    open: HashSet<String>,
    scroll: Scroller,
}

/// The widths and heights of a row's parts.
struct Shape {
    words: f32,
    side: f32,
    title: f32,
    state: f32,
    /// The line that shows and hides the items.
    link: f32,
    /// The items, when they show, and "and 4 more".
    items: usize,
    more: Option<String>,
    /// What Put Back left.
    returned: Option<(String, Vec<String>)>,
    returned_height: f32,
}

impl History {
    /// The page was opened: a cleanup elsewhere, or an emptied Trash, shows.
    pub fn look_again(&mut self) {
        self.read_after = None;
    }

    pub fn is_up_to_date(&self, state: &State) -> bool {
        self.read_after == Some(state.ended)
    }

    fn listen(&mut self, state: &State) {
        if let Some(reading) = &self.reading {
            let (past, is_done) = (reading.take(), reading.is_done());
            if past.is_some() || is_done {
                self.reading = None;
            }
            self.past = past.or(self.past.take());
        }
        if self.reading.is_none() && !self.is_up_to_date(state) && !state.is_changing_files() {
            self.read_after = Some(state.ended);
            self.reading = Some(state.read(engine::history));
        }
    }

    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        self.listen(state);
        let p = &look.palette;
        let (past, open, mut action) = (&self.past, &self.open, None);
        self.scroll.show(frame, PAGE, area, state.are_arrows_free, |frame, mut space| {
            space.paragraph(frame, words::TITLE, HEADING, p.text, 0.);
            space.paragraph(frame, &words::note(), TEXT, p.quiet, 16.);
            match past {
                None => {
                    let surface = space.top(LINE + INSET * 2., 16.);
                    ui::surface(frame, look, surface);
                    ui::text(frame, Space(surface).inset(INSET, INSET).0, "Reading the history…", TEXT, p.quiet);
                }
                Some(past) if past.is_empty() => {
                    let surface = space.top(240., 16.);
                    ui::surface(frame, look, surface);
                    let inside = Space(surface).inset(INSET, 0.).0;
                    ui::empty(frame, look, inside, "history", words::NOTHING, &words::nothing_note());
                }
                Some(past) => {
                    let width = space.0.width - INSET * 2.;
                    let rows: Vec<(&Past, words::Row, Shape)> = past
                        .iter()
                        .map(|past| {
                            let row = words::row(past);
                            let shape = Shape::of(frame, width, past, &row, open.contains(&past.record.id), state);
                            (past, row, shape)
                        })
                        .collect();
                    let surface = space.top(rows.iter().map(|(_, _, shape)| shape.height()).sum(), 16.);
                    ui::surface(frame, look, surface);
                    let mut inner = Space(surface).inset(INSET, 0.);
                    for (i, (past, row, shape)) in rows.iter().enumerate() {
                        let place = inner.top(shape.height(), 0.);
                        if i > 0 {
                            ui::hairline(frame, look, place);
                        }
                        // Far more can be open than fits in the window.
                        if is_seen(place, area) {
                            let is_busy = state.job.is_some();
                            action = show_row(frame, look, (place, area), past, row, shape, is_busy).or(action.take());
                        }
                    }
                }
            }
            space.paragraph(frame, words::LIMITS, TEXT, p.quiet, 0.);
            space
        });
        match action {
            Some(Action::Toggle(id)) => {
                if !self.open.remove(&id) {
                    self.open.insert(id);
                }
            }
            Some(Action::PutBack(id)) => state.put_back(id),
            None => return,
        }
        frame.request_animation();
    }
}

/// Whether any of it is in the window, or close enough for Tab to get there.
fn is_seen(place: Rect, area: Rect) -> bool {
    place.y + place.height > area.y - area.height && place.y < area.y + area.height * 2.
}

fn put_back_button(past: &Past) -> Button<'static> {
    Button { label: "Put Back", icon: Some("undo-2"), is_disabled: past.pending == 0, ..Button::default() }
}

impl Shape {
    fn of(frame: &Frame<'_>, width: f32, past: &Past, row: &words::Row, is_open: bool, state: &State) -> Self {
        let record = &past.record;
        let size = frame.text_width(&row.size, SIZE).ceil() + 1.;
        let side = if past.pending > 0 { size.max(put_back_button(past).width(frame)) } else { size };
        let words = width - MARK - INSET - side - INSET;
        let lines = |text: &str, style| frame.paragraph_lines(text, words, style).max(1) as f32 * LINE;
        let (items, more) = words::items(record);
        let returned = state.returned.of(&record.id).filter(|put_back| !put_back.problems.is_empty());
        let returned = returned.map(|put_back| (restored(put_back), put_back.problems.clone()));
        let returned_height = returned.as_ref().map_or(0., |(title, problems)| {
            BETWEEN + lines(title, MEDIUM) + problems.iter().map(|problem| lines(problem, TEXT)).sum::<f32>()
        });
        Self {
            words,
            side,
            title: lines(&row.title, MEDIUM),
            state: lines(&row.state, TEXT),
            link: if record.items.len() > 1 { LINK } else { 0. },
            items: if is_open { items.len() } else { 0 },
            more: more.filter(|_| is_open),
            returned,
            returned_height,
        }
    }

    fn height(&self) -> f32 {
        let items = self.items + usize::from(self.more.is_some());
        let list = if items > 0 { items as f32 * (LINE + BETWEEN) } else { 0. };
        // There's always room for Put Back, so that nothing moves when it goes.
        let words = self.title + LINE + self.state + self.link + list + self.returned_height;
        GAP * 2. + words.max(LINE + 8. + CONTROL)
    }
}

fn show_row(
    frame: &mut Frame<'_>,
    look: &Look,
    (place, area): (Rect, Rect),
    past: &Past,
    row: &words::Row,
    shape: &Shape,
    is_busy: bool,
) -> Option<Action> {
    let p = &look.palette;
    let record = &past.record;
    let mut action = None;
    let mut line = Space(place).inset(0., GAP);
    let mark = Rect { height: LINE, ..line.left(MARK, INSET) };
    ui::icon(frame, row.icon, mark, MARK, p.depth[3]);
    let mut side = Space(line.right(shape.side, INSET));
    let size = side.top(LINE, 8.);
    ui::text(frame, size, &row.size, SIZE, p.text);

    let mut words = Space(Rect { width: shape.words, ..line.0 });
    words.paragraph(frame, &row.title, MEDIUM, p.text, 0.);
    let mut names = Space(words.top(LINE, 0.));
    if let Some(more) = &row.more {
        // Right after the names, which are cut before it is.
        let width = frame.text_width(more, TEXT).ceil() + 1.;
        let first = frame.text_width(&row.names, TEXT).ceil() + 1.;
        names.0.width = names.0.width.min(first + 4. + width);
        ui::text(frame, names.right(width, 4.), more, TEXT, p.quiet);
    }
    ui::text(frame, names.0, &row.names, TEXT, p.quiet);
    words.paragraph(frame, &row.state, TEXT, p.quiet, 0.);
    if shape.link > 0. {
        let label = if shape.items > 0 { "Hide Items" } else { "Show Items" };
        let link = Button { label, is_link: true, ..Button::default() };
        let under = words.top(shape.link, 0.);
        // Its letters begin where the others do.
        let bounds = Rect { x: under.x - 4., width: link.width(frame), ..under };
        if link.show(frame, look, ui::id_of("items", &record.id), bounds) {
            action = Some(Action::Toggle(record.id.clone()));
        }
    }
    if shape.items > 0 {
        for (name, size) in words::items(record).0 {
            words.top(BETWEEN, 0.);
            let mut line = Space(words.top(LINE, 0.));
            if line.0.y + LINE < area.y || line.0.y > area.y + area.height {
                continue;
            }
            let right = line.right(frame.text_width(&size, TEXT).ceil() + 1., GAP);
            ui::text(frame, right, &size, TextStyle { align: 2, ..TEXT }, p.quiet);
            let name = ui::shortened_in_the_middle(frame, &name, line.0.width, TEXT);
            ui::text(frame, line.0, &name, TEXT, p.text);
        }
        if let Some(more) = &shape.more {
            words.top(BETWEEN, 0.);
            let line = words.top(LINE, 0.);
            ui::text(frame, line, more, TEXT, p.quiet);
        }
    }
    if let Some((title, problems)) = &shape.returned {
        words.top(BETWEEN, 0.);
        words.paragraph(frame, title, MEDIUM, p.text, 0.);
        for problem in problems {
            words.paragraph(frame, problem, TEXT, p.quiet, 0.);
        }
    }
    if past.pending > 0 {
        let hint = format!("Moves {}", back(past.pending));
        let button = Button { is_disabled: is_busy, hint: &hint, ..put_back_button(past) };
        let bounds = side.top(CONTROL, 0.);
        let width = button.width(frame);
        let bounds = Rect { x: bounds.x + bounds.width - width, width, ..bounds };
        if button.show(frame, look, ui::id_of("put back", &record.id), bounds) {
            action = Some(Action::PutBack(record.id.clone()));
        }
    }
    action
}

#[cfg(test)]
pub mod tests {
    use ballast_core::catalog::CleanAction;
    use ballast_core::cleaner::PlanItem;
    use ballast_core::history::{CleanedItem, CleanupRecord, Origin};
    use ballast_core::reclaim::Reclaim;
    use ballast_core::safety::Safety;

    use super::*;

    /// Without this computer's own history being read.
    pub fn still(past: Vec<Past>) -> History {
        History { past: Some(past), read_after: Some(0), ..History::default() }
    }

    /// A cleanup of so many things, and how many of them are in the Trash.
    pub fn past(id: &str, count: usize, (trashed, pending): (usize, usize)) -> Past {
        let mut record = CleanupRecord::new(false, Origin::Agent);
        record.id = id.into();
        for i in 0..count {
            let item = PlanItem {
                name: format!("a much longer name than fits for thing {i}"),
                path: format!("/x/{i}"),
                bytes: 1000,
                reclaim: Reclaim::exactly(1000),
                action: CleanAction::Remove,
                is_directory: true,
                safety: Safety::safe(""),
                included: false,
            };
            record.items.push(CleanedItem::new(&item, Vec::new()));
        }
        Past { record, trashed, pending }
    }
}
