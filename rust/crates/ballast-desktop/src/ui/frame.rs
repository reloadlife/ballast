//! The window's own frame where the desktop draws none (GNOME on Wayland):
//! a title bar to move it by, its buttons, and edges to resize it.

use gpui::{
    AnyElement, App, Bounds, CursorStyle, Decorations, HitboxBehavior, IntoElement, MouseButton, ParentElement, Pixels,
    Point, ResizeEdge, Size, Styled, Tiling, Window, canvas, div, point, prelude::*, px,
};

use super::{Button, TEXT, theme};

const EDGE: Pixels = px(8.);
const RADIUS: Pixels = px(10.);

fn edge(at: Point<Pixels>, size: Size<Pixels>) -> Option<ResizeEdge> {
    use ResizeEdge::*;
    let (left, right) = (at.x < EDGE, at.x > size.width - EDGE);
    let (top, bottom) = (at.y < EDGE, at.y > size.height - EDGE);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => TopLeft,
        (_, true, true, _) => TopRight,
        (true, _, _, true) => BottomLeft,
        (_, true, _, true) => BottomRight,
        (true, ..) => Left,
        (_, true, ..) => Right,
        (_, _, true, _) => Top,
        (_, _, _, true) => Bottom,
        _ => return None,
    })
}

fn cursor(edge: ResizeEdge) -> CursorStyle {
    use ResizeEdge::*;
    match edge {
        Top | Bottom => CursorStyle::ResizeUpDown,
        Left | Right => CursorStyle::ResizeLeftRight,
        TopLeft | BottomRight => CursorStyle::ResizeUpLeftDownRight,
        TopRight | BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// `content` in whatever frame this window needs. `close` is what the
/// close button does.
pub fn frame(
    content: AnyElement,
    close: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &App,
) -> AnyElement {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return content;
    };
    window.set_client_inset(EDGE);
    let t = theme(cx);
    div()
        .size_full()
        .map(|this| inset(this, tiling))
        .child(
            canvas(
                |_, window, _| {
                    let all = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
                    window.insert_hitbox(all, HitboxBehavior::Normal)
                },
                |_, hitbox, window, _| {
                    if let Some(edge) = edge(window.mouse_position(), window.viewport_size()) {
                        window.set_cursor_style(cursor(edge), &hitbox);
                    }
                },
            )
            .absolute()
            .size_full(),
        )
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            if let Some(edge) = edge(event.position, window.viewport_size()) {
                window.start_window_resize(edge);
            }
        })
        .child(
            div()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(t.water)
                .border_1()
                .border_color(t.contour)
                .when(!tiling.is_tiled(), |this| this.rounded_t(RADIUS).shadow_md())
                .child(title_bar(close, tiling.is_tiled(), window, cx))
                .child(div().flex_1().min_h_0().child(content)),
        )
        .into_any_element()
}

fn inset<E: Styled>(element: E, tiling: Tiling) -> E {
    let side = |is_tiled: bool| if is_tiled { px(0.) } else { EDGE };
    element.pt(side(tiling.top)).pb(side(tiling.bottom)).pl(side(tiling.left)).pr(side(tiling.right))
}

fn title_bar(
    close: impl Fn(&mut Window, &mut App) + 'static,
    is_tiled: bool,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let t = theme(cx);
    let controls = window.window_controls();
    div()
        .id("title-bar")
        .flex()
        .flex_none()
        .items_center()
        .justify_end()
        .h(px(38.))
        .px_1()
        .bg(t.sidebar)
        // What's inside isn't cut to the frame's corners.
        .when(!is_tiled, |this| this.rounded_t(RADIUS))
        .on_mouse_down(MouseButton::Left, |event, window, _| match event.click_count {
            2 => window.zoom_window(),
            _ => window.start_window_move(),
        })
        .on_mouse_down(MouseButton::Right, |event, window, _| window.show_window_menu(event.position))
        .relative()
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(t.quiet)
                .font_family(TEXT)
                .child("Ballast"),
        )
        .child(
            div()
                .flex()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(controls.minimize, |this| {
                    this.child(
                        Button::new("minimize", "Minimize")
                            .icon_only("minus")
                            .on_click(|_, window, _| window.minimize_window()),
                    )
                })
                .when(controls.maximize, |this| {
                    this.child(
                        Button::new("maximize", "Maximize")
                            .icon_only("square")
                            .on_click(|_, window, _| window.zoom_window()),
                    )
                })
                .child(Button::new("close", "Close").icon_only("x").on_click(move |_, window, cx| close(window, cx))),
        )
}
