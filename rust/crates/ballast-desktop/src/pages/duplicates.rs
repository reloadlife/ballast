//! Large files with the same contents: pick which copy stays.

use std::collections::HashSet;
use std::sync::Arc;

use ballast_core::duplicates::{Copy, Group, Report};
use ballast_core::sync::CancelFlag;
use ballast_core::{format, paths};
use gpui::{
    AnyElement, AnyView, ClickEvent, Context, Entity, FontWeight, IntoElement, ListAlignment, ListState, ParentElement,
    Render, ScrollHandle, Styled, Window, div, list, prelude::*, px,
};

use super::Page;
use crate::logic::cleanup::Tick;
use crate::logic::duplicates::{self, Choices, cant_keep};
use crate::logic::text::{self, TRASH, plural};
use crate::logic::tools;
use crate::state::{Ballast, Progress, Question, Work};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, hairline, icon, quiet, surface, tabular, theme, tick_box};

pub const PAGE: Page = Page {
    id: "duplicates",
    title: "Duplicates",
    icon: "copy-check",
    group: "Storage",
    needs_index: true,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Duplicates::new(model, cx))),
};

const TITLE: &str = "Comparing large files";

struct Duplicates {
    model: Entity<Ballast>,
    report: Option<Arc<Report>>,
    choices: Choices,
    rows: ListState,
    scroll: ScrollHandle,
    /// The cleanup whose copies are off the list already.
    seen: Option<String>,
}

