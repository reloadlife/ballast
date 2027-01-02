//! What's outside the home folder and the apps, and deleted files that
//! still take space because a program has them open.

use ballast_core::system_data::Report;
use gpui::{
    AnyView, App, Context, Entity, FontWeight, IntoElement, ParentElement, Render, ScrollHandle, Styled, Task, Window,
    div, prelude::*, px,
};

use super::Page;
use crate::logic::engine::{DiskId, Place};
use crate::logic::system_data::{self as words, Row};
use crate::logic::tools;
use crate::state::{Ballast, Event, read};
use crate::ui::{self, Button, hairline, icon, quiet, section, surface, tabular, theme};

pub const PAGE: Page = Page {
    id: "system-data",
    title: "System Data",
    icon: "layers",
    group: "Storage",
    needs_index: true,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| SystemData::new(model, cx))),
};

struct SystemData {
    model: Entity<Ballast>,
    /// None until it's read.
    report: Option<Result<Report, String>>,
    reading: Option<Task<()>>,
    scroll: ScrollHandle,
}

impl SystemData {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&model, |this, _, event, cx| {
            if matches!(event, Event::IndexChanged) {
                this.read(cx);
            }
        })
        .detach();
        let mut this = Self { model, report: None, reading: None, scroll: ScrollHandle::new() };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(read(cx, tools::system_data, |this, report, cx| {
            this.report = Some(report.map_err(|e| e.to_string()));
            cx.notify();
        }));
    }

    fn part(&self, part: Row, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = part.path.clone().map(|path| {
            Button::new(gpui::ElementId::Name(format!("explore:{path}").into()), "Show in Explorer")
                .icon_only("folder-tree")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let place = Place::Path(path.clone());
                    this.model.update(cx, |model, cx| model.explore(DiskId::Startup, place, cx));
                }))
        });
        row(part, cx).child(div().flex_none().w(px(30.)).children(button))
    }
}

fn open_files(files: Vec<Row>, cx: &App) -> impl IntoElement + use<> {
    let mut list = surface(cx).px_4();
    if files.is_empty() {
        list = list.py_3().child(quiet(words::NONE_OPEN, cx));
    }
    for (i, holder) in files.into_iter().enumerate() {
        list = list.when(i > 0, |this| this.child(hairline(cx))).child(row(holder, cx));
    }
    section(words::OPEN, words::OPEN_NOTE, list, cx)
}

fn row(row: Row, cx: &App) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap_3()
        .py_3()
        .child(div().pt(px(1.)).child(icon(row.icon, 18., theme(cx).depth[3])))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(row.name))
                .children(row.lines.into_iter().map(|line| quiet(line, cx))),
        )
        .child(tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(row.size)))
}

impl Render for SystemData {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let locked = model.loaded.as_ref().map_or(0, |l| l.locked);
        let is_busy = model.job.is_some();
        let report = self.report.clone();
        let title = words::title(report.as_ref().and_then(|r| r.as_ref().ok()));
        let measure = Button::new("measure-locked", words::MEASURE)
            .disabled(is_busy)
            .hint(words::MEASURE_HINT)
            .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::scan_locked)));
        let head = div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap_3()
            .child(div().flex_1().min_w(px(240.)).child(ui::heading(title)).child(quiet(words::NOTE, cx)))
            .when(words::can_measure(locked), |this| this.child(measure))
            .child(
                Button::new("look-again", "Look Again")
                    .icon_only("refresh-cw")
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
            );
        let content = div().flex().flex_col().gap_6().child(head);
        let content = match report {
            None => content.child(surface(cx).p_4().child(quiet(words::READING, cx))),
            Some(Err(error)) => content.child(surface(cx).p_4().child(quiet(error, cx))),
            Some(Ok(report)) => {
                let mut list = surface(cx).px_4();
                for (i, part) in words::parts(&report).into_iter().enumerate() {
                    let row = self.part(part, cx);
                    list = list.when(i > 0, |this| this.child(hairline(cx))).child(row);
                }
                let open = words::open_files(&report).map(|files| open_files(files, cx));
                content.child(list).children(open)
            }
        };
        ui::page("system-data", &self.scroll, content)
    }
}
