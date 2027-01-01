//! What music and media apps keep: some can be cleaned from here, for the
//! rest it says how to do it in the app.

use ballast_app::cleanup::{can_tick, verdict};
use ballast_app::media as words;
use ballast_app::tools::{self, Media as Found};
use ballast_core::Result;
use bhoo::{Background, ControlOptions, Frame, Rect, TextStyle};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MEDIUM, Scroller, Space, TEXT};

const PAGE: u64 = 2200;

const MARK: f32 = 17.;
/// Inside the surface, and between the parts of a row.
const INSET: f32 = 16.;
/// With less than this, the buttons go under the words.
const WIDE: f32 = 620.;
const SIZE: TextStyle = TextStyle { align: 2, ..MEDIUM };

/// What was clicked. Done after everything is drawn, for the next frame.
enum Clicked {
    Clean(usize),
    Explore(usize),
}

#[derive(Default)]
pub struct Media {
    /// None until it has been looked for.
    found: Option<Vec<Found>>,
    reading: Option<Background<Result<Vec<Found>>>>,
    /// After which work it was read: each can change what's there.
    read_after: Option<u64>,
    error: Option<String>,
    scroll: Scroller,
}

impl Media {
    /// The page was opened: an app that was closed meanwhile shows.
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
                Some(Ok(found)) => (self.found, self.error) = (Some(found), None),
                Some(Err(error)) => (self.found, self.error) = (None, Some(error.to_string())),
                None => {}
            }
        }
        if self.reading.is_none() && self.read_after != Some(state.ended) && !state.is_changing_files() {
            self.read_after = Some(state.ended);
            self.reading = Some(state.read(tools::media));
        }
    }

    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        self.listen(state);
        let p = &look.palette;
        let (found, error, mut clicked) = (&self.found, &self.error, None);
        self.scroll.show(frame, PAGE, area, state.are_arrows_free, |frame, mut space| {
            space.paragraph(frame, words::TITLE, HEADING, p.text, 0.);
            space.paragraph(frame, &words::note(), TEXT, p.quiet, INSET);
            match found.as_deref() {
                None => {
                    let note = error.as_deref().unwrap_or(words::READING);
                    let lines = frame.paragraph_lines(note, space.0.width - INSET * 2., TEXT).max(1) as f32;
                    let surface = space.top(LINE * lines + INSET * 2., 0.);
                    ui::surface(frame, look, surface);
                    Space(surface).inset(INSET, INSET).paragraph(frame, note, TEXT, p.quiet, 0.);
                }
                Some([]) => {
                    let surface = space.top(240., 0.);
                    ui::surface(frame, look, surface);
                    let inside = Space(surface).inset(INSET, 0.).0;
                    ui::empty(frame, look, inside, "music", words::NOTHING, &words::nothing_note());
                }
                Some(found) => clicked = list(frame, look, (&mut space, area), found, state),
            }
            space
        });
        let Some(found) = &self.found else { return };
        match clicked {
            Some(Clicked::Clean(at)) => found[at].item.iter().for_each(|item| state.ask_to_clean_one(item)),
            Some(Clicked::Explore(at)) => state.show_in_explorer(found[at].place.path.clone()),
            None => return,
        }
        frame.request_animation();
    }
}

fn clean_button() -> Button<'static> {
    Button { label: "Clean…", ..Button::default() }
}

/// The widths of a row's parts, the same in all of them, so that the sizes
/// are on one edge.
struct Columns {
    words: f32,
    size: f32,
    buttons: f32,
    is_wide: bool,
}

fn list(
    frame: &mut Frame<'_>,
    look: &Look,
    (space, area): (&mut Space, Rect),
    found: &[Found],
    state: &State,
) -> Option<Clicked> {
    let rows: Vec<words::Row> = found.iter().map(words::row).collect();
    let size = rows.iter().map(|row| frame.text_width(&row.size, SIZE)).fold(0., f32::max).ceil() + 1.;
    let clean = if found.iter().any(|one| one.item.is_some()) { clean_button().width(frame) + 4. } else { 0. };
    let (buttons, is_wide) = (clean + CONTROL, space.0.width >= WIDE);
    let words = space.0.width - INSET * 2. - MARK - GAP - size - INSET - if is_wide { buttons + INSET } else { 0. };
    let columns = Columns { words, size, buttons, is_wide };
    let height = |row: &words::Row| {
        let notes: usize = row.notes.iter().map(|note| frame.paragraph_lines(note, words, TEXT).max(1)).sum();
        GAP * 2. + LINE * (2 + notes) as f32 + if is_wide { 0. } else { 8. + CONTROL }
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
        if ui::is_seen(place, area) {
            clicked = show_row(frame, look, place, row, &columns, (at, &found[at]), state).or(clicked);
        }
    }
    clicked
}

