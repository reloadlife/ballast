//! A text field of one line.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
    Pixels, Point, Render, Role, ShapedLine, SharedString, Styled, TextRun, UTF16Selection, UnderlineStyle, Window,
    actions, canvas, div, fill, point, prelude::*, px, size,
};

use super::{icon, theme};
use crate::logic::editing::Line;

actions!(
    field,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Submit
    ]
);

pub fn bind_keys(cx: &mut App) {
    let field = Some("Field");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, field),
        KeyBinding::new("delete", Delete, field),
        KeyBinding::new("left", Left, field),
        KeyBinding::new("right", Right, field),
        KeyBinding::new("shift-left", SelectLeft, field),
        KeyBinding::new("shift-right", SelectRight, field),
        KeyBinding::new("home", Home, field),
        KeyBinding::new("end", End, field),
        KeyBinding::new("shift-home", SelectHome, field),
        KeyBinding::new("shift-end", SelectEnd, field),
        KeyBinding::new("ctrl-a", SelectAll, field),
        KeyBinding::new("ctrl-c", Copy, field),
        KeyBinding::new("ctrl-x", Cut, field),
        KeyBinding::new("ctrl-v", Paste, field),
        KeyBinding::new("enter", Submit, field),
    ]);
}

pub enum FieldEvent {
    Changed,
    Submitted,
}

pub struct Field {
    line: Line,
    placeholder: SharedString,
    icon: Option<&'static str>,
    focus: FocusHandle,
    shaped: Option<(ShapedLine, Bounds<Pixels>)>,
    is_dragging: bool,
}

impl EventEmitter<FieldEvent> for Field {}

impl Field {
    pub fn new(placeholder: impl Into<SharedString>, icon: Option<&'static str>, cx: &mut Context<Self>) -> Self {
        Self {
            line: Line::default(),
            placeholder: placeholder.into(),
            icon,
            focus: cx.focus_handle().tab_stop(true),
            shaped: None,
            is_dragging: false,
        }
    }

    pub fn text(&self) -> &str {
        &self.line.text
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.line.text != text {
            self.line.set(text);
            cx.emit(FieldEvent::Changed);
            cx.notify();
        }
    }

    fn edit(&mut self, window: &Window, cx: &mut Context<Self>, change: impl FnOnce(&mut Line)) {
        let before = self.line.text.clone();
        change(&mut self.line);
        if self.line.text != before {
            window.notify_text_input_changed(&self.focus);
            cx.emit(FieldEvent::Changed);
        } else {
            window.notify_text_selection_changed(&self.focus);
        }
        cx.notify();
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        self.shaped.as_ref().map_or(0, |(line, bounds)| line.closest_index_for_x(position.x - bounds.left()))
    }

