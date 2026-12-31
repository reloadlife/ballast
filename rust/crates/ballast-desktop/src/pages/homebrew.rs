//! What Homebrew installed: sizes, updates, and taking one off again.

use ballast_core::homebrew::{self, Kind, Package, Sort};
use ballast_core::{Result, dates, format};
use gpui::{
    AnyElement, AnyView, App, Context, Entity, FontWeight, IntoElement, ListAlignment, ListState, ParentElement,
    Render, Styled, Task, Window, div, list, prelude::*, px,
};

use super::Page;
use crate::logic::text::plural;
use crate::logic::tools::{self, BrewChange};
use crate::state::{Ballast, Progress, Question, Work, read};
use crate::ui::input::{Field, FieldEvent};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, hairline, quiet, surface, tabular, theme};

/// Only listed where Homebrew is.
pub const PAGE: Page = Page {
    id: "homebrew",
    title: "Homebrew",
    icon: "package",
    group: "Developer",
    needs_index: false,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Brew::new(model, cx))),
};

const SORTS: [(Sort, &str); 3] = [(Sort::Size, "Size"), (Sort::Name, "Name"), (Sort::OldestUse, "Longest Unused")];

struct Brew {
    model: Entity<Ballast>,
    search: Entity<Field>,
    all: Option<Vec<Package>>,
    shown: Vec<usize>,
    sort: Sort,
    only_updates: bool,
    error: Option<String>,
    rows: ListState,
    reading: Option<Task<()>>,
}

impl Brew {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new("Filter packages", Some("search"), cx));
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
            all: None,
            shown: Vec::new(),
            sort: Sort::Size,
            only_updates: false,
            error: None,
            rows: ListState::new(0, ListAlignment::Top, px(400.)),
            reading: None,
        };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(read(
            cx,
            || tools::packages(false),
            |this, result, cx| {
                match result {
                    Ok(all) => (this.all, this.error) = (Some(all), None),
                    Err(error) => this.error = Some(error.to_string()),
                }
                this.arrange(cx);
            },
        ));
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_lowercase();
        if let Some(all) = &mut self.all {
            homebrew::sort(all, self.sort);
            let matches = |p: &Package| {
                (!self.only_updates || p.outdated)
                    && format!("{} {}", p.name, p.description).to_lowercase().contains(&query)
            };
            self.shown = (0..all.len()).filter(|i| matches(&all[*i])).collect();
        }
        self.rows.reset(self.shown.len());
        cx.notify();
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        self.model.update(cx, |model, cx| {
            model.begin(
                Work::Read,
                "Asking Homebrew for updates",
                None,
                cx,
                |_| tools::packages(true),
                move |model, result, cx| match result {
                    Ok(all) => {
                        let _ = this.update(cx, |this, cx| {
                            this.all = Some(all);
                            this.arrange(cx);
                        });
                    }
                    Err(error) => model.fail(Some(error)),
                },
            );
        });
    }

    /// Homebrew says which; nothing is uninstalled before a yes.
    fn ask_about_orphans(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let look = move |model: &mut Ballast, result: Result<Vec<String>>, cx: &mut Context<Ballast>| {
            let names = match result {
                Ok(names) if names.is_empty() => {
                    model.notice = Some("Homebrew says every package is still needed.".into());
                    return;
                }
                Ok(names) => names,
                Err(error) => return model.fail(Some(error)),
            };
            let remove = move |model: &mut Ballast, cx: &mut Context<Ballast>| {
                let task = |_: &(dyn Fn(Progress) + Sync)| tools::remove_orphans();
                model.begin(
                    Work::Change,
                    "Uninstalling what nothing needs",
                    None,
                    cx,
                    task,
                    move |model, result, cx| {
                        if let Err(error) = result {
                            model.fail(Some(error));
                        }
                        let _ = this.update(cx, |this, cx| this.read(cx));
                    },
                );
            };
            let question = Question {
                title: format!("Uninstall {}?", plural(names.len(), "package")),
                text: vec![
                    names.join(", "),
                    "They came with other packages, and nothing installed needs them now.".into(),
                ],
                confirm: "Uninstall".into(),
                is_irreversible: true,
                typed: None,
                action: Box::new(remove),
            };
            model.show(question, cx);
        };
        self.model.update(cx, |model, cx| {
            model.begin(Work::Read, "Asking Homebrew", None, cx, |_| tools::orphans(), look);
        });
    }

    fn ask(&mut self, package: Package, change: BrewChange, cx: &mut Context<Self>) {
        let (name, this) = (package.name.clone(), cx.weak_entity());
        let (title, text, confirm, doing) = match change {
            BrewChange::Upgrade => (
                format!("Upgrade {name}?"),
                format!(
                    "From {} to {}. Packages it needs may be upgraded with it.",
                    package.installed, package.available
                ),
                "Upgrade",
                format!("Upgrading {name}"),
            ),
            BrewChange::Uninstall => (
                format!("Uninstall {name}?"),
                "Homebrew removes it. To have it back, install it again.".into(),
                "Uninstall",
                format!("Uninstalling {name}"),
            ),
        };
        let question = Question {
            title,
            text: vec![text],
            confirm: confirm.into(),
            is_irreversible: change == BrewChange::Uninstall,
            typed: None,
            action: Box::new(move |model, cx| {
                model.begin(
                    Work::Change,
                    &doing,
                    None,
                    cx,
                    move |_| tools::change_package(&package, change),
                    move |model, result, cx| {
                        if let Err(error) = result {
                            model.fail(Some(error));
                        }
                        let _ = this.update(cx, |this, cx| this.read(cx));
                    },
                );
            }),
        };
        self.model.update(cx, |model, cx| model.show(question, cx));
    }

    fn row(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let is_busy = self.model.read(cx).job.is_some();
        let Some(package) = self.shown.get(at).and_then(|i| self.all.as_ref()?.get(*i)) else {
            return div().into_any_element();
        };
        let id = |what: &str| gpui::ElementId::Name(format!("{what}:{}", package.id()).into());
        let version = if package.outdated {
            format!("{} → {}", package.installed, package.available)
        } else {
            package.installed.clone()
        };
        let mut facts = vec![version];
        facts.extend((package.kind == Kind::Cask).then(|| "app".into()));
        facts.extend(package.pinned.then(|| "pinned".into()));
        facts.extend(package.orphaned.then(|| "nothing needs it any more".into()));
        facts.extend(package.last_used.map(|at| format!("used {}", dates::ago(at))));
        let (upgraded, removed) = (package.clone(), package.clone());
        let is_last = at + 1 == self.shown.len();
        let line =
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .py_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.))
                        .child(div().font_weight(FontWeight::MEDIUM).truncate().child(package.name.clone()))
                        .when(!package.description.is_empty(), |this| {
                            this.child(quiet(package.description.clone(), cx).truncate())
                        })
                        .child(quiet(facts.join(" · "), cx)),
                )
                .children(
                    package
                        .bytes
                        .map(|b| tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(format::bytes(b)))),
                )
                .when(package.outdated && !package.pinned, |this| {
                    this.child(Button::new(id("upgrade"), "Upgrade…").disabled(is_busy).on_click(
                        cx.listener(move |this, _, _, cx| this.ask(upgraded.clone(), BrewChange::Upgrade, cx)),
                    ))
                })
                .child(
                    Button::new(id("uninstall"), "Uninstall…").icon_only("trash-2").disabled(is_busy).on_click(
                        cx.listener(move |this, _, _, cx| this.ask(removed.clone(), BrewChange::Uninstall, cx)),
                    ),
                );
        ui::in_column(
            div()
                .px_4()
                .bg(t.shoal)
                .when(at == 0, |this| this.rounded_t(px(8.)))
                .when(is_last, |this| this.rounded_b(px(8.)))
                .when(at > 0, |this| this.child(hairline(cx)))
                .child(line),
        )
        .into_any_element()
    }

    fn nothing(&self, cx: &App) -> impl IntoElement + use<> {
        let text = match (&self.all, &self.error) {
            (_, Some(error)) => error.clone(),
            (None, _) => "Reading what's installed…".into(),
            (Some(all), _) if all.is_empty() => "Homebrew hasn't installed anything.".into(),
            _ => "No package matches.".into(),
        };
        surface(cx).p_4().child(quiet(text, cx))
    }
}