impl Duplicates {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |this, _, cx| {
            this.follow(cx);
            cx.notify();
        })
        .detach();
        Self {
            model,
            report: None,
            choices: Choices::default(),
            rows: ListState::new(0, ListAlignment::Top, px(400.)),
            scroll: ScrollHandle::new(),
            seen: None,
        }
    }

    fn take(&mut self, report: Report) {
        self.rows.reset(report.groups.len());
        self.choices = Choices::default();
        self.report = Some(Arc::new(report));
    }

    /// Takes copies that a cleanup removed off the list.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(report) = &self.report else { return };
        let Some(cleaned) = &self.model.read(cx).report else { return };
        if cleaned.record.is_none() || cleaned.record == self.seen {
            return;
        }
        self.seen = cleaned.record.clone();
        let gone: HashSet<&str> =
            cleaned.outcomes.iter().filter(|o| o.succeeded()).map(|o| o.item.path.as_str()).collect();
        if report.groups.iter().flat_map(|g| &g.copies).any(|c| gone.contains(c.path.as_str())) {
            let rest = duplicates::without(report, &gone);
            self.take(rest);
        }
    }

    fn compare(&mut self, cx: &mut Context<Self>) {
        let cancel = CancelFlag::new();
        let this = cx.weak_entity();
        self.model.update(cx, |model, cx| {
            model.begin(
                Work::Read,
                TITLE,
                Some(cancel.clone()),
                cx,
                move |report| {
                    tools::find_duplicates(&cancel, |at| {
                        let (detail, fraction) = duplicates::progress(at);
                        report(Progress { title: TITLE.into(), detail, fraction });
                    })
                },
                move |model, result, cx| match result {
                    Ok(report) => {
                        let _ = this.update(cx, |this, cx| {
                            this.take(report);
                            cx.notify();
                        });
                    }
                    Err(error) => model.fail(Some(error)),
                },
            );
        });
    }

    /// Looks the picked copies up as things are now, then asks.
    fn ask(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self.report.clone() else { return };
        let planned = self.choices.plan(&report.groups);
        self.model.update(cx, |model, cx| {
            let judged = planned.clone();
            model.begin(
                Work::Read,
                "Checking the copies",
                None,
                cx,
                move |_| tools::judge_copies(&judged),
                move |model, result, cx| match result {
                    Ok(items) => {
                        let planned: Vec<_> = planned.into_iter().zip(items).collect();
                        let all: Vec<_> = planned.iter().flat_map(|(_, items)| items.clone()).collect();
                        let bytes = planned.iter().flat_map(|(p, _)| &p.remove).map(|(_, bytes)| bytes).sum();
                        let question = Question {
                            title: format!("Move {} to the {TRASH}?", plural(all.len(), "copy")),
                            text: vec![
                                "One copy of each stays. Ballast checks that it's still the same right before another goes."
                                    .into(),
                                format!(
                                    "Emptying the {TRASH} then frees {}. Until then, Put Back returns them.",
                                    format::bytes(bytes)
                                ),
                            ],
                            confirm: format!("Move to {TRASH}"),
                            is_irreversible: false,
                            action: Box::new(move |model, cx| {
                                model.remove(all, cx, move |cancel, done| {
                                    tools::remove_duplicates(&report, &planned, cancel, done)
                                });
                            }),
                        };
                        model.show(question, cx);
                    }
                    Err(error) => model.fail(Some(error)),
                },
            );
        });
    }

    fn row(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(report) = self.report.clone() else { return div().into_any_element() };
        let Some(group) = report.groups.get(at) else { return div().into_any_element() };
        let gain = match self.choices.kept(at, group) {
            Some(kept) => format!("{} to gain", format::bytes(group.reclaimable(kept))),
            // All of them are where a cleanup may take them.
            None => "Pick the one that stays".into(),
        };
        let title = format!("{} of {}", plural(group.copies.len(), "copy"), format::bytes(group.size));
        let name = paths::name(&group.copies[0].path).to_owned();
        let mut card = surface(cx).px_3().py_2().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_1()
                .pb_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::MEDIUM).truncate().child(name))
                        .child(quiet(title, cx)),
                )
                .child(tabular(quiet(gain, cx)).flex_none()),
        );
        for copy in &group.copies {
            card = card.child(hairline(cx)).child(self.copy(at, group, copy, cx));
        }
        ui::in_column(card).pb_3().into_any_element()
    }

    fn copy(&self, at: usize, group: &Group, copy: &Copy, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let is_kept = self.choices.kept(at, group) == Some(copy.path.as_str());
        let (can_go, goes) = (self.choices.can_go(at, group, copy), self.choices.goes(at, &copy.path));
        let blocked = cant_keep(group, copy);
        let id = |what: &str| gpui::ElementId::Name(format!("{what}:{}", copy.path).into());
        let entity = cx.entity();
        let path = copy.path.clone();
        let mark = if can_go {
            tick_box(
                id("remove"),
                format!("Remove {}", copy.path),
                if goes { Tick::On } else { Tick::Off },
                cx,
                move |on, _, cx| {
                    entity.update(cx, |this, cx| {
                        if let Some(group) = this.report.clone().as_ref().and_then(|r| r.groups.get(at)) {
                            this.choices.set(at, group, &path, on);
                        }
                        cx.notify();
                    })
                },
            )
            .into_any_element()
        } else {
            div().w(px(28.)).flex_none().into_any_element()
        };
        let path = copy.path.clone();
        let keep = cx.listener(move |this, _: &ClickEvent, _, cx| {
            if let Some(group) = this.report.clone().as_ref().and_then(|r| r.groups.get(at)) {
                this.choices.keep(at, group, &path);
            }
            cx.notify();
        });
        // The set is named after its first copy.
        let has_same_name = paths::name(&copy.path) == paths::name(&group.copies[0].path);
        let place = if has_same_name { paths::parent(&copy.path).unwrap_or("/") } else { &copy.path };
        let changed = format!("changed {}", text::changed(copy.modified));
        let note = blocked.map_or(changed, str::to_owned);
        div()
            .flex()
            .items_center()
            .gap_2()
            .py_1()
            .child(mark)
            .child(div().flex_1().min_w_0().child(div().truncate().child(text::path(place))).child(quiet(note, cx)))
            .child(if is_kept {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon("check", 15., t.depth[4]))
                    .child("Stays")
                    .into_any_element()
            } else {
                Button::new(id("keep"), "Keep This One")
                    .link()
                    .disabled(blocked.is_some())
                    .on_click(keep)
                    .into_any_element()
            })
    }

    fn intro(&self, cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let job = model.job.as_ref().filter(|j| j.title == TITLE);
        let working = job.map(|j| (j.detail.clone(), j.fraction, j.is_stopping()));
        let is_busy = model.job.is_some();
        let body = match working {
            Some((detail, fraction, is_stopping)) => surface(cx).p_4().gap_3().child(ui::heading(TITLE)).child(
                ui::progress(fraction, cx),
            ).child(tabular(quiet(detail, cx))).child(
                div().flex().child(
                    Button::new("stop-comparing", if is_stopping { "Stopping…" } else { "Stop" })
                        .disabled(is_stopping)
                        .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::stop))),
                ),
            ),
            None => surface(cx).child(ui::empty(
                "copy-check",
                "Find files you have twice",
                "Ballast compares the large files from the last scan. It reads as little as it can, one file at a time, and changes nothing.",
                Some(
                    Button::new("compare", "Compare Large Files")
                        .primary()
                        .disabled(is_busy)
                        .on_click(cx.listener(|this, _, _, cx| this.compare(cx)))
                        .into_any_element(),
                ),
                cx,
            )),
        };
        ui::page("duplicates-intro", &self.scroll, body).into_any_element()
    }

    fn head(&self, report: &Report, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_busy = self.model.read(cx).job.is_some();
        let sets = plural(report.groups.len(), "set");
        let notes = report.notes().join(" ");
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w(px(260.))
                    .child(ui::heading(format!("{sets} of copies, {} to gain", format::bytes(report.reclaimable()))))
                    .child(quiet(format!("Among {}. {notes}", plural(report.checked, "large file")), cx)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("pick-all", "Tick All Other Copies")
                            .hint("Ticks every copy but the one that stays")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(report) = this.report.clone() {
                                    this.choices.pick_all(&report.groups);
                                }
                                cx.notify();
                            })),
                    )
                    .child(Button::new("untick-copies", "Untick All").on_click(cx.listener(|this, _, _, cx| {
                        this.choices.clear();
                        cx.notify();
                    })))
                    .child(
                        Button::new("compare-again", "Compare Again")
                            .icon_only("refresh-cw")
                            .disabled(is_busy)
                            .on_click(cx.listener(|this, _, _, cx| this.compare(cx))),
                    ),
            )
    }

    fn footer(&self, report: &Report, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let model = self.model.read(cx);
        let is_busy = model.job.is_some() || model.settings_error.is_some();
        let plan = self.choices.plan(&report.groups);
        let copies: Vec<_> = plan.iter().flat_map(|p| &p.remove).collect();
        let bytes = copies.iter().map(|(_, bytes)| bytes).sum();
        let text = if copies.is_empty() {
            "Nothing ticked".to_owned()
        } else {
            format!("{}, {}", plural(copies.len(), "copy"), format::bytes(bytes))
        };
        let go = Button::new("remove-copies", format!("Move to {TRASH}…"))
            .primary()
            .disabled(copies.is_empty() || is_busy)
            .on_click(cx.listener(|this, _, _, cx| this.ask(cx)));
        ui::in_column(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(tabular(div().flex_1().text_lg().font_weight(FontWeight::SEMIBOLD).child(text)))
                .child(go),
        )
        .py_3()
        .border_t_1()
        .border_color(theme(cx).contour)
    }
}

impl Render for Duplicates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_comparing = self.model.read(cx).job.as_ref().is_some_and(|j| j.title == TITLE);
        let Some(report) = self.report.clone().filter(|_| !is_comparing) else { return self.intro(cx) };
        if report.groups.is_empty() {
            let notes = report.notes().join(" ");
            let text = format!("Compared {}. {notes}", plural(report.checked, "large file"));
            let again = Button::new("compare-again", "Compare Again")
                .on_click(cx.listener(|this, _, _, cx| this.compare(cx)))
                .into_any_element();
            let nothing = surface(cx).child(ui::empty("circle-check", "No copies left over", &text, Some(again), cx));
            return ui::page("no-duplicates", &self.scroll, nothing).into_any_element();
        }
        let entity = cx.entity();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::in_column(self.head(&report, cx)).pt_6().pb_3())
            .child(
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
            .child(self.footer(&report, cx))
            .into_any_element()
    }
}
