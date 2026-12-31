//! Repositories and other projects: what their builds take up, and the extra
//! Git worktrees they still have.

use std::collections::HashMap;

use ballast_core::projects::{self, Project, Sort};
use ballast_core::{dates, format};
use gpui::{
    AnyElement, AnyView, App, Context, Entity, FontWeight, IntoElement, ListAlignment, ListState, ParentElement,
    Render, Styled, Task, Window, div, list, prelude::*, px,
};

use super::{Page, cleanup};
use crate::logic::cleanup::View;
use crate::logic::engine::{DiskId, Place};
use crate::logic::text::{self, plural};
use crate::logic::tools::{self, Tree};
use crate::state::{Ballast, Event, Question, Work, read};
use crate::ui::input::{Field, FieldEvent};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, hairline, icon, quiet, surface, tabular, theme};

pub const PAGE: Page = Page {
    id: "projects",
    title: "Projects",
    icon: "git-branch",
    group: "Developer",
    needs_index: true,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Projects::new(model, cx))),
};

const SORTS: [(Sort, &str); 3] =
    [(Sort::Reclaim, "Biggest Builds"), (Sort::Changed, "Longest Unused"), (Sort::Name, "Name")];

/// A repository's worktrees, once someone asked.
enum Trees {
    Reading,
    Known(Vec<Tree>),
    Problem(String),
}

struct Projects {
    model: Entity<Ballast>,
    search: Entity<Field>,
    /// None until they're read.
    all: Option<Vec<Project>>,
    /// Places in `all` that match the search.
    shown: Vec<usize>,
    sort: Sort,
    trees: HashMap<String, Trees>,
    error: Option<String>,
    rows: ListState,
    reading: Option<Task<()>>,
}

