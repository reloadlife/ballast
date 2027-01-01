//! Free space, what fills the disk, and what's worth doing about it.

use ballast_app::block::{self, Part, Scene};
use ballast_app::findings;
use ballast_app::health;
use ballast_app::home::{self as words, SHORT_LIST};
use ballast_app::palette::Palette;
use ballast_core::findings::{Action, Finding, Rank};
use ballast_core::format;
use ballast_core::status::Status;
use bhoo::{Color, ControlOptions, Frame, PointerShape, Rect, Role, TextStyle};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, HERO, LINE, Look, MEDIUM, Scroller, Space, TALL, TEXT};

const PAGE: u64 = 4000;
const DISK: u64 = 4001;
const TOGGLE: u64 = 4002;
const BRING_BACK: u64 = 4003;
const HEALTH: u64 = 4004;
const LEGEND: u64 = 4010;

const SECTION: f32 = 24.;
/// Inside a surface, and between the parts of a row.
const INSET: f32 = 16.;
const FIGURE: TextStyle = TextStyle { size: 84., ..HERO };
const FIGURES: f32 = 300.;
const BLOCK: f32 = 340.;
const LEGEND_ROW: f32 = 30.;
const SWATCH: f32 = 13.;
const MARK: f32 = 20.;

/// What was clicked. Done after everything is drawn, for the next frame.
enum Clicked {
    Part(Part),
    Act(Action),
    Later(Finding),
    Toggle,
    BringBack,
    Health,
}

#[derive(Default)]
pub struct Home {
    /// The part that stands out, on the block and in the list beside it.
    pointed: Option<Part>,
    shows_all: bool,
    scroll: Scroller,
}

impl Home {
    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        let (shown, shows_all) = (self.pointed, self.shows_all);
        let (mut pointed, mut clicked) = (None, None);
        self.scroll.show(frame, PAGE, area, state.are_arrows_free, |frame, mut space| {
            if let Some(status) = state.status() {
                storage(frame, look, &mut space, (status, state), shown, &mut pointed, &mut clicked);
            }
            list(frame, look, &mut space, state, shows_all, &mut clicked);
            if checks(frame, look, &mut space, state) {
                clicked = Some(Clicked::Health);
            }
            if let Some(note) = state.loaded.as_ref().and_then(|loaded| words::locked_note(loaded.locked)) {
                space.paragraph(frame, &note, TEXT, look.palette.quiet, 0.);
            }
            // As much under the last part as over the first.
            space.0.y -= SECTION;
            space
        });
        if self.pointed != pointed {
            self.pointed = pointed;
            frame.request_animation();
        }
        match clicked {
            Some(Clicked::Part(part)) => state.open_part(part),
            Some(Clicked::Act(action)) => state.act(&action),
            Some(Clicked::Later(finding)) => state.dismiss(&finding),
            Some(Clicked::Toggle) => self.shows_all = !self.shows_all,
            Some(Clicked::BringBack) => state.bring_back(),
            Some(Clicked::Health) => state.act(&Action::HealthChecks),
            None => return,
        }
        frame.request_animation();
    }
}

// MARK: The disk

