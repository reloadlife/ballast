//! The disks other than the one Ballast runs on: each has an index of its
//! own, made only when asked for.

use ballast_app::drives::{self as words, Row};
use ballast_app::engine::DiskId;
use ballast_app::text;
use ballast_core::volumes::{Disk, UnsupportedVolume};
use bhoo::{Frame, Rect};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MEDIUM, Scroller, Space, TEXT};

const PAGE: u64 = 6000;
const LOOK: u64 = 6001;

const SECTION: f32 = 24.;
/// Inside a surface, and between the parts of a row.
const INSET: f32 = 16.;
const MARK: f32 = 20.;
/// The line that shows how full a drive is, with the space over it.
const BAR: f32 = 12.;
const WIDEST_BAR: f32 = 320.;
/// With less than this beside them, a row's buttons go under its words.
const WORDS: f32 = 260.;

/// What was clicked. Done after everything is drawn, for the next frame.
#[derive(Clone, Copy)]
enum Action {
    Forget,
    Clean,
    Explore,
    Scan,
}

#[derive(Default)]
pub struct Drives {
    scroll: Scroller,
}

impl Drives {
    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        let (mut clicked, mut looks_again) = (None, false);
        self.scroll.show(frame, PAGE, area, state.are_arrows_free, |frame, mut space| {
            looks_again = header(frame, look, &mut space);
            match &state.drives {
                None => {
                    let surface = space.top(LINE + INSET * 2., SECTION);
                    ui::surface(frame, look, surface);
                    let note = words::not_yet(state.is_looking_for_drives());
                    ui::text(frame, Space(surface).inset(INSET, INSET).0, note, TEXT, look.palette.quiet);
                }
                Some(drives) if drives.disks.is_empty() => {
                    let surface = space.top(240., SECTION);
                    ui::surface(frame, look, surface);
                    let inside = Space(surface).inset(INSET, 0.).0;
                    ui::empty(frame, look, inside, "hard-drive", words::NOTHING, words::NOTHING_NOTE);
                }
                Some(drives) => clicked = list(frame, look, &mut space, &drives.disks, state),
            }
            if let Some(drives) = state.drives.as_ref().filter(|drives| !drives.unsupported.is_empty()) {
                unsupported(frame, look, &mut space, &drives.unsupported);
            }
            space
        });
        if looks_again && !state.is_looking_for_drives() {
            state.look_for_drives();
        }
        match clicked {
            Some((Action::Forget, disk)) => state.ask_to_forget(&disk),
            Some((Action::Clean, disk)) => state.look_through(&disk),
            Some((Action::Explore, disk)) => state.open_drive(&disk),
            Some((Action::Scan, disk)) => state.scan(DiskId::Drive(disk.id)),
            None if looks_again => {}
            None => return,
        }
        frame.request_animation();
    }
}

/// Whether to look for drives again.
fn header(frame: &mut Frame<'_>, look: &Look, space: &mut Space) -> bool {
    let p = &look.palette;
    let button = Button { label: "Look Again", icon: Some("refresh-cw"), ..Button::default() };
    let width = button.width(frame);
    let is_wide = space.0.width > 560.;
    let place = Rect { x: space.0.x + space.0.width - width, width, height: CONTROL, ..space.0 };
    let mut words = *space;
    if is_wide {
        words.right(width, INSET);
    }
    words.paragraph(frame, words::TITLE, HEADING, p.text, 0.);
    words.paragraph(frame, words::NOTE, TEXT, p.quiet, if is_wide { INSET } else { GAP });
    space.top(words.0.y - space.0.y, 0.);
    let place = if is_wide { place } else { Rect { width, ..space.top(CONTROL, INSET) } };
    button.show(frame, look, LOOK, place)
}

fn list(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    disks: &[Disk],
    state: &State,
) -> Option<(Action, Disk)> {
    let width = space.0.width - INSET * 2.;
    let is_scanned = |disk: &Disk| {
        let scanned = state.job.as_ref().and_then(|job| job.disk.as_ref());
        matches!(scanned, Some(DiskId::Drive(id)) if *id == disk.id)
    };
    let rows: Vec<(&Disk, Row, Shape)> = disks
        .iter()
        .map(|disk| {
            let row = words::row(disk, is_scanned(disk));
            let shape = Shape::of(frame, width, &buttons(disk, &row, state.job.is_some()));
            (disk, row, shape)
        })
        .collect();
    let surface = space.top(rows.iter().map(|(_, _, shape)| shape.height).sum(), SECTION);
    ui::surface(frame, look, surface);
    let (mut inner, mut clicked) = (Space(surface).inset(INSET, 0.), None);
    for (i, (disk, row, shape)) in rows.iter().enumerate() {
        let place = inner.top(shape.height, 0.);
        if i > 0 {
            ui::hairline(frame, look, place);
        }
        if let Some(action) = show_row(frame, look, place, disk, row, shape, state.job.is_some()) {
            clicked = Some((action, (*disk).clone()));
        }
    }
    clicked
}

