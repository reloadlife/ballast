//! The last cleanups, newest first, and Put Back while their items are
//! still in the Trash.

use std::collections::HashSet;

use ballast_core::history::CleanupRecord;
use ballast_core::{dates, format};
use gpui::{
    AnyView, Context, Entity, FontWeight, IntoElement, ParentElement, Render, ScrollHandle, Styled, Window, div,
    prelude::*, px,
};

use super::Page;
use crate::logic::engine::{self, Past};
use crate::logic::report::restored;
use crate::logic::text::{TRASH, plural};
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
        let put_back = model.put_back.as_ref().filter(|p| p.id == record.id && !p.problems.is_empty()).cloned();
        let is_open = self.open.contains(&record.id);
        let id = |what: &str| gpui::ElementId::Name(format!("{what}-{}", record.id).into());
        let (toggled, returned) = (record.id.clone(), record.id.clone());
        let toggle = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            if !this.open.remove(&toggled) {
                this.open.insert(toggled.clone());
            }
            cx.notify();
        });
        let mark = match () {
            () if record.auto => "sparkles",
            () if record.agent => "terminal",
            () if past.trashed > 0 => "trash-2",
            () => "flame",
        };
        let items = record.items.iter().take(200).map(|item| {
            div()
                .flex()
                .gap_3()
                .child(div().flex_1().min_w_0().truncate().text_sm().child(item.name.clone()))
                .child(tabular(quiet(format::bytes(item.bytes), cx).flex_none()))
        });
        let items: Vec<_> = if is_open { items.collect() } else { Vec::new() };
        let more = record.items.len() > 1;
        div()
            .flex()
            .gap_4()
            .py_3()
            .child(icon(mark, 19., t.depth[3]))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(title(record)))
                    .child(quiet(names(record), cx).truncate())
                    .child(quiet(state(past), cx))
                    .when(more, |this| {
                        this.child(
                            div().flex().child(
                                Button::new(id("items"), if is_open { "Hide Items" } else { "Show Items" })
                                    .link()
                                    .on_click(toggle),
                            ),
                        )
                    })
                    .when(is_open, |this| this.child(div().flex().flex_col().gap_1().pt_1().children(items)))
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
                    .child(tabular(div().font_weight(FontWeight::MEDIUM).child(format::bytes(record.bytes()))))
                    .when(past.pending > 0, |this| {
                        this.child(
                            Button::new(id("put-back"), "Put Back")
                                .icon("undo-2")
                                .disabled(is_busy)
                                .hint(format!("Moves {} back where they were", plural(past.pending, "item")))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.model.update(cx, |model, cx| model.put_back(returned.clone(), cx));
                                })),
                        )
                    }),
            )
    }
}

fn title(record: &CleanupRecord) -> String {
    let who = match () {
        () if record.auto => "Auto-clean: ",
        () if record.agent => "Command line or agent: ",
        () => "",
    };
    format!("{who}{} · {}", plural(record.items.len(), "item"), dates::ago(record.unix_date()))
}

/// The first few, so a cleanup can be recognized.
fn names(record: &CleanupRecord) -> String {
    let names: Vec<&str> = record.items.iter().map(|i| i.name.as_str()).collect();
    match names.len() {
        0..=3 => names.join(", "),
        n => format!("{} and {} more", names[..3].join(", "), n - 3),
    }
}

fn state(past: &Past) -> String {
    match (past.trashed, past.pending) {
        (0, _) if past.record.permanent => "Deleted permanently".into(),
        (0, _) => "Cleaned by its own tool, or emptied".into(),
        (all, left) if all == left => format!("In the {TRASH}"),
        (all, left) if left > 0 => format!("{left} of {all} still in the {TRASH}"),
        _ if past.record.was_put_back() => "Put back".into(),
        _ => format!("No longer in the {TRASH}"),
    }
}

impl Render for History {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let past = self.past.clone();
        let list = match &past {
            None => surface(cx).p_4().child(quiet("Reading the history…", cx)),
            Some(past) if past.is_empty() => surface(cx).child(ui::empty(
                "history",
                "No cleanups yet",
                &format!("Each cleanup is listed here, with a way to put things back while they're in the {TRASH}."),
                None,
                cx,
            )),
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
            .child(div().child(ui::heading("Cleanup history")).child(quiet(
                format!("Put Back returns what a cleanup moved to the {TRASH}, for as long as it's still there."),
                cx,
            )))
            .child(list)
            .child(quiet(
                "The last 20 cleanups are kept. What was deleted permanently, or cleaned by a tool's own command, can't be put back.",
                cx,
            ));
        ui::page("history", &self.scroll, content)
    }
}
