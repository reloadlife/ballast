//! Photos and videos on a phone connected by cable. One is only looked for
//! when the page opens or someone asks, and let go when the page is left.

use ballast_core::phone::{CablePhone, Item};
use ballast_core::sync::CancelFlag;
use ballast_core::text::plain;
use ballast_core::{format, paths};
use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, Entity, FontWeight, IntoElement, ListAlignment, ListState,
    ParentElement, PathPromptOptions, Render, ScrollHandle, Styled, Task, Window, div, list, prelude::*, px,
};

use super::Page;
use crate::logic::cleanup::Tick;
use crate::logic::phone::{self, Cable, Errand, Phone, Photos, Row};
use crate::logic::text;
use crate::state::{Ballast, Progress, Question, Typed, Work, read};
use crate::ui::input::{Field, FieldEvent};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, hairline, icon, quiet, surface, tabular, theme, tick_box};

pub const PAGE: Page = Page {
    id: "phone",
    title: "Phone",
    icon: "smartphone",
    group: "Storage",
    needs_index: false,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| PhonePage::new(model, cx))),
};

struct PhonePage {
    model: Entity<Ballast>,
    /// There while the page is open, and until what it does is done.
    cable: Option<Cable<CablePhone>>,
    phones: Option<Result<Vec<Phone>, String>>,
    /// The phone on show, and what's on it once it was read.
    current: usize,
    photos: Option<Photos>,
    /// Set while the phone is at work for this page.
    stop: Option<(Work, CancelFlag)>,
    folder: Entity<Field>,
    problem: Option<String>,
    lines: Vec<Row>,
    rows: ListState,
    looking: Option<Task<()>>,
    scroll: ScrollHandle,
}