fn show_row(
    frame: &mut Frame<'_>,
    look: &Look,
    place: Rect,
    row: &words::Row,
    columns: &Columns,
    (at, one): (usize, &Found),
    state: &State,
) -> Option<Clicked> {
    let p = &look.palette;
    let (mut clicked, path) = (None, &one.place.path);
    let mut line = Space(place).inset(0., GAP);
    let mark = Rect { height: LINE, ..line.left(MARK, GAP) };
    let (id, options) = (ui::id_of("verdict", path), ControlOptions { tab_stop: false, ..ControlOptions::default() });
    let response = frame.control(id, mark, verdict(row.level), options);
    ui::verdict(frame, look, row.level, mark, MARK);
    frame.tooltip(id ^ (1 << 40), response, verdict(row.level));
    let wide = columns.is_wide.then(|| {
        let side = line.right(columns.buttons, INSET);
        Rect { y: side.y - (CONTROL - LINE) / 2., ..side }
    });
    let size = Rect { height: LINE, ..line.right(columns.size, INSET) };
    ui::text(frame, size, &row.size, SIZE, p.text);

    let mut words = Space(Rect { width: columns.words, ..line.0 });
    let name = words.top(LINE, 0.);
    ui::text(frame, name, &row.name, MEDIUM, p.text);
    let under = words.top(LINE, 0.);
    let short = ui::shortened_in_the_middle(frame, &row.at, under.width, TEXT);
    ui::text(frame, under, &short, TEXT, p.quiet);
    for note in &row.notes {
        words.paragraph(frame, note, TEXT, p.quiet, 0.);
    }

    let buttons = wide.unwrap_or_else(|| {
        words.top(8., 0.);
        words.0
    });
    let mut buttons = Space(Rect { height: CONTROL, ..buttons });
    let clean = one.item.as_ref().map(|item| Button {
        is_disabled: state.job.is_some() || state.settings_error.is_some() || !can_tick(item),
        ..clean_button()
    });
    let explore =
        Button { label: "Show in Explorer", icon: Some("folder-tree"), is_icon_only: true, ..Button::default() };
    // At the edge of the surface, or where the words begin.
    let explored = columns.is_wide.then(|| buttons.right(CONTROL, 4.));
    if let Some(clean) = clean {
        let width = clean.width(frame);
        let place = if columns.is_wide { buttons.right(width, 0.) } else { buttons.left(width, 4.) };
        if clean.show(frame, look, ui::id_of("clean", path), place) {
            clicked = Some(Clicked::Clean(at));
        }
    }
    let place = explored.unwrap_or_else(|| buttons.left(CONTROL, 0.));
    if explore.show(frame, look, ui::id_of("explore", path), place) {
        clicked = Some(Clicked::Explore(at));
    }
    clicked
}

#[cfg(test)]
pub mod tests {
    use ballast_core::catalog::CleanAction;
    use ballast_core::cleaner::PlanItem;
    use ballast_core::media::{Location, entries};
    use ballast_core::reclaim::Reclaim;
    use ballast_core::safety::{Level, Safety};
    use ballast_core::system::System;

    use super::*;

    fn place(path: &str, bytes: i64, safety: Safety, can_clean: bool) -> Found {
        let entry = entries(System::CURRENT).next().unwrap();
        let item = can_clean.then(|| PlanItem {
            name: entry.name.clone(),
            path: path.into(),
            bytes,
            reclaim: Reclaim::exactly(bytes),
            action: CleanAction::Remove,
            is_directory: true,
            safety: safety.clone(),
            included: false,
        });
        let place = Location {
            entry,
            path: path.into(),
            bytes,
            own_bytes: bytes / 2,
            safety,
            app: Some("Spotify".into()),
            action: can_clean.then_some(CleanAction::Remove),
            covered_by: None,
        };
        Found { place, item }
    }

    /// Something to clean, something to quit an app for first, and something
    /// only its app can clean. Nothing is looked for.
    pub fn still() -> Media {
        let long = "Songs and podcasts you downloaded. They have to be fetched again, which can take a while.";
        let found = vec![
            place("/h/.cache/spotify", 4_000_000_000, Safety::safe("It fills again as you listen."), true),
            place(
                "/h/open",
                2_000_000_000,
                Safety { level: Level::QuitFirst, ..Safety::safe("Spotify is open.") },
                true,
            ),
            place("/h/a/rather/long/path/to/what/was/downloaded/offline", 800_000_000, Safety::caution(long), false),
        ];
        Media { found: Some(found), read_after: Some(0), ..Media::default() }
    }

    pub fn empty() -> Media {
        Media { found: Some(Vec::new()), ..still() }
    }
}
