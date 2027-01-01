//! What the pages draw with: Ballast's look on Libbhoo's parts.

use ballast_app::palette::{Palette, verdict_icon};
use ballast_core::safety::Level;
use bhoo::{Color, Frame, ImageFit, PointerShape, Rect, Role, TextStyle, Theme};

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
pub const LINE: f32 = 20.;
/// A button, and everything in a line with one.
pub const CONTROL: f32 = 30.;
pub const GAP: f32 = 12.;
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
    /// One of several, of which one is on.
    pub chosen: Option<bool>,
    pub is_disabled: bool,
    pub hint: &'a str,
}

impl Button<'_> {
    fn style(&self) -> TextStyle {
        if self.is_primary { BOLD } else { MEDIUM }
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
        let p = &look.palette;
        let response = frame.target(id, bounds, self.label, !self.is_disabled, Role::Button);
        let is_over = response.hovered && !self.is_disabled;
        let stronger = |color: Color| Color(color.0, color.1, color.2, (f32::from(color.3) * 1.7) as u8);
        let (mut background, mut ink) = match self {
            Self { chosen: Some(true), .. } => (p.ink(), p.on_ink),
            Self { chosen: Some(false), .. } => (if is_over { p.contour } else { CLEAR }, p.text),
            Self { is_primary: true, .. } => (p.accent.opacity(if is_over { 0.88 } else { 1. }), p.on_accent),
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
        let padding = if self.is_link { 4. } else { 14. };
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
        let hint = if self.is_icon_only { self.label } else { self.hint };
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
    let note_height = frame.paragraph_lines(note, width, centered) as f32 * LINE;
    let height = 34. + 16. + 24. + 8. + note_height;
    let y = place.y + ((place.height - height) / 2.).max(0.);
    let mut space =
        Space(Rect { x: place.x + (place.width - width) / 2., y, width, height: place.y + place.height - y });
    let top = space.top(34., 16.);
    icon(frame, name, top, 34., p.depth[3]);
    let line = space.top(24., 8.);
    text(frame, line, title, TextStyle { size: 18., align: 1, ..BOLD }, p.text);
    let lines = space.top(note_height, 16.);
    frame.paragraph(lines, note, p.quiet, centered, LINE);
    space.0
}
