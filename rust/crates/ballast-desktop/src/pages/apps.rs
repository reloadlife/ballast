//! Installed apps, when each was last opened where the system says so, and
//! uninstalling one through what installed it.

use std::sync::Arc;

use ballast_core::format;
use ballast_core::programs::{Listing, Preview, Program};
use ballast_core::sync::unix_now;
use ballast_core::text::plain;
use gpui::{
    AnyElement, AnyView, Context, Entity, FontWeight, IntoElement, ListAlignment, ListState, ParentElement, Render,
    Styled, Task, Window, div, list, prelude::*, px,
};

use super::Page;
use crate::logic::apps::{self as logic, Show};
use crate::logic::text::plural;
use crate::state::{Ballast, Question, Typed, Work, read};
use crate::ui::input::{Field, FieldEvent};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, hairline, icon, quiet, surface, tabular, theme};

pub const PAGE: Page = Page {
    id: "apps",
    title: "Unused Apps",
    icon: "app-window",
    group: "Storage",
    needs_index: false,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Apps::new(model, cx))),
};

struct Apps {
    model: Entity<Ballast>,
    search: Entity<Field>,
    listing: Option<Arc<Listing>>,
    show: Show,
    shown: Vec<usize>,
    /// Nothing here can ask for a password for this one: what to know, and
    /// the command that does the same.
    by_hand: Option<(String, String)>,
    rows: ListState,
    reading: Option<Task<()>>,
}

impl Apps {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new("Filter apps", Some("search"), cx));
        cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, FieldEvent::Changed) {
                this.arrange(cx);
            }
        })
        .detach();
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            model,
            search,
            listing: None,
            show: Show::Unused,
            shown: Vec::new(),
            by_hand: None,
            rows: ListState::new(0, ListAlignment::Top, px(400.)),
            reading: None,
        };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(read(cx, logic::list, |this, listing, cx| {
            this.listing = Some(Arc::new(listing));
            this.reading = None;
            this.arrange(cx);
        }));
        cx.notify();
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        if let Some(listing) = &self.listing {
            let months = self.model.read(cx).preferences.stale_months;
            self.shown = logic::shown(&listing.programs, self.show, self.search.read(cx).text(), months, unix_now());
        }
        self.rows.reset(self.shown.len());
        cx.notify();
    }

    /// What installed it says what goes; the question comes after that.
    fn ask(&mut self, program: Program, cx: &mut Context<Self>) {
        let Some(listing) = self.listing.clone() else { return };
        self.by_hand = None;
        let (this, title) = (cx.weak_entity(), format!("Asking what goes with {}", plain(&program.name)));
        let known = listing.clone();
        self.model.update(cx, |model, cx| {
            let look = move |_: &(dyn Fn(_) + Sync)| logic::preview(&program, &known);
            model.begin(Work::Read, &title, None, cx, look, move |model, preview, cx| {
                let preview = match preview {
                    Ok(preview) => preview,
                    Err(error) => return model.fail(Some(error)),
                };
                if preview.command.is_none() {
                    let _ = this.update(cx, |this, cx| {
                        this.by_hand = Some((logic::by_hand(&preview), plain(&preview.by_hand)));
                        cx.notify();
                    });
                    return;
                }
                let question = Question {
                    title: logic::title(&preview),
                    text: logic::text(&preview),
                    confirm: "Uninstall".into(),
                    is_irreversible: true,
                    typed: Some(Typed { word: preview.confirmation.clone(), items: logic::goes(&preview) }),
                    action: Box::new(move |model, cx| uninstall(model, preview, listing, this, cx)),
                };
                model.show(question, cx);
            });
        });
    }

    // MARK: Drawing

    fn row(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(program) = self.shown.get(at).and_then(|i| self.listing.as_ref()?.programs.get(*i)) else {
            return div().into_any_element();
        };
        let t = theme(cx);
        let is_busy = self.model.read(cx).job.is_some() || self.reading.is_some();
        let why = match (&program.refusal, program.is_open) {
            (Some(refusal), _) => Some(plain(refusal)),
            (None, true) => Some(format!("{} is open. Quit it first.", plain(&program.name))),
            (None, false) => None,
        };
        let others = (!program.others.is_empty()).then(|| format!("with {}", plain(&program.others.join(", "))));
        let asked = program.clone();
        let button = Button::new(("uninstall-app", at), "Uninstall…")
            .disabled(is_busy || why.is_some())
            .on_click(cx.listener(move |this, _, _, cx| this.ask(asked.clone(), cx)));
        let line = div()
            .flex()
            .items_center()
            .gap_3()
            .py_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(plain(&program.name)))
                    .child(quiet(logic::facts(program), cx))
                    .children(others.map(|others| quiet(others, cx)))
                    .children(why.map(|why| quiet(why, cx))),
            )
            .children(
                program
                    .bytes
                    .map(|b| tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(format::bytes(b)))),
            )
            .child(button);
        ui::in_column(
            div()
                .px_4()
                .bg(t.shoal)
                .when(at == 0, |this| this.rounded_t(px(8.)))
                .when(at + 1 == self.shown.len(), |this| this.rounded_b(px(8.)))
                .when(at > 0, |this| this.child(hairline(cx)))
                .child(line),
        )
        .into_any_element()
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_busy = self.model.read(cx).job.is_some() || self.reading.is_some();
        let months = self.model.read(cx).preferences.stale_months;
        let programs = self.listing.as_ref().map_or(&[][..], |l| &l.programs);
        let from = programs.iter().find_map(|p| p.last_opened.as_ref()).map(|o| o.from);
        let note = match from {
            Some(from) => format!("When apps were open is from {from}."),
            None => "Ballast only goes by the system's own record of apps being opened.".into(),
        };
        let choices = [
            (Show::Unused, format!("Not Opened for {}", plural(months.max(0) as usize, "month"))),
            (Show::All, format!("All {}", programs.len())),
        ]
        .map(|(show, title)| {
            Button::new(if show == Show::All { "all-apps" } else { "unused-apps" }, title)
                .chosen(self.show == show)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.show = show;
                    this.arrange(cx);
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(ui::heading("Apps")).child(quiet(note, cx)))
                    .child(
                        Button::new("list-apps", "Look Again")
                            .icon_only("refresh-cw")
                            .disabled(is_busy)
                            .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex().flex_1().gap_1().children(choices))
                    .child(div().w(px(230.)).child(self.search.clone())),
            )
            .children(self.by_hand.as_ref().map(|(text, command)| {
                surface(cx)
                    .p_4()
                    .child(quiet(text.clone(), cx))
                    .child(ui::command("uninstall-by-hand", command.clone()))
            }))
    }

    /// What isn't in the list, and why.
    fn notes(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let listing = self.listing.as_ref()?;
        let mut lines: Vec<String> = listing.problems.iter().map(|p| plain(p)).collect();
        let hidden = logic::without_record(&listing.programs);
        if self.show == Show::Unused && hidden > 0 {
            lines.push(format!(
                "{}: nothing records well enough when they were opened. All lists them.",
                plural(hidden, "more app")
            ));
        }
        (!lines.is_empty()).then(|| {
            let t = theme(cx);
            let lines = lines.into_iter().map(|line| {
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(div().pt(px(2.)).child(icon("info", 15., t.quiet)))
                    .child(quiet(line, cx).flex_1().min_w_0())
            });
            ui::in_column(div().flex().flex_col().gap_1().children(lines)).py_3().border_t_1().border_color(t.contour)
        })
    }

    fn nothing(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let months = plural(self.model.read(cx).preferences.stale_months.max(0) as usize, "month");
        let text = match &self.listing {
            None => "Reading what's installed…".to_owned(),
            Some(_) if !self.search.read(cx).text().trim().is_empty() => "No app matches.".into(),
            Some(_) if self.show == Show::Unused => format!("No app here is known to be unopened for {months}."),
            Some(_) => "There are no apps Ballast could uninstall.".into(),
        };
        surface(cx).p_4().child(quiet(text, cx))
    }
}

