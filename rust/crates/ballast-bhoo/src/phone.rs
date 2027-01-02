//! Photos and videos on a phone connected by cable. One is only looked for
//! when the page opens or someone asks, and let go when the page is left.

use std::path::PathBuf;

use ballast_app::cleanup::Tick;
use ballast_app::phone::{self as words, Cable, Errand, Phone, Photos, Row};
use ballast_app::text;
use ballast_core::phone::{CablePhone, Item};
use ballast_core::text::plain;
use ballast_core::{format, paths};
use bhoo::{
    Background, FileDialog, FileDialogKind, Frame, Key, PickList, PickListState, PickRow, Rect, TextEditor, TextStyle,
};

use crate::state::{State, Work};
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MARGIN, MEDIUM, Scroller, Space, TALL, TEXT, TICK};

const LIST: u64 = 2500;
const PLAIN: u64 = 2501;
const STOP: u64 = 2502;
const AGAIN: u64 = 2503;
const START: u64 = 2504;
const FOLDER: u64 = 2505;
const BROWSE: u64 = 2506;
const COPY: u64 = 2507;
const DELETE: u64 = 2510;
const PHONES: u64 = 2600;

const INSET: f32 = 12.;
const BETWEEN: f32 = 8.;
/// Above and below what a group says.
const AIR: f32 = 8.;
/// A photo.
const ITEM: f32 = 32.;
const MARK: f32 = 15.;
/// With less than this, where to copy to goes under what's ticked.
const WIDE: f32 = 700.;
/// A dialog nobody could have answered this fast, in seconds.
const AT_ONCE: f64 = 0.4;
const SIZE: TextStyle = TextStyle { align: 2, ..MEDIUM };
const LATER: TextStyle = TextStyle { align: 2, ..TEXT };

// MARK: What's there

/// What's on a phone, with the figures a page needs every time it's drawn:
/// there can be tens of thousands of photos.
pub struct Listing {
    photos: Photos,
    /// How each group is ticked, and its size.
    groups: Vec<(Tick, i64)>,
    sum: (usize, i64),
}

impl Listing {
    /// Sorts them, so not for the UI thread.
    pub fn new(items: Vec<Item>) -> Self {
        let photos = Photos::new(items);
        let groups = photos.piles.iter().map(|pile| (Tick::Off, pile.bytes())).collect();
        Self { photos, groups, sum: (0, 0) }
    }

    fn turn(&mut self, row: Row) {
        let is_on = match row {
            Row::Pile(at) => self.groups[at].0 == Tick::On,
            Row::Item(pile, item) => self.photos.is_ticked(&self.photos.piles[pile].items[item]),
        };
        self.photos.turn(row, !is_on);
        let (Row::Pile(at) | Row::Item(at, _)) = row;
        self.groups[at].0 = self.photos.tick(at);
        self.sum = self.photos.sum();
    }
}

/// The phones on a cable, while the page is open.
#[derive(Default)]
pub struct Phones {
    /// There while the page is open, and until what it does is done.
    pub cable: Option<Cable<CablePhone>>,
    pub found: Option<Result<Vec<Phone>, String>>,
    pub looking: Option<Background<ballast_core::Result<Vec<Phone>>>>,
    /// The one on show, and what's on it once it was read.
    pub current: usize,
    listing: Option<Listing>,
    /// Counts up when there are other rows to show.
    arranged: u64,
    /// Set while the phone is at work for this page.
    pub at_work: Option<Work>,
    folder: TextEditor,
}

impl Phones {
    /// With the thread that holds them, and nothing known yet.
    pub fn start(&mut self) -> Cable<CablePhone> {
        (self.found, self.current) = (None, 0);
        self.show(None);
        self.cable.get_or_insert_with(Cable::start).clone()
    }

    /// Ends that thread, which lets the phones go.
    pub fn let_go(&mut self) {
        (self.cable, self.found, self.looking) = (None, None, None);
        self.show(None);
    }

    pub fn show(&mut self, listing: Option<Listing>) {
        self.listing = listing;
        self.arranged += 1;
    }

    pub fn phone(&self) -> Option<&Phone> {
        self.found.as_ref()?.as_ref().ok()?.get(self.current)
    }

