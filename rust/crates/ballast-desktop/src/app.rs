//! The window: the sidebar, the open page, and the questions over it.

use std::collections::HashMap;
use std::ops::Range;

use gpui::{
    AnyElement, AnyView, App, Context, CursorStyle, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyBinding, MouseButton, ParentElement, Pixels, Render, Role, SharedString, Styled, StyledText,
    UniformListScrollHandle, Window, actions, div, prelude::*, px, uniform_list,
};

use crate::logic::cleanup::Tick;
use crate::logic::engine::DiskId;
use crate::logic::text::is_typed;
use crate::pages::{Page, PageId, cleanup, explorer, page, pages, settings};
use crate::state::{Ballast, Event, Question, Work};
use crate::ui::input::{Field, FieldEvent};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, Theme, frame, icon, theme, tick_box};

actions!(ballast, [NextFocus, PreviousFocus, Dismiss, Find, ScanAgain, OpenSettings, Quit, Up, Down, Open, Back]);

/// Opens the page at this place in the sidebar.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = ballast, no_json)]
struct OpenPage(usize);

pub fn bind_keys(cx: &mut App) {
    ui::input::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("tab", NextFocus, None),
        KeyBinding::new("shift-tab", PreviousFocus, None),
        KeyBinding::new("escape", Dismiss, None),
        KeyBinding::new("ctrl-f", Find, None),
        KeyBinding::new("ctrl-r", ScanAgain, None),
        KeyBinding::new("f5", ScanAgain, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("up", Up, Some("Rows")),
        KeyBinding::new("down", Down, Some("Rows")),
        KeyBinding::new("enter", Open, Some("Rows")),
        KeyBinding::new("right", Open, Some("Rows")),
        KeyBinding::new("left", Back, Some("Rows")),
        KeyBinding::new("backspace", Back, Some("Rows")),
    ]);
    let keys = ["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9"];
    cx.bind_keys(
        keys.into_iter().take(pages().len()).enumerate().map(|(i, key)| KeyBinding::new(key, OpenPage(i), None)),
    );
}

struct Asked {
    question: Question,
    /// The box that has to be ticked when something can't be undone.
    understood: bool,
    /// Where the word is typed that some questions want in place of the box.
    field: Option<Entity<Field>>,
    rows: UniformListScrollHandle,
    /// Where the keyboard was before.
    before: Option<FocusHandle>,
}

/// The word stands out, and wraps with the rest: it can name many packages.
fn to_type(word: &str) -> StyledText {
    const TEXT: &str = "This can't be undone. To do it, type ";
    let bold = (TEXT.len()..TEXT.len() + word.len(), FontWeight::BOLD.into());
    StyledText::new(format!("{TEXT}{word}")).with_highlights([bold])
}

impl Asked {
    /// Whether a yes counts yet.
    fn is_ready(&self, cx: &App) -> bool {
        match (&self.question.typed, &self.field) {
            (Some(typed), Some(field)) => is_typed(&typed.word, field.read(cx).text()),
            (Some(_), None) => false,
            (None, _) => !self.question.is_irreversible || self.understood,
        }
    }
}

pub struct Root {
    model: Entity<Ballast>,
    current: PageId,
    pages: HashMap<PageId, AnyView>,
    focus: FocusHandle,
    sidebar: FocusHandle,
    dialog: FocusHandle,
    asked: Option<Asked>,
    /// The window was closed during a cleanup: it goes when that's done.
    is_closing: bool,
}

/// Below this the sidebar is only its icons.
const NARROW: Pixels = px(760.);

/// Of the list of what goes for good.
const ROW: Pixels = px(26.);