fn storage(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    (status, state): (&Status, &State),
    shown: Option<Part>,
    pointed: &mut Option<Part>,
    clicked: &mut Option<Clicked>,
) {
    let p = &look.palette;
    let parts = block::parts(&status.segments, state.loaded.as_ref().map_or(0, |loaded| loaded.trash));
    let is_wide = space.0.width >= 608.;
    let figures = FIGURE.size + LINE * 2. + INSET + parts.len() as f32 * LEGEND_ROW;
    let mut place = Space(space.top(if is_wide { figures.max(BLOCK) } else { figures }, SECTION));
    let mut left = if is_wide {
        let left = place.left(FIGURES, SECTION);
        Space(Rect { y: left.y + (left.height - figures) / 2., height: figures, ..left })
    } else {
        place
    };
    if is_wide {
        disk(frame, look, place.0, (&parts, status.free_bytes), shown, pointed, clicked);
    }
    let is_low = state.preferences.low_space_alert && status.free_bytes < state.preferences.low_space_threshold();
    let line = left.top(FIGURE.size, 0.);
    ui::text(frame, line, &format::bytes(status.free_bytes), FIGURE, if is_low { p.hazard } else { p.text });
    let line = left.top(LINE, 0.);
    ui::text(frame, line, &words::free_on(status), MEDIUM, p.text);
    let line = left.top(LINE, INSET);
    ui::text(frame, line, &words::used(status), TEXT, p.quiet);
    for (i, (part, bytes)) in parts.iter().enumerate() {
        let row = left.top(LEGEND_ROW, 0.);
        // Its edges stand out, so that what's in it lines up with the rest.
        let bounds = Rect { x: row.x - 8., width: row.width + 16., ..row };
        let size = format::bytes(*bytes);
        let label = format!("{}, {size}", part.title());
        let response = frame.control(LEGEND + i as u64, bounds, &label, ControlOptions::default());
        if response.hovered {
            frame.set_pointer_shape(PointerShape::Hand);
        }
        let is_walked = frame.keyboard_focused(response);
        if response.hovered || is_walked && pointed.is_none() {
            *pointed = Some(*part);
        }
        if response.clicked {
            *clicked = Some(Clicked::Part(*part));
        }
        if shown == Some(*part) {
            frame.paint_rect(bounds, 6., p.contour);
        }
        if is_walked {
            frame.paint_outline(bounds, 6., 2., p.depth[3]);
        }
        let mut row = Space(row);
        let square = row.left(SWATCH, GAP);
        swatch(frame, p, *part, square);
        let right = row.right(frame.text_width(&size, MEDIUM).ceil() + 1., GAP);
        ui::text(frame, right, &size, TextStyle { align: 2, ..MEDIUM }, p.text);
        ui::text(frame, row.0, part.title(), TEXT, p.text);
    }
}

/// Hatched for the Trash: on its way out, by line and not by hue.
fn swatch(frame: &mut Frame<'_>, p: &Palette<Color>, part: Part, place: Rect) {
    let Rect { x, y, .. } = Rect { y: place.y + (place.height - SWATCH) / 2., ..place };
    frame.paint_rect(Rect { x, y, width: SWATCH, height: SWATCH }, 3., p.part(part));
    if part == Part::Trash {
        let (start, middle, end) = (1., SWATCH / 2., SWATCH - 1.);
        for (from, to) in
            [([start, middle], [middle, start]), ([start, end], [end, start]), ([middle, end], [end, middle])]
        {
            frame.paint_line([x + from[0], y + from[1]], [x + to[0], y + to[1]], 1.5, p.quiet);
        }
    }
}

/// The disk as a solid object. It's drawn when something changed, and never
/// moves by itself.
fn disk(
    frame: &mut Frame<'_>,
    look: &Look,
    place: Rect,
    (parts, free): (&[(Part, i64)], i64),
    shown: Option<Part>,
    pointed: &mut Option<Part>,
    clicked: &mut Option<Clicked>,
) {
    let (width, height) = (f64::from(place.width), f64::from(place.height));
    let scene = |lifted| block::scene(parts, free, lifted, width, height);
    let held: Vec<String> =
        parts.iter().map(|(part, bytes)| format!("{} {}", part.title(), format::bytes(*bytes))).collect();
    let label = format!("{}, {} free", held.join(", "), format::bytes(free));
    // The keyboard has the list beside it, which says and does the same.
    let options = ControlOptions { role: Role::Group, tab_stop: false, ..ControlOptions::default() };
    let response = frame.control(DISK, place, &label, options);
    let rest = scene(None);
    if let Some([x, y]) = frame.pointer().filter(|_| response.hovered) {
        // Pointing works on the blocks at rest, or a lifted one could slip
        // out from under the pointer.
        *pointed = rest.part_at((f64::from(x - place.x), f64::from(y - place.y)));
        if let Some(part) = *pointed {
            frame.set_pointer_shape(PointerShape::Hand);
            if response.clicked {
                *clicked = Some(Clicked::Part(part));
            }
        }
    }
    draw(frame, &look.palette, place, &if shown.is_some() { scene(shown) } else { rest });
}