    /// None before it was read.
    pub fn chosen(&self) -> Option<Vec<Item>> {
        self.listing.as_ref().map(|listing| listing.photos.chosen())
    }
}

// MARK: The page

enum Action {
    Look,
    List,
    Stop,
    Choose(usize),
    Turn(Row),
    /// A group's photos show, or don't.
    Open(usize, bool),
    /// Another folder was typed.
    Typed,
    Browse,
    Ask(Errand),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Line {
    /// Empty.
    Room,
    /// What to know about this phone.
    Note(usize),
    Row(Row),
}

#[derive(Default)]
pub struct Page {
    lines: Vec<Line>,
    tops: Vec<f32>,
    headings: Vec<usize>,
    /// What the lines are of, and for which width.
    shown: Option<(u64, f32)>,
    list: PickListState,
    scroll: Scroller,
    /// The system's dialog, and when it was asked for.
    choosing: Option<(Background<Vec<PathBuf>>, f64)>,
    has_no_dialog: bool,
}

impl Page {
    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        self.listen(frame, state);
        let mut actions = Vec::new();
        frame.within(area, |frame| {
            let phones = &mut state.phones;
            // Something else can begin while this page is open, too.
            let is_busy = state.job.is_some();
            if let Some(job) = state.job.as_ref().filter(|_| phones.at_work.is_some()) {
                self.scroll.show(frame, PLAIN, area, state.are_arrows_free, |frame, mut space| {
                    head(frame, look, &mut space, phones, is_busy, &mut actions);
                    if ui::working(frame, look, &mut space, STOP, &job.progress, job.is_stopping()) {
                        actions.push(Action::Stop);
                    }
                    space
                });
            } else if phones.listing.as_ref().is_some_and(|listing| !listing.photos.piles.is_empty()) {
                self.choosing(frame, look, area, (phones, is_busy, state.are_arrows_free), &mut actions);
            } else {
                self.scroll.show(frame, PLAIN, area, state.are_arrows_free, |frame, mut space| {
                    head(frame, look, &mut space, phones, is_busy, &mut actions);
                    instead(frame, look, &mut space, (phones, is_busy), &mut actions);
                    space
                });
            }
        });
        if !actions.is_empty() {
            frame.request_animation();
        }
        actions.into_iter().for_each(|action| self.act(frame, action, state));
    }

    /// Takes in which folder was chosen.
    fn listen(&mut self, frame: &Frame<'_>, state: &mut State) {
        let Some((choosing, since)) = &self.choosing else { return };
        let (chosen, is_done) = (choosing.take(), choosing.is_done());
        match chosen.and_then(|chosen| paths::from_native(chosen.first()?)) {
            Some(folder) => state.phones.folder.set_text(text::path(&folder)),
            // Cancelled, or there is none: only the time tells.
            None if is_done => self.has_no_dialog = frame.time() - since < AT_ONCE,
            None => return,
        }
        self.choosing = None;
    }

    fn act(&mut self, frame: &mut Frame<'_>, action: Action, state: &mut State) {
        match action {
            Action::Look => state.look_for_phones(),
            Action::List => state.read_phone(),
            Action::Stop => state.stop(),
            Action::Choose(at) if at != state.phones.current => {
                state.phones.current = at;
                state.phones.show(None);
            }
            Action::Choose(_) => {}
            Action::Turn(row) => {
                if let Some(listing) = &mut state.phones.listing {
                    listing.turn(row);
                }
            }
            Action::Open(at, is_open) => {
                if let Some(listing) = &mut state.phones.listing {
                    listing.photos.piles[at].is_open = is_open;
                    state.phones.arranged += 1;
                    // The rows under it move, and it doesn't.
                    self.list.move_selection(self.lines.iter().position(|line| *line == Line::Row(Row::Pile(at))));
                }
            }
            Action::Typed => self.has_no_dialog = false,
            Action::Browse => {
                self.has_no_dialog = false;
                let (kind, title) = (FileDialogKind::OpenFolder, words::FOLDER.to_owned());
                let directory = words::folder(state.phones.folder.text()).map(|folder| paths::native(&folder));
                let dialog = FileDialog { kind, title, directory, ..FileDialog::default() };
                self.choosing = Some((frame.file_dialog(dialog), frame.time()));
            }
            Action::Ask(errand) => state.ask_phone(errand),
        }
    }

