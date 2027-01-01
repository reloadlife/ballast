//! Which folders grew, from the sizes each scan wrote down.

use ballast_core::format;
use ballast_core::growth::{Period, Summary, name};
use gpui::{
    AnyView, App, Context, CursorStyle, Entity, FontWeight, IntoElement, ListAlignment, ListState, ParentElement,
    Render, Role, Styled, Task, Window, div, list, prelude::*, px,
};

use super::Page;
use crate::logic::engine::{DiskId, Place};
use crate::logic::{growth as words, text, tools};
use crate::state::{Ballast, Event, read};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, icon, quiet, surface, tabular, theme};

pub const PAGE: Page = Page {
    id: "growth",
    title: "What Grew",
    icon: "trending-up",
    group: "Storage",
    needs_index: true,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Growth::new(model, cx))),
};

struct Growth {
    model: Entity<Ballast>,
    period: Option<Period>,
    /// None until it's read.
    summary: Option<Summary>,
    error: Option<String>,
    rows: ListState,
    reading: Option<Task<()>>,
}

impl Growth {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&model, |this, _, event, cx| {
            if matches!(event, Event::IndexChanged) {
                this.read(cx);
            }
        })
        .detach();
        let rows = ListState::new(0, ListAlignment::Top, px(300.));
        let mut this = Self { model, period: None, summary: None, error: None, rows, reading: None };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let period = self.period;
        self.reading = Some(read(
            cx,
            move || tools::growth(period),
            |this, result, cx| {
                match result {
                    Ok(summary) => {
                        let summary = summary.unwrap_or_default();
                        this.rows.reset(summary.report.as_ref().map_or(0, |r| r.grew.len()));
                        (this.summary, this.error) = (Some(summary), None);
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            },
        ));
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = theme(cx);
        let report = self.summary.as_ref().and_then(|s| s.report.as_ref());
        let Some(row) = report.and_then(|r| r.grew.get(at)) else { return div().into_any_element() };
        let is_last = report.is_some_and(|r| at + 1 == r.grew.len());
        let path = row.path.clone();
        let line = div()
            .id(gpui::ElementId::Name(row.path.clone().into()))
            .role(Role::Button)
            .aria_label(format!("{} grew by {}", row.path, format::bytes(row.bytes)))
            .flex()
            .items_center()
            .gap_4()
            .py_2()
            .px_2()
            .rounded(px(6.))
            .border_2()
            .border_color(gpui::transparent_black())
            .tab_index(0)
            .cursor(CursorStyle::PointingHand)
            .hover(move |style| style.bg(t.contour))
            .on_click(cx.listener(move |this, _, _, cx| {
                let place = Place::Path(path.clone());
                this.model.update(cx, |model, cx| model.explore(DiskId::Startup, place, cx));
            }));
        let line = ui::focus_ring(line, cx)
            .child(icon("folder", 18., t.depth[3]))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(name(&row.path)))
                    .child(quiet(text::path(&row.path), cx).truncate())
                    .children(words::besides(row).map(|note| quiet(note, cx))),
            )
            .child(
                div()
                    .flex_none()
                    .text_right()
                    .child(tabular(div().font_weight(FontWeight::MEDIUM).child(words::figure(row))))
                    .children(words::now(row).map(|now| tabular(quiet(now, cx)))),
            );
        ui::in_column(
            div()
                .px_2()
                .bg(t.shoal)
                .when(at == 0, |this| this.rounded_t(px(8.)).pt_1())
                .when(is_last, |this| this.rounded_b(px(8.)).pb_1())
                .when(at > 0, |this| this.child(ui::hairline(cx)))
                .child(line),
        )
        .into_any_element()
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let summary = self.summary.clone().unwrap_or_default();
        let periods = summary.periods.iter().map(|period| {
            let period = *period;
            Button::new(period.title(), period.title()).chosen(summary.period == Some(period)).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.period = Some(period);
                    this.read(cx);
                },
            ))
        });
        let periods: Vec<Button> = periods.collect();
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap_3()
            .child(
                div().flex_1().min_w(px(220.)).child(ui::heading(words::TITLE)).child(quiet(words::note(&summary), cx)),
            )
            .child(div().flex().flex_wrap().gap_1().children(periods))
    }

    fn nothing(&self, cx: &App) -> impl IntoElement + use<> {
        let Some(summary) = &self.summary else {
            let text = self.error.clone().unwrap_or_else(|| words::READING.into());
            return surface(cx).p_4().child(quiet(text, cx));
        };
        let (icon, title, text) = words::nothing(summary);
        surface(cx).child(ui::empty(icon, title, &text, None, cx))
    }
}

impl Render for Growth {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_rows = self.rows.item_count() > 0;
        let entity = cx.entity();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::in_column(self.head(cx)).py_6().pb_3())
            .when(!has_rows, |this| this.child(ui::in_column(self.nothing(cx))))
            .when(has_rows, |this| {
                this.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            list(self.rows.clone(), move |at, _, cx| entity.update(cx, |this, cx| this.row(at, cx)))
                                .size_full(),
                        )
                        .child(scrollbar(self.rows.clone())),
                )
            })
    }
}
