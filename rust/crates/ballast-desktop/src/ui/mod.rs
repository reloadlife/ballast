//! The pieces pages are made of.

pub mod assets;
pub mod frame;
pub mod input;
pub mod scrollbar;
pub mod theme;

use std::rc::Rc;

use ballast_core::safety::Level;
use gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, CursorStyle, Div, ElementId, Entity, FontFeatures, FontWeight,
    Hsla, IntoElement, ParentElement, Pixels, Render, RenderOnce, Role, SharedString, Stateful, Styled, Svg, Toggled,
    Window, div, prelude::*, px, relative, svg,
};

use crate::logic::cleanup::Tick;
use crate::state::{Ballast, Job};
pub use theme::{HERO, TEXT, Theme, theme};

/// The widest one column of rows gets: past this a name and its figure are
/// too far apart to read as one row.
pub const COLUMN: Pixels = px(960.);

pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg().path(name).size(px(size)).flex_none().text_color(color)
}

/// Figures of one width, so a column of sizes lines up.
pub fn tabular<E: Styled>(element: E) -> E {
    element.font_features(FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
}

pub fn quiet(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_sm().text_color(theme(cx).quiet).child(text.into())
}

pub fn heading(text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    let name = text.clone();
    div()
        .id(ElementId::Name(text.clone()))
        .role(Role::Heading)
        .aria_label(name)
        .text_lg()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// Grouped rows on the page.
pub fn surface(cx: &App) -> Div {
    div().flex().flex_col().bg(theme(cx).shoal).rounded(px(8.))
}

pub fn hairline(cx: &App) -> Div {
    div().h(px(1.)).w_full().flex_none().bg(theme(cx).contour)
}

/// The verdict's shape says it; colour is the second cue, and never red.
pub fn verdict_icon(level: Level, size: f32, cx: &App) -> Svg {
    let name = match level {
        Level::Safe => "circle-check",
        Level::QuitFirst => "circle-pause",
        Level::Caution => "triangle-alert",
        Level::Blocked => "lock",
    };
    icon(name, size, theme(cx).level(level))
}

/// A thin line; unknown progress is an empty one, since nothing here moves
/// by itself.
pub fn progress(fraction: Option<f32>, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(t.depth[0])
        .child(div().h_full().rounded_full().bg(t.depth[3]).w(relative(fraction.unwrap_or(0.).clamp(0., 1.))))
}

/// A line to run in a terminal, and a button that copies it.
pub fn command(id: impl Into<ElementId>, line: impl Into<SharedString>) -> Div {
    let line = line.into();
    let copied = line.to_string();
    div()
        .flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .child(div().min_w_0().text_sm().font_weight(FontWeight::MEDIUM).child(line))
        .child(Button::new(id, "Copy the Command").icon_only("copy").on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
        }))
}

/// How far something of this page's is, and a way to stop it.
pub fn working(job: &Job, model: Entity<Ballast>, cx: &App) -> Div {
    let is_stopping = job.is_stopping();
    let stop = Button::new("stop-this", if is_stopping { "Stopping…" } else { "Stop" })
        .disabled(is_stopping)
        .on_click(move |_, _, cx| model.update(cx, Ballast::stop));
    surface(cx)
        .p_4()
        .gap_3()
        .child(heading(job.title.clone()))
        .child(progress(job.fraction, cx))
        .child(tabular(quiet(job.detail.clone(), cx)))
        .when(job.cancel.is_some(), |this| this.child(div().flex().child(stop)))
}

/// An empty or all-clear page: what it means, and what to do next.
pub fn empty(name: &'static str, title: &str, text: &str, action: Option<AnyElement>, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_4()
        .p_8()
        .w_full()
        .child(icon(name, 34., t.depth[3]))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).text_center().child(title.to_owned()))
                .child(div().max_w(px(420.)).text_center().text_color(t.quiet).child(text.to_owned())),
        )
        .children(action)
}

