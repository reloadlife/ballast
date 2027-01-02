//! What the pages draw with: Ballast's look on Libbhoo's parts.

use std::hash::{DefaultHasher, Hash, Hasher};

use ballast_app::cleanup::Tick;
use ballast_app::palette::{Palette, verdict_icon};
use ballast_app::progress::Progress;
use ballast_core::health::State;
use ballast_core::safety::Level;
use bhoo::{
    CheckState, Color, ControlOptions, FontFamily, Frame, ImageFit, Key, PointerShape, Rect, Role, ScrollbarDragState,
    TextEditOptions, TextEditor, TextStyle, Theme,
};

use crate::assets;

pub const TEXT: TextStyle = TextStyle {
    size: 14.,
    weight: 400,
    align: 0,
    padding: 0.,
    letter_spacing: 0.,
    italic: false,
    family: bhoo::FontFamily::System,
};
pub const MEDIUM: TextStyle = TextStyle { weight: 500, ..TEXT };
pub const BOLD: TextStyle = TextStyle { weight: 600, ..TEXT };
pub const SMALL: TextStyle = TextStyle { size: 12., ..TEXT };
pub const HEADING: TextStyle = TextStyle { size: 18., ..BOLD };
/// The large figures.
pub const HERO: TextStyle = TextStyle { weight: 700, family: FontFamily::Display, ..TEXT };
pub const LINE: f32 = 20.;
/// Of a heading.
pub const TALL: f32 = 26.;
/// A page never gets wider: figures have to stay close to what they're of.
pub const COLUMN: f32 = 960.;
pub const MARGIN: f32 = 24.;
/// What's clicked for a tick, and the box itself.
pub const TICK: f32 = 28.;
const BOX: f32 = 18.;
/// A button, and everything in a line with one.
pub const CONTROL: f32 = 30.;
pub const GAP: f32 = 12.;
/// Buttons of one group.
const BETWEEN: f32 = 6.;
const CLEAR: Color = Color(0, 0, 0, 0);

