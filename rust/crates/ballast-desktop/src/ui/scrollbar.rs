//! A scroll bar that only shows where one is, and can be dragged. GPUI
//! scrolls but draws none.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, DispatchPhase, IntoElement, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, ScrollHandle, Styled, UniformListScrollHandle, Window, canvas, fill, point, px, size,
};

use super::theme;

pub trait Scrolls: Clone + 'static {
    /// How far down it is, and how far it can go.
    fn position(&self) -> (Pixels, Pixels);
    fn scroll_to(&self, position: Pixels);
}

impl Scrolls for ScrollHandle {
    fn position(&self) -> (Pixels, Pixels) {
        (-self.offset().y, self.max_offset().y)
    }
    fn scroll_to(&self, position: Pixels) {
        self.set_offset(point(self.offset().x, -position));
    }
}

impl Scrolls for UniformListScrollHandle {
    fn position(&self) -> (Pixels, Pixels) {
        self.0.borrow().base_handle.position()
    }
    fn scroll_to(&self, position: Pixels) {
        self.0.borrow().base_handle.scroll_to(position);
    }
}

impl Scrolls for ListState {
    fn position(&self) -> (Pixels, Pixels) {
        (-self.scroll_px_offset_for_scrollbar().y, self.max_offset_for_scrollbar().y)
    }
    fn scroll_to(&self, position: Pixels) {
        self.set_offset_from_scrollbar(point(px(0.), -position));
    }
}

const WIDTH: Pixels = px(10.);
const SHORTEST: Pixels = px(28.);

/// A thumb being dragged.
#[derive(Clone, Copy)]
struct Grip {
    /// Where on the thumb the pointer took hold.
    at: Pixels,
    /// Whose thumb it is.
    track: Point<Pixels>,
}

thread_local! {
    static HELD: Rc<Cell<Option<Grip>>> = Rc::default();
}

/// Along the right edge of the nearest positioned element.
pub fn scrollbar(scrolls: impl Scrolls) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, (), window, cx| paint(scrolls, bounds, window, cx))
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .w(WIDTH)
}

fn paint(scrolls: impl Scrolls, track: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let (position, max) = scrolls.position();
    if max <= px(1.) {
        return;
    }
    let height = track.size.height;
    let length = (height * (height / (height + max))).max(SHORTEST).min(height);
    let travel = (height - length).max(px(1.));
    let top = track.top() + travel * (position / max).clamp(0., 1.);
    let thumb = Bounds::new(point(track.left() + px(2.), top), size(WIDTH - px(4.), length));
    window.paint_quad(fill(thumb, theme(cx).depth[2].opacity(0.55)).corner_radii(px(3.)));

    let held = HELD.with(Rc::clone);
    window.on_mouse_event({
        let (held, scrolls) = (held.clone(), scrolls.clone());
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !track.contains(&event.position) {
                return;
            }
            let at = if thumb.contains(&event.position) { event.position.y - top } else { length / 2. };
            held.set(Some(Grip { at, track: track.origin }));
            scrolls.scroll_to(max * ((event.position.y - at - track.top()) / travel).clamp(0., 1.));
            window.refresh();
            cx.stop_propagation();
        }
    });
    window.on_mouse_event({
        let held = held.clone();
        move |event: &MouseMoveEvent, _, window, _| {
            let Some(grip) = held.get().filter(|g| g.track == track.origin) else { return };
            if event.pressed_button != Some(MouseButton::Left) {
                return held.set(None);
            }
            scrolls.scroll_to(max * ((event.position.y - grip.at - track.top()) / travel).clamp(0., 1.));
            window.refresh();
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| held.set(None));
}
