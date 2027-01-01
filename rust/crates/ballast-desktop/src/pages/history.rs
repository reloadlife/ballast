//! The last cleanups, newest first, and Put Back while their items are
//! still in the Trash.

use std::collections::HashSet;

use gpui::{
    AnyView, Context, Entity, FontWeight, IntoElement, ParentElement, Render, ScrollHandle, Styled, Window, div,
    prelude::*, px,
};

use super::Page;
use crate::logic::engine::{self, Past};
use crate::logic::history as words;
use crate::logic::report::{back, restored};
use crate::state::{Ballast, Event};
use crate::ui::{self, Button, hairline, icon, quiet, surface, tabular, theme};

pub const PAGE: Page = Page {
    id: "history",
    title: "History",
    icon: "history",
    group: "Storage",
    needs_index: false,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| History::new(model, cx))),
};

struct History {
    model: Entity<Ballast>,
    /// None until the log and the Trash have been read.
    past: Option<Vec<Past>>,
    open: HashSet<String>,
    scroll: ScrollHandle,
}

impl History {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        // Any run that ended may have changed what's in the Trash.
        cx.subscribe(&model, |this, _, event, cx| {
            if matches!(event, Event::Idle | Event::Go("history")) {
                this.read(cx);
            }
        })
        .detach();
        let mut this = Self { model, past: None, open: HashSet::new(), scroll: ScrollHandle::new() };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_executor().spawn(async { engine::history() });
        cx.spawn(async move |this, cx| {
            let past = work.await;
            let _ = this.update(cx, |this, cx| {
                this.past = Some(past);
                cx.notify();
            });
        })
        .detach();
    }

    fn row(&self, past: &Past, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let model = self.model.read(cx);
        let (record, is_busy) = (&past.record, model.job.is_some());
        let put_back = model.returned.of(&record.id).filter(|p| !p.problems.is_empty()).cloned();
        let row = words::row(past);
        let is_open = self.open.contains(&record.id);
        let id = |what: &str| gpui::ElementId::Name(format!("{what}-{}", record.id).into());
        let (toggled, returned) = (record.id.clone(), record.id.clone());
        let toggle = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            if !this.open.remove(&toggled) {
                this.open.insert(toggled.clone());
            }
            cx.notify();
        });
        let (items, left_out) = words::items(record);
        let items = items.map(|(name, size)| {
            div()
                .flex()
                .gap_3()
                .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
                .child(tabular(quiet(size, cx).flex_none()))
        });
        let items: Vec<_> = if is_open { items.collect() } else { Vec::new() };
        let left_out = left_out.filter(|_| is_open).map(|more| quiet(more, cx));
        let more = record.items.len() > 1;
        div()
            .flex()
            .gap_4()
            .py_3()
            .child(icon(row.icon, 19., t.depth[3]))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(row.title))
                    .child(
                        div()
                            .text_sm()
                            .text_color(t.quiet)
                            .flex()
                            .gap_1()
                            .child(div().min_w_0().truncate().child(row.names))
                            .children(row.more.map(|more| div().flex_none().child(more))),
                    )
                    .child(quiet(row.state, cx))
                    .when(more, |this| {
                        this.child(
                            div().flex().child(
                                Button::new(id("items"), if is_open { "Hide Items" } else { "Show Items" })
                                    .link()
                                    .on_click(toggle),
                            ),
                        )
                    })
                    .when(is_open, |this| {
                        this.child(div().flex().flex_col().gap_1().pt_1().children(items).children(left_out))
                    })
                    .children(put_back.map(|p| {
                        div()
                            .pt_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(restored(&p)))
                            .children(p.problems.iter().map(|problem| quiet(problem.clone(), cx)))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_end()
                    .gap_2()
                    .child(tabular(div().font_weight(FontWeight::MEDIUM).child(row.size)))
                    .when(past.pending > 0, |this| {
                        this.child(
                            Button::new(id("put-back"), "Put Back")
                                .icon("undo-2")
                                .disabled(is_busy)
                                .hint(format!("Moves {}", back(past.pending)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.model.update(cx, |model, cx| model.put_back(returned.clone(), cx));
                                })),
                        )
                    }),
            )
    }
}

impl Render for History {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let past = self.past.clone();
        let list = match &past {
            None => surface(cx).p_4().child(quiet("Reading the history…", cx)),
            Some(past) if past.is_empty() => {
                surface(cx).child(ui::empty("history", words::NOTHING, &words::nothing_note(), None, cx))
            }
            Some(past) => {
                let mut list = surface(cx).px_4();
                for (i, past) in past.iter().enumerate() {
                    if i > 0 {
                        list = list.child(hairline(cx));
                    }
                    list = list.child(self.row(past, cx));
                }
                list
            }
        };
        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().child(ui::heading(words::TITLE)).child(quiet(words::note(), cx)))
            .child(list)
            .child(quiet(words::LIMITS, cx));
        ui::page("history", &self.scroll, content)
    }
}