pub fn color(hex: u32, opacity: f32) -> Color {
    Color((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, (opacity * 255.).round() as u8)
}

/// For Libbhoo's own parts.
pub fn theme(palette: &Palette<Color>) -> Theme {
    let base = if palette.is_dark { Theme::default() } else { Theme::light() };
    Theme {
        background: palette.water,
        text: palette.text,
        radius: 6.,
        // Around what has the keyboard, the caret, and selected text.
        primary: palette.depth[3],
        on_primary: palette.on_depth[3],
        outline: palette.quiet,
        outline_variant: palette.depth[0],
        on_surface_variant: palette.quiet,
        surface_highest: palette.depth[0],
        surface_variant: palette.depth[0],
        inverse_surface: palette.depth[4],
        inverse_on_surface: palette.on_ink,
        ..base
    }
}

pub struct Look {
    pub palette: Palette<Color>,
}

impl Look {
    /// How one of the system's checks went.
    pub fn state(&self, state: State) -> Color {
        match state {
            State::Passed => self.palette.safe,
            State::Attention => self.palette.caution,
            State::Unavailable | State::Information => self.palette.quiet,
        }
    }
}

/// Space to hand out from its edges.
#[derive(Clone, Copy)]
pub struct Space(pub Rect);

impl Space {
    pub fn inset(self, x: f32, y: f32) -> Self {
        let Rect { x: left, y: top, width, height } = self.0;
        Self(Rect { x: left + x, y: top + y, width: (width - x * 2.).max(0.), height: (height - y * 2.).max(0.) })
    }
    pub fn top(&mut self, height: f32, gap: f32) -> Rect {
        let part = Rect { height: height.min(self.0.height), ..self.0 };
        let used = (height + gap).min(self.0.height);
        (self.0.y, self.0.height) = (self.0.y + used, self.0.height - used);
        part
    }
    pub fn bottom(&mut self, height: f32, gap: f32) -> Rect {
        let height = height.min(self.0.height);
        let part = Rect { y: self.0.y + self.0.height - height, height, ..self.0 };
        self.0.height = (self.0.height - height - gap).max(0.);
        part
    }
    pub fn left(&mut self, width: f32, gap: f32) -> Rect {
        let part = Rect { width: width.min(self.0.width), ..self.0 };
        let used = (width + gap).min(self.0.width);
        (self.0.x, self.0.width) = (self.0.x + used, self.0.width - used);
        part
    }
    pub fn right(&mut self, width: f32, gap: f32) -> Rect {
        let width = width.min(self.0.width);
        let part = Rect { x: self.0.x + self.0.width - width, width, ..self.0 };
        self.0.width = (self.0.width - width - gap).max(0.);
        part
    }

    /// Where a page's content goes: in the middle, and not too wide.
    pub fn column(self) -> Self {
        let Rect { x, width, .. } = self.0;
        let room = (width - MARGIN * 2.).clamp(0., COLUMN);
        Self(Rect { x: x + (width - room) / 2., width: room, ..self.0 })
    }

    /// As many lines as the text takes.
    pub fn paragraph(&mut self, frame: &mut Frame<'_>, text: &str, style: TextStyle, color: Color, gap: f32) {
        let height = if style.size > 16. { TALL } else { LINE };
        let lines = frame.paragraph_lines(text, self.0.width, style).max(1) as f32;
        let place = self.top(lines * height, gap);
        frame.paragraph(place, text, color, style, height);
    }
}

pub fn centered(space: Rect, width: f32) -> Rect {
    Rect { x: space.x + (space.width - width) / 2., width, ..space }
}

pub fn icon(frame: &mut Frame<'_>, name: &str, place: Rect, size: f32, color: Color) {
    let bounds = Rect {
        x: place.x + (place.width - size) / 2.,
        y: place.y + (place.height - size) / 2.,
        width: size,
        height: size,
    };
    if let Some(image) = assets::icon(name) {
        frame.paint_tinted_image(bounds, &image, ImageFit::Contain, 0., color);
    }
}

/// One line, cut with an ellipsis where it doesn't fit.
pub fn text(frame: &mut Frame<'_>, place: Rect, text: &str, style: TextStyle, color: Color) {
    let shown = frame.shortened_text(text, place.width, style);
    frame.styled_text(place, &shown, color, style);
}

/// Both ends of a path say what it is.
pub fn shortened_in_the_middle(frame: &Frame<'_>, text: &str, width: f32, style: TextStyle) -> String {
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

/// The same for a thing wherever its row is: what's under the pointer can
/// move between a press and its release.
pub fn id_of(what: &str, part: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    (what, part).hash(&mut hasher);
    hasher.finish()
}

#[derive(Clone, Copy, Default)]
pub struct Button<'a> {
    pub label: &'a str,
    pub icon: Option<&'static str>,
    /// Only its icon shows, and its label when the pointer rests on it.
    pub is_icon_only: bool,
    /// Text only.
    pub is_link: bool,
    /// The page's one plate.
    pub is_primary: bool,
    /// Deletes for good.
    pub is_destructive: bool,
    /// One of several, of which one is on.
    pub chosen: Option<bool>,
    pub is_disabled: bool,
    pub hint: &'a str,
}

impl Button<'_> {
    fn style(&self) -> TextStyle {
        if self.is_primary || self.is_destructive { BOLD } else { MEDIUM }
    }

    pub fn width(&self, frame: &Frame<'_>) -> f32 {
        if self.is_icon_only {
            return CONTROL;
        }
        let padding = if self.is_link { 4. } else { 14. };
        let icon = if self.icon.is_some() { 23. } else { 0. };
        // A little more, for letters that are wider than they were measured.
        (frame.text_width(self.label, self.style()) + icon + padding * 2. + 2.).ceil()
    }

    /// Whether it was clicked.
    pub fn show(&self, frame: &mut Frame<'_>, look: &Look, id: u64, bounds: Rect) -> bool {
        self.draw(frame, look, id, bounds, true)
    }

    /// In a row of a list: the keyboard has the row, and not this.
    pub fn in_row(&self, frame: &mut Frame<'_>, look: &Look, id: u64, bounds: Rect) -> bool {
        self.draw(frame, look, id, bounds, false)
    }

    fn draw(&self, frame: &mut Frame<'_>, look: &Look, id: u64, bounds: Rect, tab_stop: bool) -> bool {
        let p = &look.palette;
        let options = ControlOptions { enabled: !self.is_disabled, tab_stop, ..ControlOptions::default() };
        let response = frame.control(id, bounds, self.label, options);
        let is_over = response.hovered && !self.is_disabled;
        let stronger = |color: Color| Color(color.0, color.1, color.2, (f32::from(color.3) * 1.7) as u8);
        let (mut background, mut ink) = match self {
            Self { chosen: Some(true), .. } => (p.ink(), p.on_ink),
            Self { chosen: Some(false), .. } => (if is_over { p.contour } else { CLEAR }, p.text),
            Self { is_primary: true, .. } => (p.accent.opacity(if is_over { 0.88 } else { 1. }), p.on_accent),
            Self { is_destructive: true, .. } => {
                (p.destructive.opacity(if is_over { 0.88 } else { 1. }), Color(255, 255, 255, 255))
            }
            Self { is_icon_only: true, .. } => (if is_over { p.contour } else { CLEAR }, p.quiet),
            Self { is_link: true, .. } => (CLEAR, if is_over { p.text } else { p.quiet }),
            _ => (if is_over { stronger(p.contour) } else { p.contour }, p.text),
        };
        if self.is_disabled {
            background = if background.3 == 0 { CLEAR } else { p.contour };
            ink = p.quiet.opacity(0.6);
        }
        if background.3 > 0 {
            frame.paint_rect(bounds, 6., background);
        }
        if is_over {
            frame.set_pointer_shape(PointerShape::Hand);
        }
        // In the middle, where there's more room than it needs.
        let spare = ((bounds.width - self.width(frame)) / 2.).max(0.);
        let padding = if self.is_link { 4. } else { 14. } + spare;
        let mut space = Space(bounds).inset(if self.is_icon_only { 0. } else { padding }, 0.);
        if let Some(name) = self.icon {
            let place = if self.is_icon_only { bounds } else { space.left(15., 8.) };
            icon(frame, name, place, 15., ink);
        }
        if !self.is_icon_only {
            text(frame, space.0, self.label, self.style(), ink);
        }
        if self.is_link && is_over {
            let y = bounds.y + bounds.height / 2. + 8.;
            frame.paint_rect(Rect { y, height: 1., ..space.0 }, 0., ink);
        }
        if frame.keyboard_focused(response) {
            frame.paint_outline(bounds, 6., 2., p.depth[3]);
        }
        let hint = if self.is_icon_only && self.hint.is_empty() { self.label } else { self.hint };
        if !hint.is_empty() {
            frame.tooltip(id ^ (1 << 40), response, hint);
        }
        response.clicked
    }
}