impl PhonePage {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |this, _, cx| {
            this.follow(cx);
            cx.notify();
        })
        .detach();
        let folder = cx.new(|cx| Field::new(phone::FOLDER, Some("folder"), cx));
        cx.subscribe(&folder, |this, _, event, cx| {
            if matches!(event, FieldEvent::Changed) {
                this.problem = None;
                cx.notify();
            }
        })
        .detach();
        let mut this = Self {
            model,
            cable: None,
            phones: None,
            current: 0,
            photos: None,
            stop: None,
            folder,
            problem: None,
            lines: Vec::new(),
            rows: ListState::new(0, ListAlignment::Top, px(400.)),
            looking: None,
            scroll: ScrollHandle::new(),
        };
        this.look(cx);
        this
    }

    /// Looks again when the page is opened again, and lets go once it's
    /// left. A copy goes on, reading doesn't: nobody is there to see it.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let is_open = self.model.read(cx).current == PAGE.id;
        match (is_open, &self.stop) {
            (true, _) if self.cable.is_none() => self.look(cx),
            (false, Some((Work::Read, stop))) => stop.set(),
            (false, None) => {
                (self.cable, self.phones, self.photos, self.looking) = (None, None, None, None);
                self.arrange();
            }
            _ => {}
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let cable = self.cable.get_or_insert_with(Cable::start).clone();
        (self.phones, self.photos, self.current) = (None, None, 0);
        self.arrange();
        self.looking = Some(read(
            cx,
            move || phone::connected(&cable),
            |this, phones, cx| {
                this.phones = Some(phones.map_err(|e| e.to_string()));
                cx.notify();
            },
        ));
        cx.notify();
    }

    fn phone(&self) -> Option<&Phone> {
        self.phones.as_ref()?.as_ref().ok()?.get(self.current)
    }

    fn arrange(&mut self) {
        self.lines = self.photos.as_ref().map(Photos::rows).unwrap_or_default();
        self.rows.reset(self.lines.len());
    }

    fn show(&mut self, photos: Option<Photos>, cx: &mut Context<Self>) {
        self.photos = photos;
        self.arrange();
        cx.notify();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let (Some(cable), Some(phone)) = (self.cable.clone(), self.phone()) else { return };
        let (index, this, stop) = (self.current, cx.weak_entity(), CancelFlag::new());
        let title = phone::reading(phone);
        let (flag, name) = (stop.clone(), title.clone());
        let task = move |report: &(dyn Fn(Progress) + Sync)| {
            phone::read(&cable, index, flag, |step| report(progress(&name, &step, 0)))
        };
        self.model.clone().update(cx, |model, cx| {
            if model.job.is_some() {
                return;
            }
            self.stop = Some((Work::Read, stop.clone()));
            model.begin(Work::Read, &title, Some(stop), cx, task, move |model, result, cx| {
                let result = result.map_err(|error| model.fail(Some(error)));
                let _ = this.update(cx, |this, cx| {
                    this.stop = None;
                    if let Ok((phone, items)) = result {
                        if let Some(Ok(phones)) = &mut this.phones {
                            phones[index] = phone;
                        }
                        this.show(Some(Photos::new(items)), cx);
                    }
                });
            });
        });
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let options =
            PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let result = chosen.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(Some(folders))) => {
                        if let Some(folder) = folders.first().and_then(|f| paths::from_native(f)) {
                            this.folder.update(cx, |field, cx| field.set_text(&text::path(&folder), cx));
                        }
                    }
                    Ok(Err(_)) => {
                        this.problem = Some(phone::NO_DIALOG.into());
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Copying only adds files. What deletes from the phone asks first, with
    /// everything listed and the word to type.
    fn ask(&mut self, errand: Errand, cx: &mut Context<Self>) {
        let (Some(photos), Some(phone)) = (&self.photos, self.phone()) else { return };
        let items = photos.chosen();
        let Some((title, text, confirm)) = errand.question(&items, phone) else { return self.run(errand, items, cx) };
        let this = cx.weak_entity();
        let question = Question {
            title,
            text,
            confirm,
            is_irreversible: true,
            typed: Some(Typed { word: phone::WORD.into(), items: phone::listed(&items) }),
            // Exactly what was listed, whatever is ticked by then. Not from
            // in here: it's the model that is being changed.
            action: Box::new(move |_, cx| {
                cx.spawn(async move |_, cx| this.update(cx, |this, cx| this.run(errand, items, cx))).detach();
            }),
        };
        self.model.update(cx, |model, cx| model.show(question, cx));
    }

    fn run(&mut self, errand: Errand, items: Vec<Item>, cx: &mut Context<Self>) {
        let model = self.model.clone();
        let refuse = |text: &str, cx: &mut Context<Self>| {
            model.update(cx, |model, cx| {
                model.error = Some(text.into());
                cx.notify();
            })
        };
        // Without photos it was let go or looked for again since.
        let (Some(cable), Some(_), Some(phone)) = (self.cable.clone(), &self.photos, self.phone()) else {
            return refuse(phone::NOT_LISTED, cx);
        };
        if model.read(cx).job.is_some() {
            return refuse(phone::BUSY, cx);
        }
        let (index, count, this, stop) = (self.current, items.len(), cx.weak_entity(), CancelFlag::new());
        let title = errand.title(phone);
        let (flag, name) = (stop.clone(), title.clone());
        let task = move |report: &(dyn Fn(Progress) + Sync)| {
            phone::run(&cable, index, items, errand, flag, |step| report(progress(&name, &step, count)))
        };
        model.update(cx, |model, cx| {
            self.stop = Some((Work::Change, stop.clone()));
            model.begin(Work::Change, &title, Some(stop), cx, task, move |model, result, cx| {
                let left = match result {
                    Ok(done) => {
                        match phone::outcome(&done.outcome, done.was_stopped) {
                            Ok(text) => model.notice = Some(text),
                            Err(text) => model.error = Some(text),
                        }
                        done.left
                    }
                    Err(error) => {
                        model.fail(Some(error));
                        None
                    }
                };
                let _ = this.update(cx, |this, cx| {
                    this.stop = None;
                    if let Some(items) = left {
                        this.show(items.ok().map(Photos::new), cx);
                    }
                });
            });
        });
    }

    // MARK: Drawing

    fn line(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let (Some(photos), Some(row)) = (&self.photos, self.lines.get(at).copied()) else {
            return div().into_any_element();
        };
        let t = theme(cx);
        let turn = cx.processor(move |this, on: bool, _, cx| {
            if let Some(photos) = &mut this.photos {
                photos.turn(row, on);
            }
            cx.notify();
        });
        let turn = move |on: bool, window: &mut Window, cx: &mut App| turn(on, window, cx);
        let line = div().flex().items_center().gap_2().px_3();
        let figure = |bytes: i64| tabular(div().flex_none().child(format::bytes(bytes)));
        let line = match row {
            Row::Pile(index) => {
                let pile = &photos.piles[index];
                let open = cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(photos) = &mut this.photos {
                        photos.piles[index].is_open = !photos.piles[index].is_open;
                    }
                    let top = this.rows.logical_scroll_top();
                    this.arrange();
                    this.rows.scroll_to(top);
                    cx.notify();
                });
                let (count, title) = (format::count(pile.items.len() as i64), pile.title);
                let mark = if pile.is_open { "chevron-down" } else { "chevron-right" };
                line.py_2()
                    .child(tick_box(("pile", index), title, photos.tick(index), cx, turn))
                    .child(
                        Button::new(("open-pile", index), if pile.is_open { "Close" } else { "List them" })
                            .icon_only(mark)
                            .on_click(open),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::MEDIUM).child(format!("{title}, {count}")))
                            .child(quiet(pile.note, cx)),
                    )
                    .child(figure(pile.bytes()).font_weight(FontWeight::MEDIUM))
            }
            Row::Item(pile, item) => {
                let item = &photos.piles[pile].items[item];
                let (name, tick) = (plain(&item.name), if photos.is_ticked(item) { Tick::On } else { Tick::Off });
                let day = phone::day(item);
                line.pl(px(47.))
                    .h(px(32.))
                    .child(tick_box(("item", at), name.clone(), tick, cx, turn))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(tabular(quiet(day, cx).flex_none()))
                    .child(figure(item.bytes).w(px(80.)).text_right())
            }
        };
        let (is_first, is_last) = (at == 0, at + 1 == self.lines.len());
        ui::in_column(
            div()
                .bg(t.shoal)
                .when(is_first, |this| this.rounded_t(px(8.)))
                .when(is_last, |this| this.rounded_b(px(8.)))
                .when(!is_first && matches!(row, Row::Pile(_)), |this| this.child(hairline(cx)))
                .child(line),
        )
        .into_any_element()
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_busy = self.model.read(cx).job.is_some() || self.phones.is_none();
        let phones: Vec<_> = match &self.phones {
            Some(Ok(phones)) if phones.len() > 1 => phones.iter().map(|p| p.name.clone()).enumerate().collect(),
            _ => Vec::new(),
        };
        let name = self.phone().map_or("Phone".to_owned(), |p| p.name.clone());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(ui::heading(name)).child(quiet(phone::NOTE, cx)))
                    .child(
                        Button::new("look-for-phones", "Look Again")
                            .icon_only("refresh-cw")
                            .disabled(is_busy)
                            .on_click(cx.listener(|this, _, _, cx| this.look(cx))),
                    ),
            )
            .when(!phones.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap_1().children(phones.into_iter().map(|(index, name)| {
                    Button::new(("phone", index), name).chosen(index == self.current).disabled(is_busy).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if this.current != index {
                                this.current = index;
                                this.show(None, cx);
                            }
                        }),
                    )
                })))
            })
    }

    /// Everything but the list: no phone, one that wasn't read, or one at work.
    fn instead(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let model = self.model.read(cx);
        if let Some(job) = model.job.as_ref().filter(|_| self.stop.is_some()) {
            return Some(ui::working(job, self.model.clone(), cx).into_any_element());
        }
        let is_busy = model.job.is_some();
        let note = |text: String| surface(cx).p_4().child(quiet(text, cx)).into_any_element();
        let phone = match (&self.phones, self.phone()) {
            (None, _) => return Some(note(phone::LOOKING.into())),
            (Some(Err(error)), _) => return Some(note(error.clone())),
            (_, None) => {
                let again = Button::new("look-for-one", "Look Again")
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| this.look(cx)));
                let empty = ui::empty("smartphone", phone::NONE, phone::NONE_NOTE, Some(again.into_any_element()), cx);
                return Some(surface(cx).child(empty).into_any_element());
            }
            (_, Some(phone)) => phone,
        };
        match &self.photos {
            None => {
                let read = Button::new("read-phone", phone::LIST)
                    .primary()
                    .disabled(is_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx)));
                let empty = ui::empty("smartphone", &phone.name, phone::LIST_NOTE, Some(read.into_any_element()), cx);
                Some(surface(cx).child(empty).into_any_element())
            }
            Some(photos) if photos.piles.is_empty() => Some(note(phone::EMPTY.into())),
            Some(_) => None,
        }
    }

    fn footer(&self, photos: &Photos, phone: &Phone, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let is_busy = self.model.read(cx).job.is_some();
        let (count, bytes) = photos.sum();
        let text = phone::summary((count, bytes));
        let folder = phone::folder(self.folder.read(cx).text());
        let can_delete = phone.why_not_delete.is_none();
        let cannot_copy = count == 0 || folder.is_none() || is_busy;
        let folder = folder.unwrap_or_default();
        let (to, moved_to) = (folder.clone(), folder);
        let copy = Button::new("copy-photos", "Copy")
            .primary()
            .disabled(cannot_copy)
            .on_click(cx.listener(move |this, _, _, cx| this.ask(Errand::Copy(to.clone()), cx)));
        let and_delete = Button::new("copy-and-delete", phone::MOVE)
            .disabled(cannot_copy)
            .hint(phone::MOVE_HINT)
            .on_click(cx.listener(move |this, _, _, cx| this.ask(Errand::CopyThenDelete(moved_to.clone()), cx)));
        let delete = Button::new("delete-photos", "Delete…")
            .disabled(count == 0 || is_busy)
            .on_click(cx.listener(|this, _, _, cx| this.ask(Errand::Delete, cx)));
        let browse = Button::new("browse-photos", "Browse…").on_click(cx.listener(|this, _, _, cx| this.browse(cx)));
        let why = phone.why_not_delete.clone();
        ui::in_column(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(tabular(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(text)))
                        .child(div().flex_1())
                        .child(div().w(px(300.)).child(self.folder.clone()))
                        .child(browse),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .when(can_delete, |this| this.child(delete).child(and_delete))
                        .child(copy),
                )
                .children(self.problem.clone().map(|p| quiet(p, cx)))
                .children(why.map(|why| {
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(div().pt(px(2.)).child(icon("lock", 15., t.quiet)))
                        .child(quiet(why, cx).flex_1().min_w_0())
                }))
                .when(phone.uses_icloud_photos, |this| this.child(quiet(phone::ICLOUD, cx))),
        )
        .py_3()
        .border_t_1()
        .border_color(t.contour)
    }
}

fn progress(title: &str, step: &phone::Step, count: usize) -> Progress {
    let (detail, fraction) = phone::told(step, count);
    Progress { title: title.to_owned(), detail, fraction }
}

impl Render for PhonePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let head = self.head(cx);
        if let Some(instead) = self.instead(cx) {
            let content = div().flex().flex_col().gap_6().child(head).child(instead);
            return ui::page("phone", &self.scroll, content);
        }
        let footer = self.photos.as_ref().zip(self.phone()).map(|(photos, phone)| self.footer(photos, phone, cx));
        let entity = cx.entity();
        let rows = list(self.rows.clone(), move |at, _, cx| entity.update(cx, |this, cx| this.line(at, cx)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::in_column(head).pt_6().pb_4())
            .child(div().relative().flex_1().min_h_0().child(rows.size_full()).child(scrollbar(self.rows.clone())))
            .children(footer)
    }
}