    // MARK: The list

    /// Works the lines out again when there are others to show.
    fn refresh(&mut self, frame: &Frame<'_>, width: f32, phones: &Phones, notes: &[(&str, &str)]) {
        if self.shown == Some((phones.arranged, width)) {
            return;
        }
        let mut top = 0.;
        (self.lines, self.tops) = (Vec::new(), vec![top]);
        let mut add = |line, height| {
            self.lines.push(line);
            top += height;
            self.tops.push(top);
        };
        for (at, (_, note)) in notes.iter().enumerate() {
            add(Line::Note(at), frame.paragraph_lines(note, width - MARK - BETWEEN, TEXT).max(1) as f32 * LINE);
        }
        if !notes.is_empty() {
            add(Line::Room, GAP);
        }
        for row in phones.listing.iter().flat_map(|listing| listing.photos.rows()) {
            add(Line::Row(row), if matches!(row, Row::Pile(_)) { AIR * 2. + LINE * 2. } else { ITEM });
        }
        add(Line::Room, MARGIN - GAP);
        self.headings = (0..self.lines.len()).filter(|&at| !matches!(self.lines[at], Line::Row(_))).collect();
        self.shown = Some((phones.arranged, width));
    }

    fn choosing(
        &mut self,
        frame: &mut Frame<'_>,
        look: &Look,
        area: Rect,
        (phones, is_busy, are_arrows_free): (&mut Phones, bool, bool),
        actions: &mut Vec<Action>,
    ) {
        let mut space = Space(area);
        let mut column = space.column();
        column.top(MARGIN, 0.);
        head(frame, look, &mut column, phones, is_busy, actions);
        space.top(column.0.y - area.y, 0.);
        footer(frame, look, &mut space, (phones, is_busy, self.has_no_dialog), actions);
        let phone = phones.phone().cloned();
        let why = phone.as_ref().and_then(|phone| phone.why_not_delete.as_deref()).map(|why| ("lock", why));
        let icloud = phone.as_ref().is_some_and(|phone| phone.uses_icloud_photos).then_some(("info", words::ICLOUD));
        let notes: Vec<(&str, &str)> = why.into_iter().chain(icloud).collect();
        let column = space.column().0;
        self.refresh(frame, column.width, phones, &notes);
        let Some(listing) = &phones.listing else { return };

        let is_arrow = frame.pressed_key(Key::Down) || frame.pressed_key(Key::Up);
        if are_arrows_free && is_arrow {
            frame.request_focus(LIST);
        }
        let lines = &self.lines;
        let row_at = |at: usize| match lines.get(at) {
            Some(Line::Row(row)) => Some(*row),
            _ => None,
        };
        if frame.focused_id() == Some(LIST) {
            let (right, left) = (frame.pressed_key(Key::Right), frame.pressed_key(Key::Left));
            if let Some(Row::Pile(at) | Row::Item(at, _)) = self.list.selected().and_then(row_at)
                && (right && !listing.photos.piles[at].is_open || left && listing.photos.piles[at].is_open)
            {
                actions.push(Action::Open(at, right));
            }
        }
        let list = PickList {
            label: "Photos and videos",
            height: space.0.height,
            row_height: ITEM,
            count: lines.len(),
            tops: &self.tops,
            headings: &self.headings,
            margin: column.x - space.0.x,
            plain: true,
        };
        let mut answer = None;
        frame.within(space.0, |frame| {
            answer = Some(frame.pick_list(LIST, list, &mut self.list, |frame, part| match lines[part.index] {
                Line::Room => {}
                Line::Note(at) => note(frame, look, part.bounds, notes[at]),
                Line::Row(row) => {
                    let before = part.index.checked_sub(1);
                    let ends = [before, Some(part.index + 1)].map(|at| at.and_then(row_at).is_none());
                    draw_row(frame, look, part, (row, ends), listing, actions);
                }
            }));
        });
        let Some(answer) = answer else { return };
        if answer.changed {
            frame.request_animation();
        }
        if let Some(Row::Pile(at)) = answer.opened.and_then(row_at) {
            actions.push(Action::Open(at, !listing.photos.piles[at].is_open));
        }
        if let Some(row) = answer.toggled.and_then(row_at) {
            actions.push(Action::Turn(row));
        }
    }
}