impl Root {
    pub fn new(model: Entity<Ballast>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&model, window, Self::handle).detach();
        cx.observe_window_appearance(window, |this, window, cx| {
            Theme::apply(this.model.read(cx).saved.appearance, window.appearance(), cx);
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            let is_active = window.is_window_active();
            this.model.update(cx, |model, cx| {
                model.is_active = is_active;
                if is_active {
                    model.refresh_free_space(cx);
                }
                cx.notify();
            });
        })
        .detach();
        // What had the keyboard is gone (a Stop button whose work ended):
        // without this no key would reach the window any more.
        cx.on_focus_lost(window, |this, window, cx| window.focus(&this.focus, cx)).detach();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.may_close(window, cx)).unwrap_or(true)
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            model,
            current: pages()[0].id,
            pages: HashMap::new(),
            focus,
            sidebar: cx.focus_handle().tab_stop(true),
            dialog: cx.focus_handle(),
            asked: None,
            is_closing: false,
        }
    }

    fn handle(&mut self, _: &Entity<Ballast>, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Go(id) => self.go(id, window, cx),
            Event::Idle if self.is_closing => window.remove_window(),
            _ => {}
        }
        cx.notify();
    }

    /// Questions carry what to do, so they're handed over, not looked at.
    fn ask(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        let field = question.typed.is_some().then(|| cx.new(|cx| Field::new("Type it here", None, cx)));
        let before = window.focused(cx);
        window.focus(&self.dialog, cx);
        if let Some(field) = &field {
            window.focus(&field.focus_handle(cx), cx);
            cx.subscribe_in(field, window, |this, _, event, window, cx| match event {
                FieldEvent::Submitted => this.answer(true, window, cx),
                FieldEvent::Changed => cx.notify(),
            })
            .detach();
        }
        self.asked = Some(Asked { question, understood: false, field, rows: UniformListScrollHandle::new(), before });
        cx.notify();
    }

    fn go(&mut self, id: PageId, window: &mut Window, cx: &mut Context<Self>) {
        // A question is about the page under it.
        if self.asked.is_some() {
            return;
        }
        if self.current != id {
            self.current = id;
            self.model.update(cx, |model, cx| {
                model.current = id;
                cx.notify();
            });
            // What had the keyboard isn't on screen any more.
            if !self.sidebar.is_focused(window) {
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    /// A cleanup is never cut off halfway through an item.
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let size = window.viewport_size();
        self.model.update(cx, |model, cx| {
            if model.refusal.is_none() {
                model.saved.window = Some((f32::from(size.width), f32::from(size.height)));
                let _ = model.saved.save();
            }
            model.stop(cx);
        });
        self.is_closing = self.model.read(cx).is_changing_files();
        cx.notify();
        !self.is_closing
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_close(window, cx) {
            window.remove_window();
        }
    }

    fn answer(&mut self, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self.asked.take() else { return };
        if confirmed && !asked.is_ready(cx) {
            self.asked = Some(asked);
            return;
        }
        window.focus(asked.before.as_ref().unwrap_or(&self.focus), cx);
        if confirmed {
            self.model.update(cx, |model, cx| (asked.question.action)(model, cx));
        }
        cx.notify();
    }

    /// A question keeps the keyboard until it's answered.
    fn move_focus(&self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        for _ in 0..500 {
            if forward {
                window.focus_next(cx)
            } else {
                window.focus_prev(cx)
            }
            if self.asked.is_none() || self.dialog.contains_focused(window, cx) {
                break;
            }
        }
    }

    fn move_page(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let at = pages().iter().position(|p| p.id == self.current);
        if let Some(to) = crate::logic::explorer::step(at, by, pages().len()) {
            self.go(pages()[to].id, window, cx);
        }
    }

    /// The open page's own search, or the Explorer's.
    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current != cleanup::PAGE.id {
            self.go(explorer::PAGE.id, window, cx);
        }
        let current = self.current;
        self.model.update(cx, |model, cx| {
            model.find = Some(current);
            cx.notify();
        });
    }

    // MARK: Drawing

    fn sidebar(&self, is_narrow: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let has_keyboard = self.sidebar.is_focused(window) && window.last_input_was_keyboard();
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut group = "";
        for page in pages() {
            if page.group != group {
                group = page.group;
                rows.push(if is_narrow {
                    div().h(px(14.)).into_any_element()
                } else {
                    div().px_3().pt_3().pb_1().text_sm().text_color(t.quiet).child(group).into_any_element()
                });
            }
            rows.push(self.page_row(page, is_narrow, has_keyboard, cx).into_any_element());
        }
        div()
            .id("sidebar")
            .role(Role::Navigation)
            .aria_label("Pages")
            .track_focus(&self.sidebar)
            .key_context("Rows")
            .on_action(cx.listener(|this, _: &Up, window, cx| this.move_page(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Down, window, cx| this.move_page(1, window, cx)))
            .flex()
            .flex_col()
            .flex_none()
            .w(if is_narrow { px(56.) } else { px(204.) })
            .h_full()
            .bg(t.sidebar)
            .child(div().id("pages").flex_1().min_h_0().overflow_y_scroll().px_2().py_3().children(rows))
            .child(self.scan_status(is_narrow, cx))
    }

    fn page_row(
        &self,
        page: &'static Page,
        is_narrow: bool,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = theme(cx);
        let is_current = page.id == self.current;
        let badge = (page.badge)(self.model.read(cx));
        let color = if is_current { t.on_ink } else { t.text };
        div()
            .id(page.id)
            .role(Role::Tab)
            .aria_label(page.title)
            .aria_selected(is_current)
            .relative()
            .flex()
            .items_center()
            .gap_3()
            .h(px(29.))
            .mb(px(1.))
            .px_3()
            .rounded(px(6.))
            .border_2()
            .border_color(if is_current && has_keyboard { t.depth[2] } else { gpui::transparent_black() })
            .when(is_narrow, |this| this.justify_center().px_0().tooltip(ui::tooltip(page.title)))
            .text_color(color)
            .font_weight(FontWeight::MEDIUM)
            .cursor(CursorStyle::PointingHand)
            .map(|this| if is_current { this.bg(t.ink()) } else { this.hover(move |s| s.bg(t.contour)) })
            .on_click(cx.listener(|this, _, window, cx| this.go(page.id, window, cx)))
            .child(icon(page.icon, 17., color))
            .when(!is_narrow, |this| this.child(div().flex_1().truncate().child(page.title)))
            .when(badge > 0 && is_narrow, |this| {
                this.child(div().absolute().top(px(5.)).right(px(7.)).size(px(8.)).rounded_full().bg(t.accent))
            })
            .when(badge > 0 && !is_narrow, |this| {
                this.child(
                    div()
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(t.accent)
                        .text_color(t.on_accent)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(badge.to_string()),
                )
            })
    }

    /// The scan that's running, or how old the figures are and a way to
    /// renew them. Always there, whatever page is open.
    fn scan_status(&self, is_narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let model = self.model.read(cx);
        let job = model.job.as_ref().map(|job| {
            let name = if job.is_stopping() { "Stopping…".to_owned() } else { job.title.clone() };
            (name, job.detail.clone(), job.fraction, job.cancel.is_some() && !job.is_stopping(), job.work)
        });
        let age = model.status().and_then(|s| s.scanned_at).map(ballast_core::dates::ago);
        let has_index = model.has_index;
        let stop =
            Button::new("stop", "Stop").on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::stop)));
        let again = Button::new("scan", "Scan Again")
            .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, |m, cx| m.scan(DiskId::Startup, cx))));
        let area = div().flex_none().flex().flex_col().gap_2().p_3().border_t_1().border_color(t.contour);
        match (job, is_narrow) {
            (Some((_, _, fraction, can_stop, _)), true) => {
                area.child(ui::progress(fraction, cx)).when(can_stop, |this| this.child(stop.icon_only("x")))
            }
            (Some((title, detail, fraction, can_stop, work)), false) => area
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).truncate().child(title))
                .child(ui::progress(fraction, cx))
                .when(!detail.is_empty() && matches!(work, Work::Scan | Work::Read), |this| {
                    this.child(ui::tabular(div().text_xs().text_color(t.quiet).child(detail)))
                })
                .when(can_stop, |this| this.child(stop)),
            (None, _) if !has_index => area.border_t_0(),
            (None, true) => area.child(again.icon_only("refresh-cw")),
            (None, false) => area
                .child(div().text_xs().text_color(t.quiet).child(match age {
                    Some(age) => format!("Scanned {age}"),
                    None => "Not scanned completely".into(),
                }))
                .child(again.icon("refresh-cw").hint("Measure every folder again (Ctrl+R)")),
        }
    }

    fn banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = theme(cx);
        let model = self.model.read(cx);
        let is_fixed = model.settings_error.is_some();
        let text = match &model.settings_error {
            Some(error) => {
                format!(
                    "{error}. Nothing can be cleaned until it's fixed, because it says which folders are protected."
                )
            }
            None => model.error.clone().or_else(|| model.notice.clone())?,
        };
        let is_good = !is_fixed && model.error.is_none();
        let mark = if is_good { icon("circle-check", 17., t.safe) } else { icon("circle-alert", 17., t.hazard) };
        Some(
            div()
                .id("banner")
                .role(Role::Alert)
                .aria_label(text.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .px_6()
                .py_2()
                .bg(t.shoal)
                .border_b_1()
                .border_color(t.contour)
                .child(mark)
                .child(div().flex_1().min_w_0().text_sm().child(text))
                .when(!is_fixed, |this| {
                    this.child(Button::new("dismiss-error", "Dismiss").icon_only("x").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.model.update(cx, |model, cx| {
                                (model.error, model.notice) = (None, None);
                                cx.notify();
                            })
                        },
                    )))
                }),
        )
    }

    fn question(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = theme(cx);
        let asked = self.asked.as_ref()?;
        let (question, understood, is_ready) = (&asked.question, asked.understood, asked.is_ready(cx));
        let confirm = Button::new("confirm", question.confirm.clone())
            .on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx)));
        let confirm =
            if question.is_irreversible { confirm.destructive().disabled(!is_ready) } else { confirm.primary() };
        let cancel =
            Button::new("cancel", "Cancel").on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx)));
        let width =
            (window.viewport_size().width - px(48.)).min(px(if question.typed.is_some() { 560. } else { 460. }));
        let toggle = cx.listener(|this, on: &bool, _, cx| {
            if let Some(asked) = &mut this.asked {
                asked.understood = *on;
            }
            cx.notify();
        });
        let flip = cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
            if let Some(asked) = &mut this.asked {
                asked.understood = !asked.understood;
            }
            cx.notify();
        });
        let list = question
            .typed
            .as_ref()
            .map(|typed| self.goes(typed.items.len(), asked.rows.clone(), window.viewport_size().height, cx));
        let label = "I understand this can't be undone";
        Some(
            div()
                .id("question-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black().opacity(if t.is_dark { 0.55 } else { 0.35 }))
                .occlude()
                .on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx)))
                .child(
                    div()
                        .id("question")
                        .role(Role::AlertDialog)
                        .aria_label(question.title.clone())
                        .track_focus(&self.dialog)
                        .tab_group()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .w(width)
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_5()
                        .rounded(px(12.))
                        .bg(t.shoal)
                        .border_1()
                        .border_color(t.contour)
                        .shadow_lg()
                        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(question.title.clone()))
                        .children(question.text.iter().map(|line| div().text_color(t.quiet).child(line.clone())))
                        .children(asked.field.clone().zip(question.typed.as_ref()).zip(list).map(
                            |((field, typed), list)| {
                                div().flex().flex_col().gap_3().child(list).child(to_type(&typed.word)).child(field)
                            },
                        ))
                        .when(question.is_irreversible && question.typed.is_none(), |this| {
                            this.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(tick_box(
                                        "understood",
                                        label,
                                        if understood { Tick::On } else { Tick::Off },
                                        cx,
                                        move |on, window, cx| toggle(&on, window, cx),
                                    ))
                                    .child(
                                        div()
                                            .id("understood-label")
                                            .cursor(CursorStyle::PointingHand)
                                            .on_click(flip)
                                            .child(label),
                                    ),
                            )
                        })
                        .child(div().flex().justify_end().gap_2().pt_2().child(cancel).child(confirm)),
                ),
        )
    }

    fn goes_row(&self, at: usize, cx: &App) -> AnyElement {
        let items = self.asked.as_ref().and_then(|a| a.question.typed.as_ref()).map(|t| &t.items);
        let Some([name, facts]) = items.and_then(|items| items.get(at)) else { return div().into_any_element() };
        div()
            .flex()
            .items_center()
            .gap_3()
            .h(ROW)
            .w_full()
            .px_3()
            .text_sm()
            .child(div().flex_1().min_w_0().truncate().child(name.clone()))
            .child(ui::tabular(div().flex_none().text_color(theme(cx).quiet).child(facts.clone())))
            .into_any_element()
    }

    /// Everything that goes, however many there are.
    fn goes(
        &self,
        count: usize,
        rows: UniformListScrollHandle,
        window: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let height = (ROW * count as f32 + px(2.)).min((ROW * 9.5).min(window * 0.3));
        let draw = cx.processor(|this, range: Range<usize>, _, cx| range.map(|at| this.goes_row(at, cx)).collect());
        div()
            .relative()
            .h(height)
            .rounded(px(6.))
            .border_1()
            .border_color(theme(cx).contour)
            .child(uniform_list("goes", count, draw).track_scroll(&rows).size_full())
            .child(scrollbar(rows))
    }

    /// What closing during a cleanup waits for.
    fn closing(&self, cx: &App) -> impl IntoElement {
        let t = theme(cx);
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.5))
            .occlude()
            .child(
                div()
                    .p_5()
                    .rounded(px(12.))
                    .bg(t.shoal)
                    .text_color(t.text)
                    .child("Finishing what's under way, then closing…"),
            )
    }
}