/// No Stop: a package manager that's cut off leaves the system broken.
fn uninstall(
    model: &mut Ballast,
    preview: Preview,
    listing: Arc<Listing>,
    page: gpui::WeakEntity<Apps>,
    cx: &mut Context<Ballast>,
) {
    let title = format!("Uninstalling {}", plain(&preview.program.name));
    let task = move |_: &(dyn Fn(_) + Sync)| logic::uninstall(&preview, &listing);
    model.begin(Work::Change, &title, None, cx, task, move |model, result, cx| {
        match result {
            Ok(None) => model.notice = Some("Nothing was changed: the administrator's password wasn't given.".into()),
            Ok(Some((removed, left))) => {
                let text = plain(&removed.message);
                if removed.is_gone {
                    model.notice = Some(text);
                } else {
                    model.error = Some(text);
                }
                // Its data is a question of its own, and goes to the Trash.
                if let Some(item) = left {
                    model.ask_to_clean_one(&item, cx);
                }
            }
            Err(error) => model.fail(Some(error)),
        }
        let _ = page.update(cx, |this, cx| this.read(cx));
    });
}

impl Render for Apps {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (head, notes) = (self.head(cx), self.notes(cx));
        let entity = cx.entity();
        let rows = list(self.rows.clone(), move |at, _, cx| entity.update(cx, |this, cx| this.row(at, cx)));
        let content = if self.shown.is_empty() {
            div().flex_1().child(ui::in_column(self.nothing(cx)))
        } else {
            div().relative().flex_1().min_h_0().child(rows.size_full()).child(scrollbar(self.rows.clone()))
        };
        div().size_full().flex().flex_col().child(ui::in_column(head).pt_6().pb_3()).child(content).children(notes)
    }
}