/// Only what there's an index for can be forgotten, cleaned or explored.
fn actions(row: &Row) -> &'static [Action] {
    const ALL: [Action; 4] = [Action::Forget, Action::Clean, Action::Explore, Action::Scan];
    if row.is_scanned { &ALL } else { &ALL[3..] }
}

fn buttons(disk: &Disk, row: &Row, is_busy: bool) -> Vec<(u64, Button<'static>)> {
    let button = |action: &Action| {
        let (label, is_disabled, hint) = match action {
            Action::Forget => ("Forget…", is_busy, words::FORGET_HINT),
            Action::Clean => ("Clean…", is_busy || !row.can_clean, row.clean_hint),
            Action::Explore => ("Explore", false, ""),
            Action::Scan if row.is_scanned => ("Scan Again", is_busy || !row.can_scan, ""),
            Action::Scan => ("Scan", is_busy || !row.can_scan, ""),
        };
        (ui::id_of(label, &disk.id), Button { label, is_disabled, hint, ..Button::default() })
    };
    actions(row).iter().map(button).collect()
}

/// The height of a row, and where its buttons go.
struct Shape {
    /// The width of the buttons beside the words; None puts them under.
    side: Option<f32>,
    height: f32,
}

impl Shape {
    fn of(frame: &Frame<'_>, width: f32, buttons: &[(u64, Button<'_>)]) -> Self {
        let words = LINE * 3. + BAR;
        let (side, room) = (ui::flow_width(frame, buttons), width - MARK - INSET);
        if room - side - INSET >= WORDS {
            Self { side: Some(side), height: GAP * 2. + words }
        } else {
            Self { side: None, height: GAP * 3. + words + ui::flow_height(frame, room, buttons) }
        }
    }
}

fn show_row(
    frame: &mut Frame<'_>,
    look: &Look,
    place: Rect,
    disk: &Disk,
    row: &Row,
    shape: &Shape,
    is_busy: bool,
) -> Option<Action> {
    let p = &look.palette;
    let mut line = Space(place).inset(0., GAP);
    let mark = Rect { height: LINE, ..line.left(MARK, INSET) };
    ui::icon(frame, row.icon, mark, MARK, p.quiet);
    let side = shape.side.map(|side| {
        let place = line.right(side, INSET);
        Rect { y: place.y + (place.height - CONTROL) / 2., ..place }
    });
    for (text, style, color) in [(&disk.name, MEDIUM, p.text), (&row.state, TEXT, p.quiet), (&row.space, TEXT, p.quiet)]
    {
        let place = line.top(LINE, 0.);
        ui::text(frame, place, text, style, color);
    }
    let bar = line.top(BAR, GAP);
    if let Some(used) = row.used {
        let bar = Rect { y: bar.y + BAR - 4., width: bar.width.min(WIDEST_BAR), height: 4., ..bar };
        ui::progress(frame, look, bar, Some(used));
    }
    // Without rounding in the height, so that one line stays one line.
    let mut room = Space(side.unwrap_or(Rect { height: f32::MAX, ..line.0 }));
    let clicked = ui::flow(frame, look, &mut room, &buttons(disk, row, is_busy))?;
    actions(row).get(clicked).copied()
}

/// Drives the system has that Ballast can't index, and why.
fn unsupported(frame: &mut Frame<'_>, look: &Look, space: &mut Space, volumes: &[UnsupportedVolume]) {
    let p = &look.palette;
    space.paragraph(frame, words::UNSUPPORTED, HEADING, p.text, GAP);
    let width = space.0.width - INSET * 2.;
    let rows: Vec<(String, f32)> = volumes
        .iter()
        .map(|volume| {
            let note = format!("{} · {}", text::path(&volume.path), volume.reason);
            let lines = frame.paragraph_lines(&note, width, TEXT).max(1) as f32;
            (note, GAP * 2. + LINE + lines * LINE)
        })
        .collect();
    let surface = space.top(rows.iter().map(|(_, height)| height).sum(), SECTION);
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, 0.);
    for (i, (volume, (note, height))) in volumes.iter().zip(&rows).enumerate() {
        let place = inner.top(*height, 0.);
        if i > 0 {
            ui::hairline(frame, look, place);
        }
        let mut words = Space(place).inset(0., GAP);
        let name = words.top(LINE, 0.);
        ui::text(frame, name, &volume.name, MEDIUM, p.text);
        words.paragraph(frame, note, TEXT, p.quiet, 0.);
    }
}