impl Projects {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new("Filter projects", Some("search"), cx));
        cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, FieldEvent::Changed) {
                this.arrange(cx);
            }
        })
        .detach();
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&model, |this, _, event, cx| {
            if matches!(event, Event::IndexChanged) {
                this.read(cx);
            }
        })
        .detach();
        let mut this = Self {
            model,
            search,
            all: None,
            shown: Vec::new(),
            sort: Sort::Reclaim,
            trees: HashMap::new(),
            error: None,
            rows: ListState::new(0, ListAlignment::Top, px(400.)),
            reading: None,
        };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(read(cx, tools::projects, |this, result, cx| {
            match result {
                Ok(all) => (this.all, this.error) = (Some(all), None),
                Err(error) => this.error = Some(error.to_string()),
            }
            this.arrange(cx);
        }));
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_lowercase();
        if let Some(all) = &mut self.all {
            projects::sort(all, self.sort);
            self.shown = (0..all.len()).filter(|i| all[*i].path.to_lowercase().contains(&query)).collect();
        }
        self.rows.reset(self.shown.len());
        cx.notify();
    }

    fn show_trees(&mut self, at: usize, path: String, cx: &mut Context<Self>) {
        if self.trees.remove(&path).is_none() {
            self.trees.insert(path.clone(), Trees::Reading);
            let repository = path.clone();
            read(
                cx,
                move || tools::worktrees(&repository),
                move |this, result, cx| {
                    let trees = result.map_or_else(|e| Trees::Problem(e.to_string()), Trees::Known);
                    if let Some(slot) = this.trees.get_mut(&path) {
                        *slot = trees;
                    }
                    this.rows.remeasure();
                    cx.notify();
                },
            )
            .detach();
        }
        self.rows.remeasure_items(at..at + 1);
        cx.notify();
    }

    fn ask_to_remove(&mut self, tree: &Tree, repository: &str, cx: &mut Context<Self>) {
        let (tree, repository, this) = (tree.clone(), repository.to_owned(), cx.weak_entity());
        let mut lines = vec![
            format!("Git deletes the folder {}. It doesn't go to the Trash.", text::path(&tree.tree.path)),
            "Nothing in it is changed, untracked or ignored, besides build output. Its branch and commits stay in the repository."
                .into(),
        ];
        lines.extend(tree.unpushed.clone());
        let question = Question {
            title: format!("Remove the worktree {}?", tree.tree.label()),
            text: lines,
            confirm: "Remove Worktree".into(),
            is_irreversible: true,
            typed: None,
            action: Box::new(move |model, cx| {
                let (path, at) = (repository.clone(), tree.tree.clone());
                model.begin(
                    Work::Change,
                    "Removing a worktree",
                    None,
                    cx,
                    move |_| tools::remove_worktree(&at, &path),
                    move |model, result, cx| {
                        if let Err(error) = result {
                            model.fail(Some(error));
                        }
                        let _ = this.update(cx, |this, _| this.trees.remove(&repository));
                        model.reload(false, cx);
                        cx.emit(Event::IndexChanged);
                    },
                );
            }),
        };
        self.model.update(cx, |model, cx| model.show(question, cx));
    }

    fn row(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let Some(project) = self.shown.get(at).and_then(|i| self.all.as_ref()?.get(*i)) else {
            return div().into_any_element();
        };
        let path = project.path.clone();
        let id = |what: &str| gpui::ElementId::Name(format!("{what}:{path}").into());
        let changed = project.changed.and_then(text::known);
        let changed = changed.map_or("last change not known".to_owned(), |c| format!("changed {}", dates::ago(c)));
        let has_builds = !project.folders.is_empty();
        let kinds = plural(project.folders.len(), "build folder");
        let note = if has_builds { format!("{kinds} · {changed}") } else { changed };
        let is_open = self.trees.contains_key(&path);
        let (explored, filtered, opened) = (path.clone(), path.clone(), path.clone());
        let explore = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            let place = Place::Path(explored.clone());
            this.model.update(cx, |model, cx| model.explore(DiskId::Startup, place, cx));
        });
        // Clean Up lists the same folders, with what may go and why.
        let builds = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            this.model.update(cx, |model, cx| {
                model.view = View { query: format!("{filtered}/"), ..View::default() };
                cx.emit(Event::Go(cleanup::PAGE.id));
                cx.notify();
            });
        });
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .when(project.worktrees > 0, |this| {
                this.child(
                    Button::new(id("trees"), plural(project.worktrees, "worktree"))
                        .icon(if is_open { "chevron-down" } else { "chevron-right" })
                        .on_click(cx.listener(move |this, _, _, cx| this.show_trees(at, opened.clone(), cx))),
                )
            })
            .when(has_builds, |this| {
                this.child(
                    Button::new(id("builds"), "Clean…").hint("Shows its build folders in Clean Up").on_click(builds),
                )
            })
            .child(Button::new(id("explore"), "Show in Explorer").icon_only("folder-tree").on_click(explore));
        let is_last = at + 1 == self.shown.len();
        let size = if has_builds { project.reclaim().phrase() } else { None };
        let line = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .py_2()
            .child(icon(if project.is_repository { "git-branch" } else { "folder" }, 18., t.depth[3]))
            .child(
                div()
                    .flex_1()
                    .min_w(px(180.))
                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(project.name().to_owned()))
                    .child(quiet(text::path(&project.path), cx).truncate())
                    .child(quiet(note, cx)),
            )
            .children(size.map(|s| tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(s))))
            .child(actions);
        let trees = self.trees.get(&path).map(|trees| self.trees(trees, &path, cx));
        ui::in_column(
            div()
                .px_4()
                .bg(t.shoal)
                .when(at == 0, |this| this.rounded_t(px(8.)))
                .when(is_last, |this| this.rounded_b(px(8.)))
                .when(at > 0, |this| this.child(hairline(cx)))
                .child(line)
                .children(trees),
        )
        .into_any_element()
    }

    fn trees(&self, trees: &Trees, repository: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let is_busy = self.model.read(cx).job.is_some();
        let area = div().pl_8().pb_3().flex().flex_col().gap_2();
        let list = match trees {
            Trees::Reading => return area.child(quiet("Asking Git…", cx)),
            Trees::Problem(problem) => return area.child(quiet(problem.clone(), cx)),
            Trees::Known(list) => list,
        };
        area.children(list.iter().map(|tree| {
            let size = tree.bytes.map(format::bytes);
            let reason =
                tree.blocked.clone().unwrap_or_else(|| "Nothing in it would be lost. Its branch stays.".into());
            let mark = if tree.blocked.is_some() { ("lock", t.blocked) } else { ("circle-check", t.safe) };
            let (clicked, repository) = (tree.clone(), repository.to_owned());
            div()
                .flex()
                .items_start()
                .gap_3()
                .child(div().pt(px(2.)).child(icon(mark.0, 16., mark.1)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::MEDIUM).truncate().child(tree.tree.label().to_owned()))
                        .child(quiet(text::path(&tree.tree.path), cx).truncate())
                        .child(quiet(reason, cx))
                        .children(tree.unpushed.clone().map(|note| quiet(note, cx))),
                )
                .children(size.map(|s| tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(s))))
                .child(
                    Button::new(gpui::ElementId::Name(format!("remove:{}", tree.tree.path).into()), "Remove…")
                        .disabled(tree.blocked.is_some() || is_busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.ask_to_remove(&clicked, &repository, cx))),
                )
        }))
    }

    fn nothing(&self, cx: &App) -> impl IntoElement + use<> {
        let Some(all) = &self.all else {
            let text = self.error.clone().unwrap_or_else(|| "Looking for projects…".into());
            return surface(cx).p_4().child(quiet(text, cx));
        };
        surface(cx).child(if all.is_empty() {
            ui::empty("git-branch", "No projects found", "Repositories and build folders are listed here.", None, cx)
        } else {
            ui::empty("search", "No project matches", "Try part of its name or its folder.", None, cx)
        })
    }
}

impl Render for Projects {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_wide = window.viewport_size().width > px(900.);
        let sorts = SORTS.map(|(sort, title)| {
            Button::new(title, title).chosen(self.sort == sort).on_click(cx.listener(move |this, _, _, cx| {
                this.sort = sort;
                this.arrange(cx);
            }))
        });
        let head = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().child(ui::heading("Projects")).child(quiet(
                "Builds, dependencies and caches come back with the next build. Extra worktrees are whole checkouts.",
                cx,
            )))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex().flex_1().gap_1().children(sorts))
                    .child(
                        div()
                            .when_else(is_wide, |this| this.w(px(230.)), |this| this.w_full())
                            .child(self.search.clone()),
                    ),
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