impl Render for Brew {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_busy = self.model.read(cx).job.is_some();
        let all = self.all.as_deref().unwrap_or_default();
        let has_orphans = all.iter().any(|p| p.orphaned);
        let updates = all.iter().filter(|p| p.outdated).count();
        let title = format!("{} installed", plural(all.len(), "package"));
        let sorts = SORTS.map(|(sort, title)| {
            Button::new(title, title).chosen(self.sort == sort).on_click(cx.listener(move |this, _, _, cx| {
                this.sort = sort;
                this.arrange(cx);
            }))
        });
        let only = Button::new("only-updates", format!("With Updates {updates}")).chosen(self.only_updates).on_click(
            cx.listener(|this, _, _, cx| {
                this.only_updates = !this.only_updates;
                this.arrange(cx);
            }),
        );
        let head = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(ui::heading(title))
                            .child(quiet("Looking for updates goes online, so it only happens when you ask.", cx)),
                    )
                    .when(has_orphans, |this| {
                        this.child(
                            Button::new("orphans", "Uninstall Unneeded…")
                                .disabled(is_busy)
                                .on_click(cx.listener(|this, _, _, cx| this.ask_about_orphans(cx))),
                        )
                    })
                    .child(
                        Button::new("check-updates", "Check for Updates")
                            .icon("refresh-cw")
                            .disabled(is_busy)
                            .on_click(cx.listener(|this, _, _, cx| this.check(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex().flex_1().gap_1().children(sorts).child(only))
                    .child(div().w(px(230.)).child(self.search.clone())),
            );
        let entity = cx.entity();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::in_column(head).pt_6().pb_3())
            .when(self.shown.is_empty(), |this| this.child(ui::in_column(self.nothing(cx))))
            .when(!self.shown.is_empty(), |this| {
                this.child(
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
            })
    }
}
