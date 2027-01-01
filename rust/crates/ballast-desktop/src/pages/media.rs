//! What music, audio, photo and video apps keep: some can be cleaned from
//! here, for the rest it says how to do it in the app.

use gpui::{
    AnyView, Context, Entity, FontWeight, IntoElement, ParentElement, Render, ScrollHandle, Styled, Task, Window, div,
    prelude::*, px,
};

use super::Page;
use crate::logic::cleanup::{can_tick, verdict};
use crate::logic::engine::{DiskId, Place};
use crate::logic::media as words;
use crate::logic::tools::{self, Media};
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
        let (place, words) = (&one.place, words::row(one));
        let id = |what: &str| gpui::ElementId::Name(format!("{what}:{}", place.path).into());
        let item = one.item.clone();
        let path = place.path.clone();
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_3()
            .py_3()
            .child(div().id(id("verdict")).pt(px(1.)).tooltip(ui::tooltip(verdict(words.level))).child(verdict_icon(
                words.level,
                17.,
                cx,
            )))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(words.name))
                    .child(quiet(words.at, cx).truncate())
                    .children(words.notes.into_iter().map(|note| quiet(note, cx))),
            )
            .child(tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(words.size)))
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
            None => surface(cx).p_4().child(quiet(words::READING, cx)),
            Some(Err(error)) => surface(cx).p_4().child(quiet(error.clone(), cx)),
            Some(Ok(found)) if found.is_empty() => {
                surface(cx).child(ui::empty("music", words::NOTHING, &words::nothing_note(), None, cx))
            }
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
            .child(div().child(ui::heading(words::TITLE)).child(quiet(words::note(), cx)))
            .child(list);
        ui::page("media", &self.scroll, content)
    }
}