fn draw(frame: &mut Frame<'_>, p: &Palette<Color>, place: Rect, scene: &Scene) {
    let mut fill = |points: &[block::Point; 4], color: Color| {
        frame.paint_quad(points.map(|(x, y)| [place.x + x as f32, place.y + y as f32]), color);
    };
    let shaded = |color: Color, dark: f64| {
        let part = |value: u8| (f64::from(value) * (1. - dark)).round() as u8;
        Color(part(color.0), part(color.1), part(color.2), color.3)
    };
    for side in &scene.deck_sides {
        fill(&side.points, shaded(p.shoal, 0.34 - 0.18 * side.light));
    }
    fill(&scene.deck.points, p.shoal);
    for block in &scene.blocks {
        fill(&block.shade, Color(0, 0, 0, if p.is_dark { 82 } else { 31 }));
    }
    for block in &scene.blocks {
        let color = p.part(block.part);
        for side in &block.sides {
            fill(&side.points, shaded(color, 0.5 - 0.36 * side.light));
        }
        fill(&block.top.points, color);
    }
}

// MARK: What to do

fn list(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    state: &State,
    shows_all: bool,
    clicked: &mut Option<Clicked>,
) {
    let p = &look.palette;
    if state.loaded.is_none() {
        let surface = space.top(LINE + INSET * 2., SECTION);
        ui::surface(frame, look, surface);
        let line = Space(surface).inset(INSET, INSET).0;
        return ui::text(frame, line, words::not_yet(state.is_loading()), TEXT, p.quiet);
    }
    let (count, hidden) = (state.findings.len(), state.put_off);
    let has_links = count > SHORT_LIST || hidden > 0;
    let gap = if has_links { 8. } else { SECTION };
    if count == 0 {
        let surface = space.top(200., gap);
        ui::surface(frame, look, surface);
        let inside = Space(surface).inset(INSET, 0.).0;
        ui::empty(frame, look, inside, "circle-check", words::NOTHING, &words::nothing_note());
    } else {
        let is_wide = space.0.width >= 596.;
        let shown = &state.findings[..if shows_all { count } else { count.min(SHORT_LIST) }];
        let width = space.0.width - INSET * 2.;
        let rows: Vec<Row<'_>> =
            shown.iter().enumerate().map(|(i, finding)| Row::of(frame, finding, i == 0, is_wide, width)).collect();
        let surface = space.top(rows.iter().map(Row::height).sum(), gap);
        ui::surface(frame, look, surface);
        let mut inner = Space(surface).inset(INSET, 0.);
        for (i, row) in rows.iter().enumerate() {
            let place = inner.top(row.height(), 0.);
            if i > 0 {
                ui::hairline(frame, look, place);
            }
            if let Some(answer) = row.show(frame, look, place, state.job.is_some()) {
                *clicked = Some(answer);
            }
        }
    }
    if has_links {
        let mut line = Space(space.top(CONTROL, SECTION));
        if count > SHORT_LIST {
            let label = words::toggle(shows_all, count);
            let link = Button { label: &label, is_link: true, ..Button::default() };
            let width = link.width(frame);
            if link.show(frame, look, TOGGLE, line.left(width, GAP)) {
                *clicked = Some(Clicked::Toggle);
            }
        }
        if hidden > 0 {
            let label = words::bring_back(hidden);
            let link = Button { label: &label, hint: words::BRING_BACK_HINT, is_link: true, ..Button::default() };
            let width = link.width(frame);
            if link.show(frame, look, BRING_BACK, line.left(width, 0.)) {
                *clicked = Some(Clicked::BringBack);
            }
        }
    }
}

/// How the computer's own checks went, and the way to them. Whether it was
/// clicked.
fn checks(frame: &mut Frame<'_>, look: &Look, space: &mut Space, state: &State) -> bool {
    let p = &look.palette;
    let report = state.health.as_ref();
    let verdict = health::summary(report).state;
    let title = health::on_home(report);
    let side = (MARK + INSET) * 2.;
    let lines = frame.paragraph_lines(health::ON_HOME, space.0.width - INSET * 2. - side, TEXT).max(1) as f32;
    let place = space.top(GAP * 2. + LINE * (1. + lines), SECTION);
    let response = frame.control(HEALTH, place, &format!("Health: {title}"), ControlOptions::default());
    ui::surface(frame, look, place);
    if response.hovered {
        frame.set_pointer_shape(PointerShape::Hand);
        frame.paint_rect(place, 8., p.contour);
    }
    if frame.keyboard_focused(response) {
        frame.paint_outline(place, 8., 2., p.depth[3]);
    }
    let mut line = Space(place).inset(INSET, GAP);
    let mark = line.left(MARK, INSET);
    ui::icon(frame, health::icon(verdict), mark, MARK, look.state(verdict));
    let end = line.right(MARK, INSET);
    ui::icon(frame, "chevron-right", end, 16., p.quiet);
    line.paragraph(frame, &title, MEDIUM, p.text, 0.);
    line.paragraph(frame, health::ON_HOME, TEXT, p.quiet, 0.);
    response.clicked
}