type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    /// The page's one plate.
    Primary,
    Destructive,
    /// Text only.
    Link,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<&'static str>,
    is_icon_only: bool,
    look: Look,
    is_disabled: bool,
    is_chosen: Option<bool>,
    hint: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            is_icon_only: false,
            look: Look::Plain,
            is_disabled: false,
            is_chosen: None,
            hint: None,
            on_click: None,
        }
    }
    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }
    /// The label becomes the tooltip.
    pub fn icon_only(mut self, icon: &'static str) -> Self {
        (self.icon, self.is_icon_only, self.hint) = (Some(icon), true, Some(self.label.clone()));
        self
    }
    pub fn primary(mut self) -> Self {
        self.look = Look::Primary;
        self
    }
    pub fn destructive(mut self) -> Self {
        self.look = Look::Destructive;
        self
    }
    pub fn link(mut self) -> Self {
        self.look = Look::Link;
        self
    }
    pub fn disabled(mut self, is_disabled: bool) -> Self {
        self.is_disabled = is_disabled;
        self
    }
    /// One of several, of which one is on.
    pub fn chosen(mut self, is_chosen: bool) -> Self {
        self.is_chosen = Some(is_chosen);
        self
    }
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// The outline of what the keyboard is on.
pub fn focus_ring<E: InteractiveElement>(element: E, cx: &App) -> E {
    let ring = theme(cx).depth[3];
    element.focus_visible(move |style| style.border_color(ring))
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx);
        let clear = gpui::transparent_black();
        let (mut background, mut text, hover) = match self.look {
            Look::Plain => (t.contour, t.text, t.contour.opacity(t.contour.a * 1.7)),
            Look::Primary => (t.accent, t.on_accent, t.accent.opacity(0.88)),
            Look::Destructive => (t.destructive, gpui::white(), t.destructive.opacity(0.88)),
            Look::Link => (clear, t.quiet, clear),
        };
        if self.is_icon_only {
            (background, text) = (clear, t.quiet);
        }
        match self.is_chosen {
            Some(true) => (background, text) = (t.ink(), t.on_ink),
            Some(false) => (background, text) = (clear, t.text),
            None => {}
        }
        if self.is_disabled {
            background = if background == clear { clear } else { t.contour };
            text = t.quiet.opacity(0.6);
        }
        let is_on = self.is_chosen == Some(true);
        let button = div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label.clone())
            .when_some(self.is_chosen, |this, chosen| this.aria_selected(chosen))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_2()
            .h(px(30.))
            .rounded(px(6.))
            .border_2()
            .border_color(clear)
            .bg(background)
            .text_color(text)
            .text_sm()
            .whitespace_nowrap()
            .font_weight(if self.look == Look::Primary || self.look == Look::Destructive {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .map(|this| match (self.is_icon_only, self.look) {
                (true, _) => this.w(px(30.)),
                (_, Look::Link) => this.px_1(),
                _ => this.px_3(),
            })
            .children(self.icon.map(|name| icon(name, 15., text)))
            .when(!self.is_icon_only, |this| this.child(self.label.clone()))
            .when_some(self.hint, |this, hint| this.tooltip(tooltip(hint)));
        if self.is_disabled {
            return button;
        }
        let link = self.look == Look::Link;
        let quiet_hover = self.is_icon_only || self.is_chosen == Some(false);
        focus_ring(button, cx)
            .tab_index(0)
            .cursor(CursorStyle::PointingHand)
            .when(!is_on, |this| {
                this.hover(move |style| match () {
                    () if link => style.text_color(t.text).underline(),
                    () if quiet_hover => style.bg(t.contour),
                    () => style.bg(hover),
                })
            })
            .when_some(self.on_click, |this, on_click| {
                this.on_click(move |event, window, cx| on_click(event, window, cx))
            })
    }
}

/// A tick box; `label` is what a screen reader says for it.
pub fn tick_box(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    tick: Tick,
    cx: &App,
    on_click: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let t = theme(cx);
    let is_on = tick != Tick::Off;
    let mark = if tick == Tick::On { "check" } else { "minus" };
    // The box is small, what can be clicked isn't.
    let target = div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(label)
        .aria_toggled(match tick {
            Tick::On => Toggled::True,
            Tick::Some => Toggled::Mixed,
            Tick::Off => Toggled::False,
        })
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(px(6.))
        .border_2()
        .border_color(gpui::transparent_black())
        .tab_index(0)
        .cursor(CursorStyle::PointingHand);
    focus_ring(target, cx)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(tick != Tick::On, window, cx);
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(18.))
                .rounded(px(4.))
                .border_1()
                .border_color(if is_on { t.ink() } else { t.depth[2] })
                .when(is_on, |this| this.bg(t.ink()).child(icon(mark, 13., t.on_ink))),
        )
}

/// On or off, for a setting.
pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    is_on: bool,
    cx: &App,
    on_click: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let t = theme(cx);
    let track = div()
        .id(id)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
        .flex()
        .flex_none()
        .items_center()
        .w(px(44.))
        .h(px(26.))
        .p(px(2.))
        .rounded_full()
        .border_2()
        .border_color(gpui::transparent_black())
        .bg(if is_on { t.depth[3] } else { t.depth[1] })
        .tab_index(0)
        .cursor(CursorStyle::PointingHand)
        .when(is_on, |this| this.justify_end());
    focus_ring(track, cx)
        .on_click(move |_, window, cx| on_click(!is_on, window, cx))
        .child(div().size(px(18.)).rounded_full().bg(t.shoal))
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        div()
            .mt_1()
            .max_w(px(420.))
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(t.ink())
            .text_color(t.on_ink)
            .font_family(TEXT)
            .text_sm()
            .child(self.0.clone())
    }
}

pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

/// The same column, for pages that scroll a list of their own.
pub fn in_column(content: impl IntoElement) -> Div {
    div().w_full().flex().flex_none().justify_center().px_6().child(div().w_full().max_w(COLUMN).child(content))
}

/// A heading, a line about it, and what it's about.
pub fn section(title: impl Into<SharedString>, note: &str, content: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().child(heading(title)).when(!note.is_empty(), |this| this.child(quiet(note.to_owned(), cx))))
        .child(content)
}

/// A page's own column: scrolls, centred, never too wide.
pub fn page(id: &'static str, scroll: &gpui::ScrollHandle, content: impl IntoElement) -> Div {
    div()
        .relative()
        .size_full()
        .child(
            div()
                .id(id)
                .size_full()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .child(div().flex().justify_center().px_6().py_6().child(div().w_full().max_w(COLUMN).child(content))),
        )
        .child(scrollbar::scrollbar(scroll.clone()))
}
