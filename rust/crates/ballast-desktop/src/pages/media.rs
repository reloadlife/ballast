//! What music, audio, photo and video apps keep: some can be cleaned from
//! here, for the rest it says how to do it in the app.

use ballast_core::format;
use gpui::{
    AnyView, Context, Entity, FontWeight, IntoElement, ParentElement, Render, ScrollHandle, Styled, Task, Window, div,
    prelude::*, px,
};

use super::Page;
use crate::logic::cleanup::{can_tick, verdict};
use crate::logic::engine::{DiskId, Place};
use crate::logic::text;
use crate::logic::tools::{self, MEDIA_APPS, Media};
use crate::state::{Ballast, Event, read};
use crate::ui::{self, Button, hairline, quiet, surface, tabular, verdict_icon};

pub const PAGE: Page = Page {
    id: "media",
    title: "Media",
    icon: "music",
    group: "Storage",
    needs_index: true,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Places::new(model, cx))),
};

struct Places {
    model: Entity<Ballast>,
    /// None until they're read.
    found: Option<Result<Vec<Media>, String>>,
    reading: Option<Task<()>>,
    scroll: ScrollHandle,
}

impl Places {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&model, |this, _, event, cx| {
            if matches!(event, Event::IndexChanged) {
                this.read(cx);
            }
        })
        .detach();
        let mut this = Self { model, found: None, reading: None, scroll: ScrollHandle::new() };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(read(cx, tools::media, |this, found, cx| {
            this.found = Some(found.map_err(|e| e.to_string()));
            cx.notify();
        }));
    }

    fn row(&self, one: &Media, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let model = self.model.read(cx);
        let is_busy = model.job.is_some() || model.settings_error.is_some();
        let place = &one.place;
        let id = |what: &str| gpui::ElementId::Name(format!("{what}:{}", place.path).into());
        let app = place.app.as_ref().map_or(String::new(), |app| format!("{app} · "));
        // How the app frees it, where only the app can.
        let guidance = place.entry.guidance.clone().filter(|_| one.item.is_none());
        let inside = place.bytes - place.own_bytes;
        let size = format::bytes(place.own_bytes);
        let item = one.item.clone();
        let path = place.path.clone();
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_3()
            .py_3()
            .child(
                div()
                    .id(id("verdict"))
                    .pt(px(1.))
                    .tooltip(ui::tooltip(verdict(place.safety.level)))
                    .child(verdict_icon(place.safety.level, 17., cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(place.entry.name.clone()))
                    .child(quiet(format!("{app}{}", text::path(&place.path)), cx).truncate())
                    .child(quiet(place.safety.reason.replace('`', ""), cx))
                    .children(guidance.map(|g| quiet(g, cx)))
                    .when(inside > 0, |this| {
                        let listed = format!("{} more is listed on its own.", format::bytes(inside));
                        this.child(quiet(listed, cx))
                    }),
            )
            .child(tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(size)))
            .children(item.map(|item| {
                Button::new(id("clean"), "Clean…").disabled(is_busy || !can_tick(&item)).on_click(
                    cx.listener(move |this, _, _, cx| this.model.update(cx, |m, cx| m.ask_to_clean_one(&item, cx))),
                )
            }))
            .child(Button::new(id("explore"), "Show in Explorer").icon_only("folder-tree").on_click(cx.listener(
                move |this, _, _, cx| {
                    let place = Place::Path(path.clone());
                    this.model.update(cx, |model, cx| model.explore(DiskId::Startup, place, cx));
                },
            )))
    }
}

impl Render for Places {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = match &self.found {
            None => surface(cx).p_4().child(quiet("Looking at what apps keep…", cx)),
            Some(Err(error)) => surface(cx).p_4().child(quiet(error.clone(), cx)),
            Some(Ok(found)) if found.is_empty() => surface(cx).child(ui::empty(
                "music",
                "Nothing big here",
                &format!(
                    "{MEDIA_APPS} keeps less than 50 MB here. Ballast doesn't know other media apps on this system yet."
                ),
                None,
                cx,
            )),
            Some(Ok(found)) => {
                let mut list = surface(cx).px_4();
                for (i, one) in found.iter().enumerate() {
                    let row = self.row(one, cx);
                    list = list.when(i > 0, |this| this.child(hairline(cx))).child(row);
                }
                list
            }
        };
        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().child(ui::heading("Media")).child(quiet(
                format!("What music and media apps keep. On this system Ballast only knows {MEDIA_APPS} so far."),
                cx,
            )))
            .child(list);
        ui::page("media", &self.scroll, content)
    }
}
