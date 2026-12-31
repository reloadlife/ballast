//! Other drives: each has an index of its own, made only when asked for.

use ballast_core::volumes::Disk;
use ballast_core::{dates, format};
use gpui::{
    AnyView, App, Context, Entity, FontWeight, IntoElement, ParentElement, Render, ScrollHandle, Styled, Window, div,
    prelude::*, px, relative,
};

use super::Page;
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
        let (is_connected, is_scanned) = (disk.mounted.is_some(), disk.scanned_at.is_some());
        let state = if is_connected { "connected" } else { "not connected" };
        let scanned = disk.scanned_at.map_or("not scanned".to_owned(), |at| format!("scanned {}", dates::ago(at)));
        let space = match disk.free {
            Some(free) => format!("{} free of {}", format::bytes(free), format::bytes(disk.total)),
            None => format::bytes(disk.total),
        };
        let used = disk.free.filter(|_| disk.total > 0).map(|free| 1. - free as f32 / disk.total as f32);
        let id = |what: &str| gpui::ElementId::Name(format!("{what}-{}", disk.id).into());
        let drive = DiskId::Drive(disk.id.clone());
        let (scanning, opening, name, drive_id) = (drive.clone(), drive, disk.name.clone(), disk.id.clone());
        let scan = Button::new(id("scan"), if is_scanned { "Scan Again" } else { "Scan" })
            .disabled(is_busy || !is_connected)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.model.update(cx, |model, cx| model.scan(scanning.clone(), cx));
            }));
        let explore = Button::new(id("explore"), "Explore").on_click(cx.listener(move |this, _, _, cx| {
            this.model.update(cx, |model, cx| model.explore(opening.clone(), Place::Top, cx));
        }));
        let (mounted, listed) = (disk.mounted.clone(), disk.id.clone());
        let clean = Button::new(id("clean"), "Clean…")
            .disabled(is_busy || !is_connected || disk.is_read_only)
            .hint("Lists its build folders in Clean Up, with nothing ticked")
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = listed.clone();
                this.model.update(cx, |model, cx| {
                    model.look_through("Looking for build folders", mounted.clone(), cx, move || engine::on_drive(&id));
                });
            }));
        let forget = Button::new(id("forget"), "Forget…")
            .disabled(is_busy)
            .hint("Deletes Ballast's index of this drive, and nothing on the drive")
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = drive_id.clone();
                let question = Question {
                    title: format!("Forget {name}?"),
                    text: vec![
                        "Ballast deletes its index of this drive. Nothing on the drive is touched; scan it again to see it here."
                            .into(),
                    ],
                    confirm: "Forget".into(),
                    is_irreversible: false,
                    typed: None,
                    action: Box::new(move |model, cx| model.forget_drive(&id, cx)),
                };
                this.model.update(cx, |model, cx| model.show(question, cx));
            }));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_4()
            .py_3()
            .child(icon(if disk.is_removable { "usb" } else { "hard-drive" }, 20., t.quiet))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(disk.name.clone()))
                    .child(quiet(format!("{} · {state} · {scanned}", disk.format), cx).truncate())
                    .child(quiet(format!("{space} · {}", text::path(&disk.path)), cx).truncate())
                    .children(used.map(|used| {
                        div()
                            .mt_2()
                            .h(px(4.))
                            .max_w(px(320.))
                            .rounded_full()
                            .bg(t.depth[0])
                            .child(div().h_full().rounded_full().bg(t.depth[3]).w(relative(used.clamp(0., 1.))))
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(is_scanned, |this| this.child(forget).child(clean).child(explore))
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
                .child(ui::heading("Can't be scanned"))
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
            None => surface(cx).p_4().child(quiet("Looking for drives…", cx)),
            Some(drives) if drives.disks.is_empty() => surface(cx).child(ui::empty(
                "hard-drive",
                "No other drives",
                "Connect a drive, then look again. Ballast scans it only when you ask.",
                None,
                cx,
            )),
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
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(ui::heading("Other drives"))
                            .child(quiet("Ballast keeps one index for each. Protected folders count on them too.", cx)),
                    )
                    .child(look),
            )
            .child(list)
            .children(self.unsupported(cx));
        ui::page("drives", &self.scroll, content)
    }
}