impl Focusable for Root {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Lets the model ask through `Root`, which owns the window.
pub fn relay_questions(root: &Entity<Root>, model: &Entity<Ballast>, window: &mut Window, cx: &mut App) {
    let root = root.downgrade();
    let handle = window.window_handle();
    model.update(cx, |model, _| {
        model.on_question = Some(Box::new(move |question, cx| {
            let root = root.clone();
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| root.update(cx, |root, cx| root.ask(question, window, cx)));
            });
        }));
    });
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let this = cx.entity().downgrade();
        let close = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.close(window, cx));
        };
        if let Some(refusal) = self.model.read(cx).refusal.clone() {
            let quit = Button::new("quit", "Quit").primary().on_click(cx.listener(|this, _, window, cx| {
                this.close(window, cx);
            }));
            let body = div()
                .track_focus(&self.focus)
                .on_action(cx.listener(|this, _: &Quit, window, cx| this.close(window, cx)))
                .size_full()
                .flex()
                .items_center()
                .bg(t.water)
                .text_color(t.text)
                .font_family(ui::TEXT)
                .text_size(px(14.))
                .line_height(px(20.))
                .child(ui::empty("lock", "Not this account's files", &refusal, Some(quit.into_any_element()), cx));
            return frame::frame(body.into_any_element(), close, window, cx);
        }
        let model = self.model.clone();
        let is_narrow = window.viewport_size().width < NARROW;
        let shown = page(self.current);
        let needs_scan = shown.needs_index && !model.read(cx).has_index;
        let content: AnyElement = if needs_scan {
            crate::pages::home::welcome(&model, window, cx).into_any_element()
        } else {
            let view = self.pages.entry(shown.id).or_insert_with(|| (shown.open)(model, window, cx));
            view.clone().into_any_element()
        };
        let title: SharedString = shown.title.into();
        let body = div()
            .id("ballast")
            .role(Role::Application)
            .aria_label("Ballast")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextFocus, window, cx| this.move_focus(true, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousFocus, window, cx| this.move_focus(false, window, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.answer(false, window, cx)))
            .on_action(cx.listener(|this, page: &OpenPage, window, cx| this.go(pages()[page.0].id, window, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.go(settings::PAGE.id, window, cx)))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.find(window, cx)))
            .on_action(cx.listener(|this, _: &ScanAgain, _, cx| {
                this.model.update(cx, |model, cx| model.scan(DiskId::Startup, cx))
            }))
            .on_action(cx.listener(|this, _: &Quit, window, cx| this.close(window, cx)))
            .relative()
            .size_full()
            .flex()
            .bg(t.water)
            .text_color(t.text)
            .font_family(ui::TEXT)
            .text_size(px(14.))
            .line_height(px(20.))
            .child(self.sidebar(is_narrow, window, cx))
            .child(
                div()
                    .id("page")
                    .role(Role::Main)
                    .aria_label(title)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .children(self.banner(cx))
                    .child(div().flex_1().min_h_0().child(content)),
            )
            .children(self.question(window, cx))
            .when(self.is_closing, |this| this.child(self.closing(cx)));
        frame::frame(body.into_any_element(), close, window, cx)
    }
}
