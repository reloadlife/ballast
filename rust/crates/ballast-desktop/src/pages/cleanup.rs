//! Everything that can go, on one page: tick, clean, see what came back.

use std::sync::Arc;

use ballast_core::artifacts::ArtifactKind;
use ballast_core::cleaner::{Outcome, PlanItem};
use ballast_core::format;
use ballast_core::reclaim::Reclaim;
use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, CursorStyle, Entity, Focusable, FontWeight, IntoElement,
    ListAlignment, ListState, ParentElement, Render, Role, ScrollHandle, Styled, Window, div, list, prelude::*, px,
};

use super::{Page, history};
use crate::logic::cleanup::{self, Filter, Line, Tick};
use crate::logic::consequences::Consequences;
use crate::logic::engine::{CleanReport, DiskId, Loaded, Place};
use crate::logic::text::{self, TRASH, plural};
use crate::state::{Ballast, Event, Work, restored};
use crate::ui::input::{Field, FieldEvent};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, COLUMN, HERO, hairline, icon, quiet, surface, tabular, theme, tick_box, verdict_icon};

pub const PAGE: Page = Page {
    id: "cleanup",
    title: "Clean Up",
    icon: "sparkles",
    group: "Storage",
    needs_index: true,
    badge: |model| model.chosen.len(),
    open: |model, window, cx| AnyView::from(cx.new(|cx| CleanUp::new(model, window, cx))),
};

struct CleanUp {
    model: Entity<Ballast>,
    search: Entity<Field>,
    lines: Arc<Vec<Line>>,
    /// What `lines` was made from.
    shown: Option<(Arc<Loaded>, cleanup::View, usize)>,
    rows: ListState,
    scroll: ScrollHandle,
}

