//! What's outside the home folder and the apps, and deleted files that
//! still take space because a program has them open.

use ballast_core::format;
use ballast_core::system_data::{Part, Report};
use gpui::{
    AnyView, App, Context, Entity, FontWeight, IntoElement, ParentElement, Render, ScrollHandle, Styled, Task, Window,
    div, prelude::*, px,
};

use super::Page;
use crate::logic::engine::{CAN_SCAN_AS_ADMIN, DiskId, Place};
use crate::logic::text::{self, plural};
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

    fn part(&self, part: &Part, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let path = part.path.clone();
        let button = path.clone().map(|path| {
            Button::new(gpui::ElementId::Name(format!("explore:{path}").into()), "Show in Explorer")
                .icon_only("folder-tree")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let place = Place::Path(path.clone());
                    this.model.update(cx, |model, cx| model.explore(DiskId::Startup, place, cx));
                }))
        });
        let mark = if path.is_some() { "folder" } else { "info" };
        row(
            icon(mark, 18., t.depth[3]),
            &part.name,
            [path.map(|p| text::path(&p)), Some(part.detail.clone())],
            part.bytes,
            cx,
        )
        .child(div().flex_none().w(px(30.)).children(button))
    }

    fn open_files(&self, report: &Report, cx: &App) -> impl IntoElement + use<> {
        let t = theme(cx);
        let mut list = surface(cx).px_4();
        for (i, holder) in report.open_deleted.iter().enumerate() {
            let files = format!("{}, process {}", plural(holder.files, "file"), holder.pid);
            let row = row(icon("file", 18., t.depth[3]), &holder.name, [Some(files), None], holder.bytes, cx);
            list = list.when(i > 0, |this| this.child(hairline(cx))).child(row);
        }
        if report.open_deleted.is_empty() {
            list = list.py_3().child(quiet("No program of yours holds much space in deleted files.", cx));
        }
        section(
            "Deleted, but still open",
            "Their space comes back once these programs quit. Other accounts' programs can't be looked into.",
            list,
            cx,
        )
    }
}

fn row(mark: gpui::Svg, name: &str, lines: [Option<String>; 2], bytes: i64, cx: &App) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap_3()
        .py_3()
        .child(div().pt(px(1.)).child(mark))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(name.to_owned()))
                .children(lines.into_iter().flatten().map(|line| quiet(line, cx))),
        )
        .child(tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(format::bytes(bytes))))
}

impl Render for SystemData {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let locked = model.loaded.as_ref().map_or(0, |l| l.locked);
        let is_busy = model.job.is_some();
        let report = self.report.clone();
        let total = report.as_ref().and_then(|r| r.as_ref().ok()).map(|r| format::bytes(r.total));
        let title = total.map_or("System Data".to_owned(), |total| format!("System Data, {total}"));
        let measure = Button::new("measure-locked", "Measure Locked Folders…")
            .disabled(is_busy)
            .hint("The system asks for an administrator's password. Ballast only reads them")
            .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::scan_locked)));
        let head = div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap_3()
            .child(div().flex_1().min_w(px(240.)).child(ui::heading(title)).child(quiet(
                "Everything outside your home folder and the apps. Ballast doesn't clean it: each part says what does.",
                cx,
            )))
            .when(CAN_SCAN_AS_ADMIN && locked > 0, |this| this.child(measure))
            .child(
                Button::new("look-again", "Look Again")
                    .icon_only("refresh-cw")
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
            );
        let content = div().flex().flex_col().gap_6().child(head);
        let content = match report {
            None => content.child(surface(cx).p_4().child(quiet(
                if cfg!(windows) { "Adding it up. Windows can take a quarter of a minute." } else { "Adding it up…" },
                cx,
            ))),
            Some(Err(error)) => content.child(surface(cx).p_4().child(quiet(error, cx))),
            Some(Ok(report)) => {
                let mut list = surface(cx).px_4();
                for (i, part) in report.folders.iter().chain(&report.volumes).enumerate() {
                    let row = self.part(part, cx);
                    list = list.when(i > 0, |this| this.child(hairline(cx))).child(row);
                }
                // Windows doesn't let a file go while a program has it open.
                let open = (!cfg!(windows)).then(|| self.open_files(&report, cx));
                content.child(list).children(open)
            }
        };
        ui::page("system-data", &self.scroll, content)
    }
}