// MARK: Around the list

fn head(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    phones: &Phones,
    is_busy: bool,
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    let is_disabled = is_busy || phones.found.is_none();
    let (label, icon) = ("Look Again", Some("refresh-cw"));
    let again = Button { label, icon, is_icon_only: true, is_disabled, ..Button::default() };
    let mut line = *space;
    if again.show(frame, look, AGAIN, Rect { height: CONTROL, ..line.right(CONTROL, GAP) }) {
        actions.push(Action::Look);
    }
    let name = phones.phone().map_or("Phone", |phone| &phone.name);
    let top = line.top(TALL, 0.);
    ui::text(frame, top, name, HEADING, p.text);
    line.paragraph(frame, words::NOTE, TEXT, p.quiet, GAP);
    space.top(line.0.y - space.0.y, 0.);
    let Some(Ok(found)) = phones.found.as_ref().filter(|found| found.as_ref().is_ok_and(|found| found.len() > 1))
    else {
        return;
    };
    let most = space.0.width.min(300.) - 40.;
    let names: Vec<String> =
        found.iter().map(|phone| ui::shortened_in_the_middle(frame, &phone.name, most, MEDIUM)).collect();
    let button = |(at, name): (usize, &'_ String)| -> (u64, usize, String) { (PHONES + at as u64, at, name.clone()) };
    let named: Vec<_> = names.iter().enumerate().map(button).collect();
    let buttons: Vec<(u64, Button<'_>)> = named
        .iter()
        .map(|(id, at, name)| {
            let chosen = Some(*at == phones.current);
            (*id, Button { label: name, chosen, is_disabled, ..Button::default() })
        })
        .collect();
    actions.extend(ui::flow(frame, look, space, &buttons).map(Action::Choose));
}

/// Everything but the list: no phone, or one that wasn't read.
fn instead(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    (phones, is_busy): (&Phones, bool),
    actions: &mut Vec<Action>,
) {
    let (title, note, label, action) = match (&phones.found, phones.phone()) {
        (None, _) => return said(frame, look, space, words::LOOKING),
        (Some(Err(error)), _) => return said(frame, look, space, error),
        (_, Some(_)) if phones.listing.is_some() => return said(frame, look, space, words::EMPTY),
        (_, None) => (words::NONE, words::NONE_NOTE, "Look Again", Action::Look),
        (_, Some(phone)) => (phone.name.as_str(), words::LIST_NOTE, words::LIST, Action::List),
    };
    let lines = frame.paragraph_lines(note, (space.0.width - INSET * 2.).min(440.), TEXT).max(1) as f32;
    let surface = space.top(190. + lines * LINE + CONTROL, 0.);
    ui::surface(frame, look, surface);
    let under = ui::empty(frame, look, Space(surface).inset(INSET, 0.).0, "smartphone", title, note);
    let button = Button { label, is_primary: true, is_disabled: is_busy, ..Button::default() };
    let width = button.width(frame);
    if button.show(frame, look, START, ui::centered(Rect { height: CONTROL, ..under }, width)) {
        actions.push(action);
    }
}

fn said(frame: &mut Frame<'_>, look: &Look, space: &mut Space, text: &str) {
    let lines = frame.paragraph_lines(text, space.0.width - INSET * 2., TEXT).max(1) as f32;
    let surface = space.top(LINE * lines + INSET * 2., 0.);
    ui::surface(frame, look, surface);
    Space(surface).inset(INSET, INSET).paragraph(frame, text, TEXT, look.palette.quiet, 0.);
}

fn note(frame: &mut Frame<'_>, look: &Look, place: Rect, (icon, note): (&str, &str)) {
    let mut space = Space(place);
    let mark = Rect { height: LINE, ..space.left(MARK, BETWEEN) };
    ui::icon(frame, icon, mark, MARK, look.palette.quiet);
    frame.paragraph(space.0, note, look.palette.quiet, TEXT, LINE);
}

/// What's ticked, where to, and what to do with it.
fn footer(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    (phones, is_busy, has_no_dialog): (&mut Phones, bool, bool),
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    let column = space.column().0;
    let sum = phones.listing.as_ref().map_or((0, 0), |listing| listing.sum);
    let can_delete = phones.phone().is_some_and(|phone| phone.why_not_delete.is_none());
    let folder = words::folder(phones.folder.text());
    let cannot_copy = sum.0 == 0 || folder.is_none() || is_busy;
    let button = Button::default();
    let browse = Button { label: "Browse…", ..button };
    let delete = Button { label: "Delete…", is_disabled: sum.0 == 0 || is_busy, ..button };
    let and_delete = Button { label: words::MOVE, hint: words::MOVE_HINT, is_disabled: cannot_copy, ..button };
    let copy = Button { label: "Copy", is_primary: true, is_disabled: cannot_copy, ..button };
    let deleting = [(DELETE, delete), (DELETE + 1, and_delete), (COPY, copy)];

    let is_wide = column.width >= WIDE;
    let problem =
        if has_no_dialog { frame.paragraph_lines(words::NO_DIALOG, column.width, TEXT) as f32 * LINE } else { 0. };
    let more = if can_delete { ui::flow_height(frame, column.width, &deleting) + BETWEEN } else { 0. };
    let height = if is_wide { CONTROL } else { TALL + CONTROL } + more + problem;
    let bar = space.bottom(height + GAP * 2. + 1., 0.);
    ui::hairline(frame, look, bar);
    let mut inner = Space(Rect { y: bar.y + 1. + GAP, height, ..bar }).column();
    let summary = words::summary(sum);
    if !is_wide {
        let line = inner.top(TALL, 0.);
        ui::text(frame, line, &summary, HEADING, p.text);
    }
    let mut line = Space(inner.top(CONTROL, if can_delete { BETWEEN } else { 0. }));
    // A phone that only lets copy has one button, which fits in here.
    let side = (!can_delete).then(|| line.right(copy.width(frame), BETWEEN));
    let beside = line.right(browse.width(frame), BETWEEN);
    let field = if is_wide { line.right(300., INSET) } else { line.0 };
    if is_wide {
        ui::text(frame, line.0, &summary, HEADING, p.text);
    }
    // Before the field: with the keyboard, it's the way through them.
    if ui::text_field(frame, look, FOLDER, field, (words::FOLDER, words::FOLDER), &mut phones.folder) {
        actions.push(Action::Typed);
    }
    if browse.show(frame, look, BROWSE, beside) {
        actions.push(Action::Browse);
    }
    let clicked = match side {
        Some(side) => copy.show(frame, look, COPY, side).then_some(2),
        None => {
            let width = ui::flow_width(frame, &deleting) + 1.;
            let mut place = Space(inner.top(more - BETWEEN, 0.));
            if width < place.0.width {
                place = Space(place.right(width, 0.));
            }
            ui::flow(frame, look, &mut place, &deleting)
        }
    };
    if has_no_dialog {
        inner.paragraph(frame, words::NO_DIALOG, TEXT, p.quiet, 0.);
    }
    let errand = match (clicked, folder) {
        (Some(0), _) => Errand::Delete,
        (Some(1), Some(folder)) => Errand::CopyThenDelete(folder),
        (Some(2), Some(folder)) => Errand::Copy(folder),
        _ => return,
    };
    actions.push(Action::Ask(errand));
}

// MARK: The rows

fn draw_row(
    frame: &mut Frame<'_>,
    look: &Look,
    part: PickRow,
    (row, [is_first, is_last]): (Row, [bool; 2]),
    listing: &Listing,
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    let (top, bottom) = (if is_first { 8. } else { 0. }, if is_last { 8. } else { 0. });
    frame.paint_asym_rect(part.bounds, top, bottom, p.shoal);
    if part.selected {
        frame.paint_asym_rect(part.bounds, top, bottom, p.text.opacity(0.08));
    }
    let mut space = Space(part.bounds).inset(INSET, 0.);
    match row {
        Row::Pile(at) => {
            if !is_first {
                ui::hairline(frame, look, space.0);
            }
            let (pile, (tick, bytes)) = (&listing.photos.piles[at], listing.groups[at]);
            let square = middle(space.left(TICK, 4.), TICK);
            if ui::tick_box(frame, look, ui::id_of("pile", at), square, pile.title, tick, false) {
                actions.push(Action::Turn(row));
            }
            let (label, icon) = if pile.is_open { ("Close", "chevron-down") } else { ("List them", "chevron-right") };
            let open = Button { label, icon: Some(icon), is_icon_only: true, ..Button::default() };
            if open.in_row(frame, look, ui::id_of("open", at), middle(space.left(CONTROL, BETWEEN), CONTROL)) {
                actions.push(Action::Open(at, !pile.is_open));
            }
            let size = format::bytes(bytes);
            let width = frame.text_width(&size, SIZE).ceil() + 1.;
            let right = middle(space.right(width, GAP), LINE);
            ui::text(frame, right, &size, SIZE, p.text);
            let mut space = space.inset(0., AIR);
            let line = space.top(LINE, 0.);
            let title = format!("{}, {}", pile.title, format::count(pile.items.len() as i64));
            ui::text(frame, line, &title, MEDIUM, p.text);
            ui::text(frame, space.0, pile.note, TEXT, p.quiet);
        }
        Row::Item(pile, item) => {
            let item = &listing.photos.piles[pile].items[item];
            let (name, tick) = (plain(&item.name), listing.photos.is_ticked(item));
            space.left(TICK + 4., 0.);
            // So names are under their group's.
            let square = middle(space.left(TICK, CONTROL + BETWEEN - TICK), TICK);
            let tick = if tick { Tick::On } else { Tick::Off };
            if ui::tick_box(frame, look, ui::id_of("photo", &item.id), square, &name, tick, false) {
                actions.push(Action::Turn(row));
            }
            let right = middle(space.right(80., BETWEEN), LINE);
            ui::text(frame, right, &format::bytes(item.bytes), LATER, p.text);
            let day = words::day(item);
            let width = frame.text_width(&day, TEXT).ceil() + 1.;
            let right = middle(space.right(width, GAP), LINE);
            ui::text(frame, right, &day, LATER, p.quiet);
            let line = middle(space.0, LINE);
            let name = ui::shortened_in_the_middle(frame, &name, line.width, TEXT);
            ui::text(frame, line, &name, TEXT, p.text);
        }
    }
}

fn middle(place: Rect, height: f32) -> Rect {
    Rect { y: place.y + (place.height - height) / 2., height, ..place }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn phone(name: &str, why_not_delete: Option<&str>) -> Phone {
        let why_not_delete = why_not_delete.map(str::to_owned);
        Phone { name: name.into(), why_not_delete, uses_icloud_photos: false }
    }

    /// Phones that were found already, so nothing looks for any.
    pub fn found(phones: Vec<Phone>) -> Phones {
        let (cable, found) = (Some(Cable::start()), Some(Ok(phones)));
        Phones { cable, found, ..Phones::default() }
    }

    /// Two large videos, a screenshot and `count` photos.
    pub fn items(count: usize) -> Vec<Item> {
        let of = |id: String, bytes, is_video| {
            let date = Some(1_796_102_700);
            Item { name: id.clone(), id, bytes, date, is_video, ..Item::default() }
        };
        let videos = (0..2).map(|i| of(format!("film {i}.mp4"), 900_000_000 - i, true));
        let photos = (0..count).map(|i| of(format!("IMG_{i:05}.jpg"), 3_000_000 - i as i64, false));
        videos.chain([of("shot.png".into(), 400_000, false)]).chain(photos).collect()
    }

    /// A phone that lets go of photos, and one that doesn't. The first was
    /// read.
    pub fn still() -> Phones {
        let why = "An iPhone can hand over a converted copy in place of a photo, and nothing here can tell. \
                   Photos are only copied from it: delete them on the device itself.";
        let mut phones = found(vec![phone("Pixel", None), phone("Somebody's iPhone", Some(why))]);
        phones.show(Some(Listing::new(items(200))));
        phones
    }

    pub fn copy_to(phones: &mut Phones, folder: &str) {
        phones.folder.set_text(folder);
    }
}