/// The verdict's shape says it; colour is the second cue, and never red.
pub fn verdict(frame: &mut Frame<'_>, look: &Look, level: Level, place: Rect, size: f32) {
    icon(frame, verdict_icon(level), place, size, look.palette.level(level));
}

/// A thin line; unknown progress is an empty one, since nothing here moves
/// by itself.
pub fn progress(frame: &mut Frame<'_>, look: &Look, place: Rect, fraction: Option<f32>) {
    frame.paint_rect(place, place.height / 2., look.palette.depth[0]);
    let width = place.width * fraction.unwrap_or(0.).clamp(0., 1.);
    if width >= 1. {
        frame.paint_rect(Rect { width, ..place }, place.height / 2., look.palette.depth[3]);
    }
}

/// An empty page: what it means, in the middle. Returns the space under it.
pub fn empty(frame: &mut Frame<'_>, look: &Look, place: Rect, name: &str, title: &str, note: &str) -> Rect {
    let p = &look.palette;
    let centered = TextStyle { align: 1, ..TEXT };
    let width = place.width.min(420.);
    let big = TextStyle { align: 1, ..HEADING };
    let note_height = frame.paragraph_lines(note, width, centered) as f32 * LINE;
    let title_height = frame.paragraph_lines(title, width, big).max(1) as f32 * 24.;
    let height = 34. + 16. + title_height + 8. + note_height;
    let y = place.y + ((place.height - height) / 2.).max(0.);
    let mut space =
        Space(Rect { x: place.x + (place.width - width) / 2., y, width, height: place.y + place.height - y });
    let top = space.top(34., 16.);
    icon(frame, name, top, 34., p.depth[3]);
    let lines = space.top(title_height, 8.);
    frame.paragraph(lines, title, p.text, big, 24.);
    let lines = space.top(note_height, 16.);
    frame.paragraph(lines, note, p.quiet, centered, LINE);
    space.0
}

/// The height of buttons side by side, in as many lines as they take.
pub fn flow_height(frame: &Frame<'_>, width: f32, buttons: &[(u64, Button<'_>)]) -> f32 {
    let (mut lines, mut used) = (1., 0.);
    for (_, button) in buttons {
        let button = button.width(frame);
        if used > 0. && used + button > width + 0.5 {
            (lines, used) = (lines + 1., 0.);
        }
        used += button + BETWEEN;
    }
    lines * (CONTROL + BETWEEN) - BETWEEN
}