/// One finding, and how much room its parts take.
struct Row<'a> {
    finding: &'a Finding,
    button: String,
    /// The page's one plate is the first one's button.
    is_first: bool,
    /// Its buttons are beside the words, and not under them.
    is_wide: bool,
    controls: f32,
    title: f32,
    why: f32,
}

impl<'a> Row<'a> {
    fn of(frame: &Frame<'_>, finding: &'a Finding, is_first: bool, is_wide: bool, width: f32) -> Self {
        let button = findings::button(&finding.action).unwrap_or_default();
        // There's always room for Not Now, which keeps the buttons on one edge.
        let controls = act(&button, is_first, false).width(frame) + 4. + CONTROL;
        let words = width - MARK - INSET - if is_wide { controls + INSET } else { 0. };
        let (style, height) = if is_first { (HEADING, TALL) } else { (MEDIUM, LINE) };
        let lines = |text: &str, style| frame.paragraph_lines(text, words, style).max(1) as f32;
        let (title, why) = (lines(&finding.title, style) * height, lines(&finding.why, TEXT) * LINE);
        Self { finding, button, is_first, is_wide, controls, title, why }
    }

    fn padding(&self) -> f32 {
        if self.is_first { 16. } else { 12. }
    }

    fn height(&self) -> f32 {
        let words = self.title + 2. + self.why;
        self.padding() * 2. + if self.is_wide { words.max(CONTROL) } else { words + 8. + CONTROL }
    }

    fn show(&self, frame: &mut Frame<'_>, look: &Look, place: Rect, is_busy: bool) -> Option<Clicked> {
        let p = &look.palette;
        let finding = self.finding;
        let mut clicked = None;
        let mut line = Space(place).inset(0., self.padding());
        let mark = line.left(MARK, INSET);
        let mark = if self.is_wide { mark } else { Rect { height: if self.is_first { TALL } else { LINE }, ..mark } };
        match finding.level {
            _ if finding.rank <= Rank::Hurting => ui::icon(frame, "circle-alert", mark, MARK, p.hazard),
            Some(level) => ui::verdict(frame, look, level, mark, MARK),
            None => ui::icon(frame, findings::icon(finding.kind), mark, MARK, p.quiet),
        }
        let controls = if self.is_wide {
            let right = line.right(self.controls, INSET);
            Rect { y: right.y + (right.height - CONTROL) / 2., height: CONTROL, ..right }
        } else {
            line.bottom(CONTROL, 8.)
        };
        let words = self.title + 2. + self.why;
        let mut text = Space(Rect { y: line.0.y + (line.0.height - words) / 2., height: words, ..line.0 });
        text.paragraph(frame, &finding.title, if self.is_first { HEADING } else { MEDIUM }, p.text, 2.);
        text.paragraph(frame, &finding.why, TEXT, p.quiet, 0.);

        let mut controls = Space(controls);
        let act = act(&self.button, self.is_first, is_busy && findings::needs_idle_disk(&finding.action));
        let width = act.width(frame);
        if act.show(frame, look, ui::id_of("act", finding.id()), controls.left(width, 4.)) {
            clicked = Some(Clicked::Act(finding.action.clone()));
        }
        if finding.can_dismiss() {
            let later = Button { label: "Not Now", icon: Some("x"), is_icon_only: true, ..Button::default() };
            let later = Button { hint: words::LATER_HINT, ..later };
            if later.show(frame, look, ui::id_of("later", finding.id()), controls.left(CONTROL, 0.)) {
                clicked = Some(Clicked::Later(finding.clone()));
            }
        }
        clicked
    }
}

fn act(label: &str, is_first: bool, is_disabled: bool) -> Button<'_> {
    Button { label, is_primary: is_first, is_disabled, ..Button::default() }
}