    fn copy(&self, cx: &mut App) {
        if !self.line.selected().is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.line.selected().to_owned()));
        }
    }

    fn range(&self, utf16: &Range<usize>) -> Range<usize> {
        self.line.offset_at_utf16(utf16.start)..self.line.offset_at_utf16(utf16.end)
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range(&range);
        *actual = Some(self.line.utf16_at(range.start)..self.line.utf16_at(range.end));
        Some(self.line.text[range].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let selection = self.line.selection();
        Some(UTF16Selection {
            range: self.line.utf16_at(selection.start)..self.line.utf16_at(selection.end),
            reversed: self.line.is_reversed(),
        })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.range(&range);
        self.edit(window, cx, |line| {
            line.move_to(range.start, false);
            line.move_to(range.end, true);
        });
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.line.utf16_at(self.line.text.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.line.composing.as_ref().map(|r| self.line.utf16_at(r.start)..self.line.utf16_at(r.end))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, |line| line.composing = None);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.range(&r));
        self.edit(window, cx, |line| line.insert(range, text));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.range(&r));
        self.edit(window, cx, |line| line.compose(range, text, selected));
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range(&range);
        let (line, _) = self.shaped.as_ref()?;
        let x = |at: usize| bounds.left() + line.x_for_index(at);
        Some(Bounds::from_corners(point(x(range.start), bounds.top()), point(x(range.end), bounds.bottom())))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.line.utf16_at(self.index_at(point).min(self.line.text.len())))
    }
}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The text itself, with its selection and cursor.
fn text(field: Entity<Field>) -> impl IntoElement {
    let shaping = field.clone();
    canvas(
        move |_, window, cx| {
            let this = shaping.read(cx);
            let (is_empty, color) = (this.line.text.is_empty(), theme(cx).quiet);
            let shown: SharedString = if is_empty { this.placeholder.clone() } else { this.line.text.clone().into() };
            let style = window.text_style();
            let run = |range: Range<usize>, underline: bool| TextRun {
                len: range.len(),
                font: style.font(),
                color: if is_empty { color } else { style.color },
                background_color: None,
                underline: underline.then(|| UnderlineStyle { color: None, thickness: px(1.), wavy: false }),
                strikethrough: None,
            };
            let all = 0..shown.len();
            let runs: Vec<TextRun> = match this.line.composing.clone().filter(|_| !is_empty) {
                Some(part) => vec![run(0..part.start, false), run(part.clone(), true), run(part.end..all.end, false)],
                None => vec![run(all, false)],
            };
            let runs: Vec<TextRun> = runs.into_iter().filter(|r| r.len > 0).collect();
            let size = style.font_size.to_pixels(window.rem_size());
            window.text_system().shape_line(shown, size, &runs, None)
        },
        move |bounds, line, window, cx| {
            let this = field.read(cx);
            let (focus, selection, cursor) = (this.focus.clone(), this.line.selection(), this.line.cursor());
            window.handle_input(&focus, ElementInputHandler::new(bounds, field.clone()), cx);
            let t = theme(cx);
            let is_focused = focus.is_focused(window);
            // Long text slides so the cursor stays in view.
            let slide = (line.x_for_index(cursor) + px(2.) - bounds.size.width).max(px(0.));
            let origin = point(bounds.left() - slide, bounds.top());
            let x = |at: usize| origin.x + line.x_for_index(at);
            if is_focused && !selection.is_empty() {
                let marked = Bounds::from_corners(
                    point(x(selection.start), bounds.top()),
                    point(x(selection.end), bounds.bottom()),
                );
                window.paint_quad(fill(marked, t.depth[3].opacity(0.3)));
            }
            let _ = line.paint(origin, window.line_height(), gpui::TextAlign::Left, None, window, cx);
            if is_focused && selection.is_empty() {
                let bar = Bounds::new(point(x(cursor), bounds.top()), size(px(1.5), bounds.size.height));
                window.paint_quad(fill(bar, t.text));
            }
            field.update(cx, |this, _| this.shaped = Some((line, Bounds::new(origin, bounds.size))));
        },
    )
    .w_full()
    .h(px(20.))
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let is_focused = self.focus.is_focused(window);
        div()
            .id("field")
            .key_context("Field")
            .track_focus(&self.focus)
            .role(Role::TextInput)
            .aria_label(self.placeholder.clone())
            .aria_value(self.line.text.clone())
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|this, _: &Backspace, window, cx| this.edit(window, cx, |l| l.delete(false))))
            .on_action(cx.listener(|this, _: &Delete, window, cx| this.edit(window, cx, |l| l.delete(true))))
            .on_action(cx.listener(|this, _: &Left, window, cx| this.edit(window, cx, |l| l.step(false, false))))
            .on_action(cx.listener(|this, _: &Right, window, cx| this.edit(window, cx, |l| l.step(true, false))))
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| this.edit(window, cx, |l| l.step(false, true))))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| this.edit(window, cx, |l| l.step(true, true))))
            .on_action(cx.listener(|this, _: &Home, window, cx| this.edit(window, cx, |l| l.move_to(0, false))))
            .on_action(cx.listener(|this, _: &End, window, cx| this.edit(window, cx, |l| l.move_to(usize::MAX, false))))
            .on_action(cx.listener(|this, _: &SelectHome, window, cx| this.edit(window, cx, |l| l.move_to(0, true))))
            .on_action(
                cx.listener(|this, _: &SelectEnd, window, cx| this.edit(window, cx, |l| l.move_to(usize::MAX, true))),
            )
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| this.edit(window, cx, Line::select_all)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Cut, window, cx| {
                this.copy(cx);
                if !this.line.selected().is_empty() {
                    this.edit(window, cx, |l| l.delete(false));
                }
            }))
            .on_action(cx.listener(|this, _: &Paste, window, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    this.edit(window, cx, |l| l.insert(None, &text));
                }
            }))
            .on_action(cx.listener(|_, _: &Submit, _, cx| cx.emit(FieldEvent::Submitted)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.is_dragging = true;
                    let at = this.index_at(event.position);
                    this.edit(window, cx, |l| match event.click_count {
                        1 => l.move_to(at, event.modifiers.shift),
                        _ => l.select_all(),
                    });
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.is_dragging &= event.pressed_button == Some(MouseButton::Left);
                if this.is_dragging {
                    let at = this.index_at(event.position);
                    this.edit(window, cx, |l| l.move_to(at, true));
                }
            }))
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .h(px(32.))
            .px_2()
            .rounded(px(6.))
            .border_1()
            .border_color(if is_focused { t.depth[3] } else { t.contour })
            .bg(t.shoal)
            .text_sm()
            .line_height(px(20.))
            .children(self.icon.map(|name| icon(name, 15., t.quiet)))
            .child(div().flex_1().min_w_0().overflow_hidden().child(text(cx.entity())))
            .when(!self.line.text.is_empty(), |this| {
                this.child(
                    div()
                        .id("clear")
                        .role(Role::Button)
                        .aria_label("Clear")
                        .cursor(CursorStyle::PointingHand)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| this.set_text("", cx)))
                        .child(icon("x", 14., t.quiet)),
                )
            })
    }
}
