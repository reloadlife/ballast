//! What the system says about its drives and its security, and known
//! vulnerabilities in installed packages.

use std::sync::Arc;

use ballast_core::dates;
use ballast_core::health::{Check, State};
use ballast_core::sync::CancelFlag;
use ballast_core::vulnerabilities::{self, Inventory, Report};
use gpui::{
    AnyView, App, Context, Entity, FontWeight, IntoElement, ParentElement, Render, ScrollHandle, Styled, Task, Window,
    div, prelude::*, px,
};

use super::Page;
use crate::logic::text::plural;
use crate::state::{Ballast, Question, Work, read};
use crate::ui::{self, Button, hairline, icon, quiet, section, surface, theme};

pub const PAGE: Page = Page {
    id: "health",
    title: "Health",
    icon: "heart-pulse",
    group: "This Computer",
    needs_index: false,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Health::new(model, cx))),
};

/// More than this is a list nobody reads.
const LISTED: usize = 100;

struct Health {
    model: Entity<Ballast>,
    /// What a check would ask about.
    packages: Option<Arc<Inventory>>,
    found: Option<Report>,
    reading: Option<Task<()>>,
    scroll: ScrollHandle,
}

impl Health {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        let mut this = Self { model, packages: None, found: None, reading: None, scroll: ScrollHandle::new() };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let work = || Inventory::read(ballast_core::paths::home(), &[]);
        self.reading = Some(read(cx, work, |this, result, cx| {
            this.packages = result.ok().map(Arc::new);
            cx.notify();
        }));
    }

    /// Names and versions leave the computer, so it's asked each time.
    fn ask(&mut self, cx: &mut Context<Self>) {
        let Some(packages) = self.packages.clone() else { return };
        let this = cx.weak_entity();
        let count = plural(packages.packages.len(), "package");
        let question = Question {
            title: "Ask osv.dev about your packages?".into(),
            text: vec![
                format!(
                    "This sends the names and versions of {count} to osv.dev, a public database of vulnerabilities run by Google. It also sees your IP address."
                ),
                "Private packages, folder names and anything else stay here. Ballast asks you every time.".into(),
            ],
            confirm: "Send and Check".into(),
            is_irreversible: false,
            typed: None,
            action: Box::new(move |model, cx| {
                let cancel = CancelFlag::new();
                model.begin(
                    Work::Read,
                    "Asking osv.dev",
                    Some(cancel.clone()),
                    cx,
                    move |_| vulnerabilities::check(&packages, &cancel),
                    move |model, result, cx| match result {
                        Ok(report) => {
                            model.found_vulnerabilities(report.matches.len());
                            let _ = this.update(cx, |this, cx| {
                                this.found = Some(report);
                                cx.notify();
                            });
                        }
                        Err(error) => model.fail(Some(error)),
                    },
                );
            }),
        };
        self.model.update(cx, |model, cx| model.show(question, cx));
    }

    fn checks(&self, checks: &[Check], cx: &App) -> impl IntoElement + use<> {
        let mut list = surface(cx).px_4();
        for (i, check) in checks.iter().enumerate() {
            if i > 0 {
                list = list.child(hairline(cx));
            }
            list = list.child(row(check, cx));
        }
        list
    }

    fn packages(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_busy = self.model.read(cx).job.is_some();
        let count = self.packages.as_ref().map(|p| p.packages.len());
        let text = match (&self.found, count) {
            (Some(found), _) if found.matches.is_empty() => {
                format!("Nothing known in {}, asked {}.", plural(found.checked, "package"), dates::ago(found.date))
            }
            (Some(found), _) => {
                format!(
                    "{} known, asked {}. Each page names the version that fixes it.",
                    found.matches.len(),
                    dates::ago(found.date)
                )
            }
            (None, None) => "Reading what's installed…".into(),
            (None, Some(0)) => "No packages found that a public database could know.".into(),
            (None, Some(count)) => {
                format!(
                    "{} from package managers and lockfiles. Not checked: that needs the internet.",
                    plural(count, "package")
                )
            }
        };
        let mut list = surface(cx).px_4().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .py_3()
                .child(div().flex_1().min_w(px(220.)).child(text))
                .child(
                    Button::new("check-packages", "Check Online…")
                        .disabled(is_busy || count.unwrap_or(0) == 0)
                        .on_click(cx.listener(|this, _, _, cx| this.ask(cx))),
                ),
        );
        let matches = self.found.iter().flat_map(|f| &f.matches).take(LISTED);
        for (at, found) in matches.enumerate() {
            let url = found.url();
            list = list.child(hairline(cx)).child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py_2()
                    .child(icon("triangle-alert", 17., theme(cx).caution))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(format!("{} {}", found.package.name, found.package.version)),
                            )
                            .child(quiet(format!("{} · {}", found.package.source, found.advisory), cx).truncate())
                            .child(quiet(found.package.ecosystem.upgrade(), cx)),
                    )
                    .child(
                        Button::new(("advisory", at), "Open Its Page")
                            .icon_only("external-link")
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    ),
            );
        }
        list
    }
}

fn row(check: &Check, cx: &App) -> impl IntoElement + use<> {
    let t = theme(cx);
    let (name, color) = match check.state {
        State::Passed => ("circle-check", t.safe),
        State::Attention => ("triangle-alert", t.caution),
        State::Unavailable => ("minus", t.quiet),
        State::Information => ("info", t.quiet),
    };
    div()
        .id(gpui::ElementId::Name(check.id.clone().into()))
        .flex()
        .items_start()
        .gap_3()
        .py_3()
        .child(div().pt(px(1.)).child(icon(name, 18., color)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(check.title.clone()))
                .child(quiet(check.detail.clone(), cx)),
        )
        .child(quiet(check.state.title(), cx).flex_none())
        .tooltip(ui::tooltip(format!("From: {}", check.source)))
}

impl Render for Health {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let report = self.model.read(cx).health.clone();
        let again = Button::new("check-health", "Check Again").icon("refresh-cw").disabled(report.is_none()).on_click(
            cx.listener(|this, _, _, cx| {
                this.model.update(cx, Ballast::check_health);
                this.read(cx);
            }),
        );
        let when =
            report.as_ref().map_or("Asking the system…".to_owned(), |r| format!("Checked {}.", dates::ago(r.date)));
        let content = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(ui::heading("Health"))
                            .child(quiet(format!("What the system's own tools say. {when}"), cx)),
                    )
                    .child(again),
            )
            .children(report.map(|report| {
                div()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(section("Drives", "", self.checks(&report.storage, cx), cx))
                    .child(section("Security", "", self.checks(&report.security, cx), cx))
            }))
            .child(section("Vulnerabilities in packages", "", self.packages(cx), cx));
        ui::page("health", &self.scroll, content)
    }
}