/// Buttons side by side, in as many lines as they take. Returns the clicked
/// one's place among them.
pub fn flow(frame: &mut Frame<'_>, look: &Look, space: &mut Space, buttons: &[(u64, Button<'_>)]) -> Option<usize> {
    let mut clicked = None;
    let mut line = Space(space.top(CONTROL, GAP));
    for (i, (id, button)) in buttons.iter().enumerate() {
        let width = button.width(frame);
        if width > line.0.width + 0.5 && i > 0 {
            // Lines of one group are closer together than what follows.
            space.0.y -= GAP - BETWEEN;
            space.0.height += GAP - BETWEEN;
            line = Space(space.top(CONTROL, GAP));
        }
        if button.show(frame, look, *id, line.left(width, BETWEEN)) {
            clicked = Some(i);
        }
    }
    clicked
}

/// The width of buttons side by side.
pub fn flow_width(frame: &Frame<'_>, buttons: &[(u64, Button<'_>)]) -> f32 {
    buttons.iter().map(|(_, button)| button.width(frame) + BETWEEN).sum::<f32>() - BETWEEN
}

/// A box to tick, in the middle of `place`. Whether it was clicked.
pub fn tick_box(
    frame: &mut Frame<'_>,
    look: &Look,
    id: u64,
    place: Rect,
    label: &str,
    tick: Tick,
    tab_stop: bool,
) -> bool {
    let p = &look.palette;
    let checked = match tick {
        Tick::On => CheckState::Checked,
        Tick::Some => CheckState::Mixed,
        Tick::Off => CheckState::Unchecked,
    };
    let options =
        ControlOptions { role: Role::Checkbox, checked: Some(checked), tab_stop, ..ControlOptions::default() };
    let response = frame.control(id, place, label, options);
    if response.hovered {
        frame.set_pointer_shape(PointerShape::Hand);
    }
    let square =
        Rect { x: place.x + (place.width - BOX) / 2., y: place.y + (place.height - BOX) / 2., width: BOX, height: BOX };
    if tick == Tick::Off {
        frame.paint_outline(square, 4., 1., if response.hovered { p.ink() } else { p.depth[2] });
    } else {
        frame.paint_rect(square, 4., p.ink());
        icon(frame, if tick == Tick::On { "check" } else { "minus" }, square, 13., p.on_ink);
    }
    if frame.keyboard_focused(response) {
        frame.paint_outline(place, 6., 2., p.depth[3]);
    }
    response.clicked
}

/// A line to be run in a terminal, and a button that copies it.
pub fn command(frame: &mut Frame<'_>, look: &Look, space: &mut Space, id: u64, line: &str) -> bool {
    let height = command_height(frame, space.0.width, line);
    let mut space = Space(space.top(height, 0.));
    let copy = Button { label: "Copy the Command", icon: Some("copy"), is_icon_only: true, ..Button::default() };
    let is_clicked = copy.show(frame, look, id, Rect { height: CONTROL, ..space.right(CONTROL, 4.) });
    space.top(if height > CONTROL { 0. } else { (CONTROL - LINE) / 2. }, 0.);
    frame.paragraph(space.0, line, look.palette.text, MEDIUM, LINE);
    is_clicked
}

pub fn command_height(frame: &Frame<'_>, width: f32, line: &str) -> f32 {
    (frame.paragraph_lines(line, width - CONTROL - 4., MEDIUM).max(1) as f32 * LINE).max(CONTROL)
}

/// What's being done, how far it is, and a button to stop it. Whether that
/// was clicked.
pub fn working(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    id: u64,
    progress: &Progress,
    is_stopping: bool,
) -> bool {
    let p = &look.palette;
    let place = space.top(GAP * 2. + TALL + GAP + 4. + GAP + LINE + GAP + CONTROL, 0.);
    surface(frame, look, place);
    let mut inner = Space(place).inset(16., GAP);
    let line = inner.top(TALL, GAP);
    text(frame, line, &progress.title, HEADING, p.text);
    let bar = inner.top(4., GAP);
    self::progress(frame, look, bar, progress.fraction);
    let line = inner.top(LINE, GAP);
    text(frame, line, &progress.detail, TEXT, p.quiet);
    let label = if is_stopping { "Stopping…" } else { "Stop" };
    let stop = Button { label, is_disabled: is_stopping, ..Button::default() };
    flow(frame, look, &mut inner, &[(id, stop)]).is_some()
}

pub fn surface(frame: &mut Frame<'_>, look: &Look, place: Rect) {
    frame.paint_rect(place, 8., look.palette.shoal);
}

pub fn hairline(frame: &mut Frame<'_>, look: &Look, place: Rect) {
    frame.paint_rect(Rect { height: 1., ..place }, 0., look.palette.contour);
}

#[derive(Default)]
pub struct Searched {
    pub is_changed: bool,
    /// Enter: on to what was found.
    pub is_submitted: bool,
    pub is_cleared: bool,
}