impl CleanUp {
    fn new(model: Entity<Ballast>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new("Filter by name or path", Some("search"), cx));
        cx.observe_in(&model, window, |this, _, window, cx| {
            this.refresh(cx);
            if this.model.read(cx).find == Some(PAGE.id) {
                this.model.update(cx, |model, _| model.find = None);
                let field = this.search.focus_handle(cx);
                window.focus(&field, cx);
            }
        })
        .detach();
        cx.subscribe(&search, |this, search, event, cx| {
            if matches!(event, FieldEvent::Changed) {
                let query = search.read(cx).text().to_owned();
                this.model.update(cx, |model, cx| {
                    model.view.query = query;
                    cx.notify();
                });
            }
        })
        .detach();
        let mut this = Self {
            model,
            search,
            lines: Arc::default(),
            shown: None,
            rows: ListState::new(0, ListAlignment::Top, px(400.)),
            scroll: ScrollHandle::new(),
        };
        this.refresh(cx);
        this
    }

    /// Works the rows out again when what they show changed.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let query = model.view.query.clone();
        if let Some(loaded) = model.loaded.clone() {
            let (view, picked) = (model.view.clone(), model.picked.len());
            let is_same =
                self.shown.as_ref().is_some_and(|(l, v, p)| Arc::ptr_eq(l, &loaded) && *v == view && *p == picked);
            if !is_same {
                self.lines = Arc::new(cleanup::lines(&loaded.list, &view));
                // What was added by hand has a heading too.
                let count = self.lines.len() + if picked > 0 { picked + 1 } else { 0 };
                let keeps_place =
                    self.shown.as_ref().is_some_and(|(_, v, _)| (v.filter, &v.query) == (view.filter, &view.query));
                let top = self.rows.logical_scroll_top();
                self.rows.reset(count);
                if keeps_place {
                    self.rows.scroll_to(top);
                }
                self.shown = Some((loaded, view, picked));
            }
        }
        // Home can open this page with another view.
        self.search.update(cx, |search, cx| search.set_text(&query, cx));
        cx.notify();
    }

    fn list(&self) -> Option<&Arc<Loaded>> {
        self.shown.as_ref().map(|(loaded, ..)| loaded)
    }

    // MARK: Choosing

    fn choosing(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let has_rows = !self.lines.is_empty() || !model.picked.is_empty();
        let body: AnyElement = if has_rows {
            let entity = cx.entity();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    list(self.rows.clone(), move |index, _, cx| entity.update(cx, |this, cx| this.row(index, cx)))
                        .size_full(),
                )
                .child(scrollbar(self.rows.clone()))
                .into_any_element()
        } else {
            let (title, message, action) = match (&model.loaded, model.view.query.trim()) {
                (None, _) if model.is_loading => ("Looking for what can go".to_owned(), "One moment.".to_owned(), None),
                (None, _) if model.settings_error.is_some() => (
                    "Nothing can be listed".into(),
                    "The settings have to be readable first. Then check again.".into(),
                    None,
                ),
                (None, _) => ("The last scan couldn't be read".into(), "Scan again to list what can go.".into(), None),
                (Some(_), "") if model.view.filter == Filter::All => (
                    "Nothing to clean".into(),
                    "Caches and build files show up here as apps and tools make them.".into(),
                    None,
                ),
                (Some(_), "") => (
                    format!("Nothing under “{}”", model.view.filter.title()),
                    "Ballast looks again after every scan.".into(),
                    Some("Show Everything"),
                ),
                (Some(_), query) => (
                    format!("Nothing matches “{query}”"),
                    "Try part of an app's name, a folder's name or its path.".into(),
                    Some("Show Everything"),
                ),
            };
            let action = action.map(|label| {
                Button::new("show-everything", label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.model.update(cx, |model, cx| {
                            model.view = cleanup::View::default();
                            cx.notify();
                        })
                    }))
                    .into_any_element()
            });
            div()
                .flex_1()
                .flex()
                .items_center()
                .child(ui::empty(
                    if model.loaded.is_some() { "circle-check" } else { "info" },
                    &title,
                    &message,
                    action,
                    cx,
                ))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.filters(window, cx))
            .child(body)
            .child(self.footer(window, cx))
            .into_any_element()
    }

    fn filters(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let (current, is_busy) = (model.view.filter, model.is_loading || model.job.is_some());
        let is_loading = model.is_loading;
        let counts = Filter::ALL.map(|f| cleanup::count(model.list(), f));
        let chips = Filter::ALL.into_iter().zip(counts).map(|(filter, count)| {
            Button::new(filter.title(), format!("{} {count}", filter.title())).chosen(filter == current).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.model.update(cx, |model, cx| {
                        model.view.filter = filter;
                        cx.notify();
                    })
                }),
            )
        });
        let chips: Vec<Button> = chips.collect();
        let is_wide = window.viewport_size().width > px(980.);
        let search = div().when_else(is_wide, |this| this.w(px(230.)), |this| this.w_full()).child(self.search.clone());
        let tools = div()
            .flex()
            .gap_2()
            .child(
                Button::new("tick-safe", "Tick All Safe")
                    .disabled(counts[1] == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::tick_safe))),
            )
            .child(
                Button::new("untick", "Untick All")
                    .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::untick_all))),
            )
            .child(
                Button::new("measure", "Measure")
                    .disabled(is_busy || counts[0] == 0)
                    .hint("Turns “up to” into a figure: finds out what nothing else shares. Can take a while")
                    .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::measure))),
            )
            .child(
                Button::new("check-again", if is_loading { "Checking…" } else { "Check Again" })
                    .icon("refresh-cw")
                    .disabled(is_busy)
                    .hint("Looks again at which apps are open, and asks Docker and other running tools")
                    .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, |model, cx| model.reload(true, cx)))),
            );
        div()
            .flex()
            .flex_none()
            .justify_center()
            .px_6()
            .pt_4()
            .pb_3()
            .border_b_1()
            .border_color(theme(cx).contour)
            .child(
                div()
                    .w_full()
                    .max_w(COLUMN)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(div().flex().flex_wrap().flex_1().gap_1().children(chips))
                            .child(search),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(quiet(current.note(), cx).flex_1().min_w(px(220.)))
                            .child(tools),
                    ),
            )
    }

    fn row(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        // What was added by hand comes first, under a heading of its own.
        let added = self.shown.as_ref().map_or(0, |(_, _, picked)| *picked);
        let head = if added > 0 { added + 1 } else { 0 };
        let inner = if index < head {
            match index.checked_sub(1).map(|i| (i, self.model.read(cx).picked.get(i).cloned())) {
                None => self.picked(cx),
                Some((i, Some(item))) => {
                    let row = self.item(&item, false, true, cx);
                    on_surface(row, i == 0, i + 1 == added, cx)
                }
                Some((_, None)) => div().into_any_element(),
            }
        } else {
            let at = index - head;
            let (Some(line), Some(loaded)) = (self.lines.get(at).cloned(), self.list().cloned()) else {
                return div().into_any_element();
            };
            // One surface for each section, drawn row by row.
            let is_last = !matches!(self.lines.get(at + 1), Some(Line::Fold { .. } | Line::Item { .. }));
            let is_first =
                matches!(at.checked_sub(1).and_then(|i| self.lines.get(i)), Some(Line::Section { .. }) | None);
            match line {
                Line::Section { category, count, reclaim } => self.section(category, count, reclaim, cx),
                Line::Fold { kind, items, is_open } => {
                    let row = self.fold(kind, &items, is_open, &loaded, cx);
                    on_surface(row, is_first, is_last, cx)
                }
                Line::Item { index, is_inside } => {
                    let row = self.item(&loaded.list[index].item, is_inside, false, cx);
                    on_surface(row, is_first, is_last, cx)
                }
            }
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .px_6()
            .child(div().w_full().max_w(COLUMN).child(inner))
            .into_any_element()
    }

    fn section(
        &self,
        category: ballast_core::catalog::Category,
        count: usize,
        reclaim: Reclaim,
        cx: &App,
    ) -> AnyElement {
        let months = self.model.read(cx).preferences.stale_months;
        let size = reclaim.phrase().map_or(String::new(), |p| format!(" · {p}"));
        div()
            .flex()
            .items_end()
            .gap_4()
            .pt_6()
            .pb_2()
            .px_1()
            .child(
                div().flex_1().min_w_0().child(ui::heading(category.title(months))).child(quiet(category.advice(), cx)),
            )
            .child(tabular(quiet(format!("{}{size}", plural(count, "item")), cx).flex_none()))
            .into_any_element()
    }

    fn fold(
        &self,
        kind: ArtifactKind,
        items: &[usize],
        is_open: bool,
        loaded: &Arc<Loaded>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx);
        let model = self.model.read(cx);
        let state = model.ticks.state(items.iter().map(|i| &loaded.list[*i].item));
        let reclaim = cleanup::total(&loaded.list, items);
        let all: Vec<PlanItem> = items.iter().map(|i| loaded.list[*i].item.clone()).collect();
        let entity = self.model.clone();
        let open = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.model.update(cx, |model, cx| {
                if !model.view.open.remove(&kind) {
                    model.view.open.insert(kind);
                }
                cx.notify();
            })
        });
        let count = plural(items.len(), "folder");
        let row = div()
            .id(kind.key())
            .role(Role::Button)
            .aria_label(format!("{}, {count}", kind.title()))
            .aria_expanded(is_open)
            .flex()
            .items_center()
            .gap_2()
            .py(px(8.))
            .rounded(px(6.))
            .border_2()
            .border_color(gpui::transparent_black())
            .tab_index(0)
            .cursor(CursorStyle::PointingHand)
            .on_click(open);
        ui::focus_ring(row, cx)
            .child(tick_box(
                gpui::ElementId::Name(format!("{}-all", kind.key()).into()),
                format!("All {}", kind.title()),
                state,
                cx,
                move |on, _, cx| entity.update(cx, |model, cx| model.tick(&all, on, cx)),
            ))
            .child(icon(if is_open { "chevron-down" } else { "chevron-right" }, 16., t.quiet))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(kind.title()))
                    .child(quiet(format!("{count} · back with {}", kind.rebuild()), cx).truncate()),
            )
            .child(size(format::bytes(reclaim.most()), cx))
            .into_any_element()
    }

    fn item(&self, item: &PlanItem, is_inside: bool, is_picked: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let can_tick = cleanup::can_tick(item);
        let is_on = self.model.read(cx).ticks.has(item);
        let level = cleanup::shown_level(item);
        let entity = self.model.clone();
        let ticked = item.clone();
        let id = |what: &str| gpui::ElementId::Name(format!("{what}:{}", item.path).into());
        let leading: AnyElement = if can_tick {
            tick_box(
                id("tick"),
                format!("{}, {}", item.name, cleanup::verdict(level)),
                if is_on { Tick::On } else { Tick::Off },
                cx,
                move |on, _, cx| entity.update(cx, |model, cx| model.tick(std::slice::from_ref(&ticked), on, cx)),
            )
            .into_any_element()
        } else {
            div().w(px(28.)).flex_none().into_any_element()
        };
        let path = item.path.clone();
        let explore = cx.listener(move |this, _: &ClickEvent, _, cx| {
            let place = Place::Path(path.clone());
            this.model.update(cx, |model, cx| model.explore(DiskId::Startup, place, cx));
        });
        let path = item.path.clone();
        let remove = cx.listener(move |this, _: &ClickEvent, _, cx| this.model.update(cx, |m, cx| m.unpick(&path, cx)));
        // Folders found by their place are named by it already.
        let is_named = !item.name.contains('/');
        let name = text::path(&item.name);
        div()
            .flex()
            .items_start()
            .gap_2()
            .py(px(8.))
            .when(is_inside, |this| this.pl_6())
            .child(leading)
            .child(
                div()
                    .id(id("verdict"))
                    .h(px(28.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .tooltip(ui::tooltip(cleanup::verdict(level)))
                    .child(verdict_icon(level, 17., cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pt(px(3.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_ellipsis_middle()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(name),
                    )
                    .when(is_named, |this| {
                        this.child(div().text_sm().text_color(t.quiet).truncate().child(text::path(&item.path)))
                    })
                    .child(quiet(cleanup::reason(item), cx)),
            )
            .child(div().h(px(28.)).flex().items_center().child(size(cleanup::figure(item), cx)))
            .child(if is_picked {
                Button::new(id("remove"), "Take Off the List").icon_only("x").on_click(remove)
            } else {
                Button::new(id("explore"), "Show in Explorer").icon_only("folder-tree").on_click(explore)
            })
            .into_any_element()
    }

    /// The heading over what was added by hand, and one box for all of it.
    fn picked(&self, cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let items = model.picked.clone();
        let (state, count) = (model.ticks.state(items.iter().filter(|i| cleanup::can_tick(i))), items.len());
        let entity = self.model.clone();
        div()
            .flex()
            .items_end()
            .gap_2()
            .pt_6()
            .pb_2()
            .px_3()
            .child(tick_box("all-picked", "All of these", state, cx, move |on, _, cx| {
                entity.update(cx, |model, cx| model.tick(&items, on, cx));
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(ui::heading("To look through"))
                    .child(quiet("Added from the Explorer, a drive or Home. Tick what can go.", cx)),
            )
            .child(quiet(plural(count, "item"), cx))
            .child(Button::new("drop-picked", "Take All off the List").icon_only("x").on_click(cx.listener(
                |this, _, _, cx| {
                    this.model.update(cx, Ballast::unpick_all);
                },
            )))
            .into_any_element()
    }

    fn footer(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let model = self.model.read(cx);
        let chosen = model.chosen.clone();
        let (permanently, is_busy) = (model.permanently, model.job.is_some() || model.settings_error.is_some());
        let consequences = Consequences::of(&chosen, permanently);
        let figure = if chosen.is_empty() {
            div()
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Nothing ticked"))
                .child(quiet("Tick what can go. You confirm before anything happens.", cx))
        } else {
            let prefix = match consequences.reclaim {
                r if r.is_exact() => "",
                r if r.up_to.is_none() => "size not known",
                _ => "up to",
            };
            let known = consequences.reclaim.up_to.map(format::bytes);
            div()
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap_2()
                        .when(!prefix.is_empty(), |this| this.child(div().pb(px(2.)).text_color(t.quiet).child(prefix)))
                        .children(known.map(|bytes| {
                            div()
                                .font_family(HERO)
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(30.))
                                .line_height(px(30.))
                                .child(bytes)
                        })),
                )
                .child(quiet(consequences.summary(), cx))
        };
        let choose = |permanently: bool| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.model.update(cx, |model, cx| {
                    model.permanently = permanently;
                    cx.notify();
                })
            })
        };
        let clean = Button::new("clean", "Clean…")
            .disabled(chosen.is_empty() || is_busy)
            .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::ask_to_clean)));
        let clean = if consequences.is_irreversible() { clean.destructive() } else { clean.primary() };
        let controls = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex()
                    .rounded(px(8.))
                    .bg(t.contour)
                    .child(
                        Button::new("to-trash", format!("Move to {TRASH}"))
                            .chosen(!permanently)
                            .on_click(choose(false)),
                    )
                    .child(Button::new("delete", "Delete Now").chosen(permanently).on_click(choose(true))),
            )
            .child(clean);
        let is_wide = window.viewport_size().width > px(820.);
        div().flex().flex_none().justify_center().px_6().py_3().border_t_1().border_color(t.contour).child(
            div()
                .w_full()
                .max_w(COLUMN)
                .flex()
                .gap_3()
                .when_else(is_wide, |this| this.items_center(), |this| this.flex_col())
                .child(figure.flex_1().min_w_0())
                .child(controls),
        )
    }

    // MARK: Working

    fn working(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme(cx);
        let job = self.model.read(cx).job.as_ref().filter(|j| matches!(j.work, Work::Clean | Work::PutBack))?;
        let (done, is_stopping, can_stop) = (job.done, job.is_stopping(), job.cancel.is_some());
        let mut rows = surface(cx).px_3();
        for (i, item) in job.items.iter().enumerate().skip(done.saturating_sub(3)).take(60) {
            let (mark, color) = match i {
                _ if i < done => ("circle-check", t.depth[3]),
                _ if i == done => ("chevron-right", t.accent),
                _ => ("circle", t.depth[1]),
            };
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py(px(7.))
                    .when(i > done, |this| this.text_color(t.quiet))
                    .child(icon(mark, 17., color))
                    .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
                    .child(size(format::bytes(item.bytes), cx)),
            );
        }
        let title = if is_stopping { "Stopping after this item…".to_owned() } else { job.title.clone() };
        let count = job.items.len();
        let detail = if count > 0 { format!("{done} of {} done", plural(count, "item")) } else { job.detail.clone() };
        let progress = ui::progress(job.fraction, cx);
        Some(
            ui::page(
                "working",
                &self.scroll,
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(ui::heading(title))
                    .child(progress)
                    .child(tabular(quiet(detail, cx)))
                    .when(count > 0, |this| this.child(rows))
                    .when(can_stop, |this| {
                        this.child(
                            div().flex().child(
                                Button::new("stop-cleaning", "Stop After This Item")
                                    .disabled(is_stopping)
                                    .hint(format!("What's in the {TRASH} already can be put back."))
                                    .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::stop))),
                            ),
                        )
                    }),
            )
            .into_any_element(),
        )
    }

    // MARK: Result

    fn result(&self, report: &CleanReport, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let model = self.model.read(cx);
        let put_back = model.put_back.clone();
        let done: Vec<&Outcome> = report.outcomes.iter().filter(|o| o.succeeded()).collect();
        let failed: Vec<&Outcome> = report.outcomes.iter().filter(|o| !o.succeeded()).collect();
        let trashed: i64 = done.iter().filter(|o| !o.moves.is_empty()).map(|o| o.item.bytes).sum();
        let can_put_back =
            put_back.is_none() && report.record.is_some() && report.outcomes.iter().any(|o| !o.moves.is_empty());
        let is_back = put_back.is_some();
        let has_problem = !failed.is_empty() || report.problem.is_some();
        let (mark, color) = if has_problem { ("triangle-alert", t.caution) } else { ("circle-check", t.safe) };
        let title = match (has_problem, done.is_empty()) {
            _ if put_back.is_some() => "Put back",
            (true, true) => "Nothing was cleaned",
            (true, false) => "Cleaned, with problems",
            _ if trashed > 0 => "Moved",
            _ => "Done",
        };
        // Tools and permanent deletes give their space back at once.
        let at_once = Some(report.freed).filter(|b| *b >= 1_000_000).map(format::bytes);
        let (figure, meaning) = match at_once {
            _ if put_back.is_some() => (None, String::new()),
            Some(freed) if trashed > 0 => (
                Some(trashed),
                format!(
                    "moved to the {TRASH}, which gives the space back when it's emptied. {freed} came back at once."
                ),
            ),
            _ if trashed > 0 => {
                (Some(trashed), format!("moved to the {TRASH}. The space comes back when it's emptied."))
            }
            Some(_) => (Some(report.freed), "of space came back".into()),
            _ if done.is_empty() => (None, "Everything is still where it was.".into()),
            _ => (None, "The disk has as much room as before.".into()),
        };
        let mut notes: Vec<String> = report.problem.iter().cloned().collect();
        for note in report.outcomes.iter().filter_map(|o| o.note.clone()) {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        let record = report.record.clone().unwrap_or_default();
        let mut failures = surface(cx).px_4();
        for (i, outcome) in failed.iter().take(100).enumerate() {
            if i > 0 {
                failures = failures.child(hairline(cx));
            }
            failures = failures.child(
                div()
                    .py_2()
                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(outcome.item.name.clone()))
                    .child(quiet(outcome.error.clone().unwrap_or_default(), cx)),
            );
        }
        let put_back_note = put_back.map(|p| {
            surface(cx)
                .p_4()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .font_weight(FontWeight::MEDIUM)
                        .child(icon("undo-2", 16., t.depth[3]))
                        .child(restored(&p)),
                )
                .children(p.problems.iter().map(|problem| quiet(problem.clone(), cx)))
        });
        let content = div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(icon(mark, 19., color))
                            .child(title),
                    )
                    .children(figure.map(|bytes| {
                        div()
                            .font_family(HERO)
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(64.))
                            .line_height(px(66.))
                            .child(format::bytes(bytes))
                    }))
                    .child(div().text_color(t.quiet).child(meaning))
                    .when(!is_back, |this| {
                        this.child(quiet(
                            format!("{} of {} cleaned", done.len(), plural(report.outcomes.len(), "item")),
                            cx,
                        ))
                    }),
            )
            .children(put_back_note)
            .children(notes.into_iter().map(|note| {
                div().flex().gap_2().child(icon("info", 16., t.quiet)).child(quiet(note, cx).flex_1().min_w_0())
            }))
            .when(!failed.is_empty(), |this| this.child(ui::heading("Not cleaned")).child(failures))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("done", "Done")
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, Ballast::close_report))),
                    )
                    .when(can_put_back, |this| {
                        this.child(Button::new("put-back", "Put Back").icon("undo-2").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.model.update(cx, |model, cx| model.put_back(record.clone(), cx));
                            },
                        )))
                        .child(
                            Button::new("empty-trash", format!("Empty {TRASH}…")).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.model.update(cx, Ballast::ask_to_empty_trash);
                                },
                            )),
                        )
                    })
                    .child(Button::new("history", "History").link().on_click(cx.listener(|this, _, _, cx| {
                        this.model.update(cx, |_, cx| cx.emit(Event::Go(history::PAGE.id)));
                    }))),
            );
        ui::page("result", &self.scroll, content).into_any_element()
    }
}

impl Render for CleanUp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(working) = self.working(cx) {
            return working;
        }
        let report = self.model.read(cx).report.clone();
        match report {
            Some(report) => self.result(&report, cx),
            None => self.choosing(window, cx),
        }
    }
}

/// Sizes end on one edge.
fn size(text: String, _: &App) -> impl IntoElement {
    tabular(div().flex_none().min_w(px(76.)).text_right().font_weight(FontWeight::MEDIUM).child(text))
}

/// A row on its section's surface: round at the ends, a line between.
fn on_surface(row: AnyElement, is_first: bool, is_last: bool, cx: &App) -> AnyElement {
    let t = theme(cx);
    div()
        .px_3()
        .bg(t.shoal)
        .when(is_first, |this| this.rounded_t(px(8.)))
        .when(is_last, |this| this.rounded_b(px(8.)))
        .when(!is_first, |this| this.child(hairline(cx)))
        .child(row)
        .into_any_element()
}
