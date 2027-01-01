//! Other drives: each has an index of its own, made only when asked for.

use ballast_core::volumes::Disk;
use gpui::{
    AnyView, App, Context, Entity, FontWeight, IntoElement, ParentElement, Render, ScrollHandle, Styled, Window, div,
    prelude::*, px, relative,
};

use super::Page;
use crate::logic::drives as words;
use crate::logic::engine::{self, DiskId, Place};
use crate::logic::text;
use crate::state::{Ballast, Question};
use crate::ui::{self, Button, hairline, icon, quiet, surface, theme};

pub const PAGE: Page = Page {
    id: "drives",
    title: "Drives",
    icon: "hard-drive",
    group: "Storage",
    needs_index: false,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Drives::new(model, cx))),
};

struct Drives {
    model: Entity<Ballast>,
    scroll: ScrollHandle,
}

impl Drives {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        model.update(cx, Ballast::load_drives);
        Self { model, scroll: ScrollHandle::new() }
    }

    fn row(&self, disk: &Disk, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let is_busy = self.model.read(cx).job.is_some();
        let row = words::row(disk, false);
        let id = |what: &str| gpui::ElementId::Name(format!("{what}-{}", disk.id).into());
        let drive = DiskId::Drive(disk.id.clone());
        let (scanning, opening, name, drive_id) = (drive.clone(), drive, disk.name.clone(), disk.id.clone());
        let scan = Button::new(id("scan"), if row.is_scanned { "Scan Again" } else { "Scan" })
            .disabled(is_busy || !row.can_scan)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.model.update(cx, |model, cx| model.scan(scanning.clone(), cx));
            }));
        let explore = Button::new(id("explore"), "Explore").on_click(cx.listener(move |this, _, _, cx| {
            this.model.update(cx, |model, cx| model.explore(opening.clone(), Place::Top, cx));
        }));
        let (mounted, listed) = (disk.mounted.clone(), disk.id.clone());
        let clean = Button::new(id("clean"), "Clean…")
            .disabled(is_busy || !row.can_clean)
            .hint(row.clean_hint)
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = listed.clone();
                this.model.update(cx, |model, cx| {
                    model.look_through(words::LOOKING_THROUGH, mounted.clone(), cx, move || engine::on_drive(&id));
                });
            }));
        let forget = Button::new(id("forget"), "Forget…").disabled(is_busy).hint(words::FORGET_HINT).on_click(
            cx.listener(move |this, _, _, cx| {
                let id = drive_id.clone();
                let (title, text) = words::forget(&name);
                let question = Question {
                    title,
                    text: vec![text.into()],
                    confirm: "Forget".into(),
                    is_irreversible: false,
                    typed: None,
                    action: Box::new(move |model, cx| model.forget_drive(&id, cx)),
                };
                this.model.update(cx, |model, cx| model.show(question, cx));
            }),
        );
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_4()
            .py_3()
            .child(icon(row.icon, 20., t.quiet))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(disk.name.clone()))
                    .child(quiet(row.state, cx).truncate())
                    .child(quiet(row.space, cx).truncate())
                    .children(row.used.map(|used| {
                        div()
                            .mt_2()
                            .h(px(4.))
                            .max_w(px(320.))
                            .rounded_full()
                            .bg(t.depth[0])
                            .child(div().h_full().rounded_full().bg(t.depth[3]).w(relative(used)))
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(row.is_scanned, |this| this.child(forget).child(clean).child(explore))
                    .child(scan),
            )
    }

    fn unsupported(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let drives = self.model.read(cx).drives.as_ref()?;
        if drives.unsupported.is_empty() {
            return None;
        }
        let rows = drives.unsupported.iter().map(|volume| {
            div()
                .py_2()
                .child(div().font_weight(FontWeight::MEDIUM).truncate().child(volume.name.clone()))
                .child(quiet(format!("{} · {}", text::path(&volume.path), volume.reason), cx))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(ui::heading(words::UNSUPPORTED))
                .child(surface(cx).px_4().py_2().children(rows)),
        )
    }
}

impl Render for Drives {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drives = self.model.read(cx).drives.clone();
        let look = Button::new("look", "Look Again")
            .icon("refresh-cw")
            .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::load_drives)));
        let list = match &drives {
            None => surface(cx).p_4().child(quiet(words::not_yet(true), cx)),
            Some(drives) if drives.disks.is_empty() => {
                surface(cx).child(ui::empty("hard-drive", words::NOTHING, words::NOTHING_NOTE, None, cx))
            }
            Some(drives) => {
                let mut list = surface(cx).px_4();
                for (i, disk) in drives.disks.iter().enumerate() {
                    if i > 0 {
                        list = list.child(hairline(cx));
                    }
                    list = list.child(self.row(disk, cx));
                }
                list
            }
        };
        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_4()
                    .child(div().flex_1().min_w_0().child(ui::heading(words::TITLE)).child(quiet(words::NOTE, cx)))
                    .child(look),
            )
            .child(list)
            .children(self.unsupported(cx));
        ui::page("drives", &self.scroll, content)
    }
}