/// The box around a field, and what's typed in it.
pub fn text_field(
    frame: &mut Frame<'_>,
    look: &Look,
    id: u64,
    place: Rect,
    (label, placeholder): (&str, &str),
    editor: &mut TextEditor,
) -> bool {
    field_box(frame, look, id, place);
    let options = TextEditOptions { placeholder, style: TEXT, line_height: LINE, ..Default::default() };
    let inside = Space(place).inset(8., (place.height - LINE) / 2.).0;
    frame.text_edit_at(id, inside, label, editor, &options).response.changed
}

fn field_box(frame: &mut Frame<'_>, look: &Look, id: u64, place: Rect) {
    let p = &look.palette;
    frame.paint_rect(place, 6., p.shoal);
    let is_focused = frame.focused_id() == Some(id);
    frame.paint_outline(place, 6., 1., if is_focused { p.depth[3] } else { p.contour });
}

pub fn search_field(
    frame: &mut Frame<'_>,
    look: &Look,
    (id, clear_id): (u64, u64),
    place: Rect,
    label: &str,
    editor: &mut TextEditor,
) -> Searched {
    field_box(frame, look, id, place);
    let mut space = Space(place).inset(8., 6.);
    let left = space.left(15., 8.);
    icon(frame, "search", left, 15., look.palette.quiet);
    let mut is_cleared = false;
    if !editor.is_empty() {
        let clear = Button { label: "Clear", icon: Some("x"), is_icon_only: true, ..Button::default() };
        is_cleared = clear.show(frame, look, clear_id, space.right(20., 4.));
    }
    let options = TextEditOptions { placeholder: label, style: TEXT, line_height: LINE, ..Default::default() };
    let answer = frame.text_edit_at(id, space.0, label, editor, &options);
    Searched { is_changed: answer.response.changed, is_submitted: answer.submitted, is_cleared }
}

/// Whether any of it is in the window, or close enough for Tab to get there.
pub fn is_seen(place: Rect, area: Rect) -> bool {
    place.y + place.height > area.y - area.height && place.y < area.y + area.height * 2.
}

/// A page that's taller than the window.
#[derive(Default)]
pub struct Scroller {
    offset: f32,
    /// Known once it was drawn.
    height: f32,
    bar: ScrollbarDragState,
}

impl Scroller {
    pub fn rewind(&mut self) {
        self.offset = 0.;
    }

    /// `build` draws from the top of the space it gets, and returns what it
    /// left of it.
    pub fn show(
        &mut self,
        frame: &mut Frame<'_>,
        id: u64,
        area: Rect,
        are_arrows_free: bool,
        build: impl FnOnce(&mut Frame<'_>, Space) -> Space,
    ) {
        self.roll(frame, id, area, (MARGIN, are_arrows_free), |frame, space| build(frame, space.column()));
    }

    /// The same for a part of something, with no room around it but `margin`
    /// over and under what's in it.
    pub fn roll(
        &mut self,
        frame: &mut Frame<'_>,
        id: u64,
        area: Rect,
        (margin, are_arrows_free): (f32, bool),
        build: impl FnOnce(&mut Frame<'_>, Space) -> Space,
    ) {
        let most = (self.height - area.height).max(0.);
        let by = match () {
            _ if frame.pressed_key(Key::PageDown) => area.height * 0.9,
            _ if frame.pressed_key(Key::PageUp) => area.height * -0.9,
            _ if are_arrows_free && frame.pressed_key(Key::Down) => 40.,
            _ if are_arrows_free && frame.pressed_key(Key::Up) => -40.,
            _ => 0.,
        };
        self.offset = (self.offset + by).clamp(0., most);
        frame.scroll_viewport(id, area, &mut self.offset, most);
        // More room than any page needs, to see how much it takes.
        const ROOM: f32 = 1e6;
        let top = area.y - self.offset;
        let inside = Space(Rect { y: top + margin, height: ROOM, ..area });
        let mut height = self.height;
        frame.within(area, |frame| height = build(frame, inside).0.y - top + margin);
        if (height - self.height).abs() > 0.5 {
            self.height = height;
            frame.request_animation();
        }
        if most > 0. {
            let track = Rect { x: area.x + area.width - 9., width: 6., ..area };
            let moved = frame.vertical_scrollbar_painted(
                id ^ (1 << 41),
                track,
                &mut self.offset,
                area.height,
                self.height,
                &mut self.bar,
            );
            if moved.changed {
                frame.request_animation();
            }
        }
    }
}
