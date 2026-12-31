//! What's never cleaned, what isn't measured, and when to warn.

use std::collections::HashSet;

use ballast_core::artifacts::ArtifactKind;
use ballast_core::autoclean::{self, DAY_CHOICES, Rule, Run};
use ballast_core::preferences::{FolderList, Preferences};
use ballast_core::schedule::{self, Task};
use ballast_core::sync::CancelFlag;
use ballast_core::{Result, dates, format, paths};
use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, Entity, FontWeight, IntoElement, ParentElement, PathPromptOptions,
    Render, ScrollHandle, Styled, Window, div, prelude::*, px,
};

use super::Page;
use crate::logic::saved::Appearance;
use crate::logic::{due, engine, text, tools};
use crate::state::{Ballast, Event, Progress, Question, Work, read};
use crate::ui::input::{Field, FieldEvent};
use crate::ui::{self, Button, Theme, hairline, icon, quiet, section, surface, switch, tabular, theme};

pub const PAGE: Page = Page {
    id: "settings",
    title: "Settings",
    icon: "settings",
    group: "Ballast",
    needs_index: false,
    badge: |_| 0,
    open: |model, window, cx| AnyView::from(cx.new(|cx| Settings::new(model, window, cx))),
};

fn key(list: FolderList) -> &'static str {
    if list == FolderList::Protected { "protected" } else { "excluded" }
}

/// The auto-clean rules, and what the system's scheduler runs.
struct Background {
    rules: std::result::Result<autoclean::Settings, String>,
    checks_space: bool,
    cleans_daily: bool,
    last: Option<Run>,
}

impl Background {
    fn read() -> Self {
        Self {
            rules: autoclean::Settings::load().map_err(|e| e.to_string()),
            checks_space: schedule::is_installed(Task::SpaceCheck),
            cleans_daily: schedule::is_installed(Task::AutoClean),
            last: Run::last(),
        }
    }
}

struct Settings {
    model: Entity<Ballast>,
    protected: Entity<Field>,
    excluded: Entity<Field>,
    /// Why a typed folder wasn't added.
    problem: Option<(FolderList, String)>,
    /// None until it's read.
    background: Option<Background>,
    /// Rules for kinds of folders this disk doesn't have, too.
    shows_all_kinds: bool,
    reading: Option<gpui::Task<()>>,
    scroll: ScrollHandle,
}

impl Settings {
    fn new(model: Entity<Ballast>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        let field = |list: FolderList, cx: &mut Context<Self>| {
            let field = cx.new(|cx| Field::new("Type or paste a folder", Some("folder"), cx));
            cx.subscribe(&field, move |this: &mut Self, _, event, cx| match event {
                FieldEvent::Submitted => this.add_typed(list, cx),
                FieldEvent::Changed => this.problem = None,
            })
            .detach();
            field
        };
        let (protected, excluded) = (field(FolderList::Protected, cx), field(FolderList::Excluded, cx));
        let mut this = Self {
            model,
            protected,
            excluded,
            problem: None,
            background: None,
            shows_all_kinds: false,
            reading: None,
            scroll: ScrollHandle::new(),
        };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(read(cx, Background::read, |this, background, cx| {
            this.background = Some(background);
            cx.notify();
        }));
    }

    /// Tells the system's scheduler what was chosen, which can take a moment.
    fn schedule(&mut self, task: Task, cx: &mut Context<Self>) {
        let work = move || {
            let result =
                autoclean::Settings::load().and_then(|rules| schedule::sync(&rules, &Preferences::load()?, &[task]));
            (result, Background::read())
        };
        self.reading = Some(read(cx, work, |this, (result, background), cx| {
            this.background = Some(background);
            if let Err(error) = result {
                this.model.update(cx, |model, cx| {
                    model.error = Some(format!("It's saved, but the system couldn't schedule it: {error}"));
                    cx.notify();
                });
            }
            cx.notify();
        }));
    }

    fn change_rules(&mut self, change: impl FnOnce(&mut autoclean::Settings), cx: &mut Context<Self>) {
        match autoclean::Settings::change(change) {
            Ok(rules) => {
                if let Some(background) = &mut self.background {
                    background.rules = Ok(rules);
                }
                self.schedule(Task::AutoClean, cx);
            }
            Err(error) => self.model.update(cx, |model, cx| {
                model.fail(Some(error));
                cx.notify();
            }),
        }
        cx.notify();
    }

    fn change(&mut self, change: impl FnOnce(&mut Preferences) -> Result<()>, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            if let Err(error) = model.change_preferences(change, cx) {
                model.fail(Some(error));
                cx.notify();
            }
        });
    }

    fn field(&self, list: FolderList) -> &Entity<Field> {
        if list == FolderList::Protected { &self.protected } else { &self.excluded }
    }

    fn add_typed(&mut self, list: FolderList, cx: &mut Context<Self>) {
        let typed = self.field(list).read(cx).text().trim().to_owned();
        if typed.is_empty() {
            return;
        }
        let path = match typed.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("{}{rest}", paths::home()),
            _ => typed,
        };
        if self.add(list, vec![paths::normalize_separators(&path).into_owned()], cx) {
            self.field(list).clone().update(cx, |field, cx| field.set_text("", cx));
        }
    }

    /// A name that isn't a folder would protect nothing without saying so:
    /// the core refuses those.
    fn add(&mut self, list: FolderList, folders: Vec<String>, cx: &mut Context<Self>) -> bool {
        let result = self.model.update(cx, |model, cx| {
            model.change_preferences(|p| folders.iter().try_for_each(|folder| p.add_folder(list, folder)), cx)
        });
        self.problem = result.err().map(|error| (list, error.to_string()));
        cx.notify();
        self.problem.is_none()
    }

    fn browse(&mut self, list: FolderList, cx: &mut Context<Self>) {
        let options =
            PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Choose".into()) };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let result = chosen.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(folders))) => {
                    let folders = folders.iter().filter_map(|p| paths::from_native(p)).collect();
                    this.add(list, folders, cx);
                }
                // Desktops without a file dialog still have the text field.
                Ok(Err(_)) => {
                    let text = "This desktop has no folder dialog. Type or paste the folder instead.";
                    this.problem = Some((list, text.into()));
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    fn folders(
        &self,
        list: FolderList,
        title: &'static str,
        note: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = theme(cx);
        let mut preferences = self.model.read(cx).preferences.clone();
        let folders = std::mem::take(preferences.folders(list));
        let mut rows = surface(cx).px_4().py_1();
        for folder in &folders {
            let removed = folder.clone();
            let remove = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.change(|p| p.remove_folder(list, &removed), cx);
            });
            rows = rows
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_1()
                        .child(icon(if list == FolderList::Protected { "lock" } else { "eye" }, 16., t.quiet))
                        .child(div().flex_1().min_w_0().truncate().child(text::path(folder)))
                        .child(
                            Button::new(
                                gpui::ElementId::Name(format!("remove-{}-{folder}", key(list)).into()),
                                "Remove from the List",
                            )
                            .icon_only("x")
                            .on_click(remove),
                        ),
                )
                .child(hairline(cx));
        }
        let problem = self.problem.as_ref().filter(|(l, _)| *l == list).map(|(_, text)| text.clone());
        let add = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .py_2()
            .child(div().flex_1().min_w(px(200.)).child(self.field(list).clone()))
            .child(
                Button::new(gpui::ElementId::Name(format!("add-{}", key(list)).into()), "Add")
                    .on_click(cx.listener(move |this, _, _, cx| this.add_typed(list, cx))),
            )
            .child(
                Button::new(gpui::ElementId::Name(format!("browse-{}", key(list)).into()), "Choose…")
                    .on_click(cx.listener(move |this, _, _, cx| this.browse(list, cx))),
            );
        section(
            title,
            note,
            rows.child(add).children(problem.map(|text| div().pb_2().text_sm().text_color(t.hazard).child(text))),
            cx,
        )
    }

    /// A number with a button to each side.
    fn stepper(
        &self,
        id: &'static str,
        value: String,
        cx: &mut Context<Self>,
        change: fn(&mut Preferences, bool),
    ) -> impl IntoElement + use<> {
        let step = |up: bool, name: &str, icon: &'static str| {
            Button::new(gpui::ElementId::Name(format!("{id}-{name}").into()), name.to_owned()).icon_only(icon).on_click(
                cx.listener(move |this, _, _, cx| {
                    let edit = |p: &mut Preferences| {
                        change(p, up);
                        Ok(())
                    };
                    this.change(edit, cx);
                }),
            )
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .child(step(false, "Less", "minus"))
            .child(tabular(div().min_w(px(84.)).text_center().font_weight(FontWeight::MEDIUM).child(value)))
            .child(step(true, "More", "plus"))
    }

    fn auto_clean(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = "Clean on its own";
        let note = "Build folders of projects nobody has touched for a while. Only kinds you turn on.";
        let rules = match self.background.as_ref().map(|b| &b.rules) {
            None => return section(title, note, surface(cx).p_4().child(quiet("Reading the rules…", cx)), cx),
            Some(Err(error)) => return section(title, note, surface(cx).p_4().child(quiet(error.clone(), cx)), cx),
            Some(Ok(rules)) => rules,
        };
        let model = self.model.read(cx);
        let here: HashSet<ArtifactKind> = model.list().iter().filter_map(|s| s.found.kind).collect();
        let is_shown = |rule: &&Rule| self.shows_all_kinds || rule.enabled || here.contains(&rule.kind);
        let shown: Vec<Rule> = rules.rules.iter().filter(is_shown).cloned().collect();
        let hidden = rules.rules.len() - shown.len();
        let last = self.background.as_ref().and_then(|b| b.last.as_ref()).filter(|r| !r.dry_run).map(|run| {
            let count = text::plural(run.cleaned().count(), "folder");
            format!(" Last run {}: {count}, {}.", dates::ago(run.date), format::bytes(run.cleaned_bytes()))
        });
        let is_scheduled = self.background.as_ref().is_some_and(|b| b.cleans_daily);
        let daily = if rules.background && !is_scheduled {
            "It isn't scheduled: this computer's scheduler didn't take it.".to_owned()
        } else {
            let last = last.unwrap_or_default();
            format!(
                "Around 12:30, started by the system's scheduler, with a notification when it cleaned something.{last}"
            )
        };
        let entity = cx.entity();
        let run_daily = switch("auto-clean", "Run every day", rules.background, cx, move |on, _, cx| {
            entity.update(cx, |this, cx| this.change_rules(|rules| rules.background = on, cx));
        });
        let any = rules.any_enabled();
        let run_daily = if any || rules.background {
            run_daily.into_any_element()
        } else {
            quiet("Turn on a kind first", cx).into_any_element()
        };
        let is_busy = model.job.is_some();
        let run_now = Button::new("run-now", "See What's Due…")
            .disabled(is_busy)
            .on_click(cx.listener(|this, _, _, cx| this.run_now(cx)))
            .into_any_element();
        let mut list = surface(cx).px_4().child(setting("Run every day", &daily, run_daily, cx)).when(any, |this| {
            let note = "Lists the folders first, and cleans them only after you say yes.";
            this.child(hairline(cx)).child(setting("Run now", note, run_now, cx))
        });
        for rule in &shown {
            list = list.child(hairline(cx)).child(self.rule(rule, cx));
        }
        if hidden > 0 || self.shows_all_kinds {
            let label =
                if self.shows_all_kinds { "Show Fewer Kinds".into() } else { format!("Show {hidden} More Kinds") };
            let toggle = Button::new("all-kinds", label).link().on_click(cx.listener(|this, _, _, cx| {
                this.shows_all_kinds = !this.shows_all_kinds;
                cx.notify();
            }));
            list = list.child(hairline(cx)).child(div().flex().py_2().child(toggle));
        }
        section(title, note, list, cx)
    }

    /// Shows what the rules would clean now, and cleans that after a yes.
    fn run_now(&mut self, cx: &mut Context<Self>) {
        const TITLE: &str = "Looking for what's due";
        let (cancel, this) = (CancelFlag::new(), cx.weak_entity());
        let look = move |model: &mut Ballast, result: Result<Run>, cx: &mut Context<Ballast>| {
            let run = match result {
                Ok(found) => found,
                Err(error) => return model.fail(Some(error)),
            };
            let Some(asked) = due::question(&run) else {
                model.notice = Some("Nothing is due: no project was left alone for long enough.".into());
                return;
            };
            let clean = move |model: &mut Ballast, cx: &mut Context<Ballast>| {
                let task = move |_: &(dyn Fn(Progress) + Sync)| Ok((tools::clean_due(&run)?, engine::reload()?));
                model.begin(Work::Change, "Cleaning by your rules", None, cx, task, move |model, result, cx| {
                    match result {
                        Ok((run, loaded)) => {
                            model.notice = Some(due::result(&run));
                            model.take(loaded);
                        }
                        Err(error) => model.fail(Some(error)),
                    }
                    cx.emit(Event::IndexChanged);
                    let _ = this.update(cx, |this, cx| this.read(cx));
                });
            };
            let question = Question {
                title: asked.title,
                text: asked.lines,
                confirm: asked.confirm,
                is_irreversible: asked.is_irreversible,
                action: Box::new(clean),
            };
            model.show(question, cx);
        };
        self.model.update(cx, |model, cx| {
            let stop = Some(cancel.clone());
            let task = move |report: &(dyn Fn(Progress) + Sync)| {
                tools::due(&|status| report(Progress::of(status, None)), cancel)
            };
            model.begin(Work::Read, TITLE, stop, cx, task, look);
        });
    }

    fn rule(&self, rule: &Rule, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let kind = rule.kind;
        let entity = cx.entity();
        let on = switch(kind.key(), kind.title(), rule.enabled, cx, move |on, _, cx| {
            entity.update(cx, |this, cx| this.change_rules(|rules| rules.rule_mut(kind).enabled = on, cx));
        });
        let step = |up: bool, name: &str, icon: &'static str| {
            let days = stepped(&DAY_CHOICES, rule.days, up);
            Button::new(gpui::ElementId::Name(format!("{}-{name}", kind.key()).into()), name.to_owned())
                .icon_only(icon)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_rules(|rules| rules.rule_mut(kind).days = days, cx);
                }))
        };
        let after = div()
            .flex()
            .flex_none()
            .items_center()
            .child(step(false, "Sooner", "minus"))
            .child(
                tabular(quiet(format!("after {}", text::plural(rule.days as usize, "day")), cx))
                    .w(px(96.))
                    .text_center(),
            )
            .child(step(true, "Later", "plus"));
        // Only set at a terminal, where it takes typing the kind's name.
        let to_trash = rule.permanent.then(|| {
            Button::new(gpui::ElementId::Name(format!("{}-trash", kind.key()).into()), "Use the Trash").on_click(
                cx.listener(move |this, _, _, cx| {
                    this.change_rules(|rules| rules.rule_mut(kind).permanent = false, cx);
                }),
            )
        });
        let back = format!("Back with {}.{}", kind.rebuild(), if rule.permanent { " Deleted for good." } else { "" });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .py_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(kind.title()))
                    .child(quiet(back, cx)),
            )
            .children(to_trash)
            .when(rule.enabled, |this| this.child(after))
            .child(on)
    }

    fn choose(&mut self, appearance: Appearance, window: &Window, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            model.saved.appearance = appearance;
            model.save(cx);
        });
        Theme::apply(appearance, window.appearance(), cx);
    }
}

/// The numbers the command line takes too.
const MONTHS: [i64; 4] = [3, 6, 12, 24];
const GIGABYTES: [i64; 5] = [5, 10, 20, 50, 100];

/// The next step up or down, from whatever was saved.
fn stepped(steps: &[i64], value: i64, up: bool) -> i64 {
    let next = if up { steps.iter().find(|s| **s > value) } else { steps.iter().rev().find(|s| **s < value) };
    next.copied().unwrap_or(value)
}

fn setting(title: &str, note: &str, control: AnyElement, cx: &App) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_4()
        .py_3()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(title.to_owned()))
                .when(!note.is_empty(), |this| this.child(quiet(note.to_owned(), cx))),
        )
        .child(control)
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let (preferences, appearance) = (model.preferences.clone(), model.saved.appearance);
        let months = preferences.stale_months;
        let months =
            if months % 12 == 0 { text::plural((months / 12) as usize, "year") } else { format!("{months} months") };
        let looks = Appearance::ALL.map(|choice| {
            Button::new(choice.title(), choice.title())
                .chosen(choice == appearance)
                .on_click(cx.listener(move |this, _, window, cx| this.choose(choice, window, cx)))
        });
        let stale = self.stepper("stale", months, cx, |p, up| p.stale_months = stepped(&MONTHS, p.stale_months, up));
        let threshold = format::bytes(preferences.low_space_threshold());
        let low = self.stepper("low-space", threshold, cx, |p, up| {
            p.low_space_threshold_gb = stepped(&GIGABYTES, p.low_space_threshold_gb, up);
        });
        let entity = cx.entity();
        let warn = switch("warn", "Warn when space runs low", preferences.low_space_alert, cx, move |on, _, cx| {
            entity.update(cx, |this, cx| {
                let edit = |p: &mut Preferences| {
                    p.low_space_alert = on;
                    Ok(())
                };
                this.change(edit, cx);
                this.schedule(Task::SpaceCheck, cx);
            });
        });
        let checks_space = self.background.as_ref().is_some_and(|b| b.checks_space);
        let check_hourly = Button::new("check-hourly", "Turn On")
            .on_click(cx.listener(|this, _, _, cx| this.schedule(Task::SpaceCheck, cx)))
            .into_any_element();
        let hourly = if checks_space { quiet("On", cx).into_any_element() } else { check_hourly };
        let about = format!(
            "Ballast {} · free software under the GNU AGPL 3.0 · its files are in {}",
            env!("CARGO_PKG_VERSION"),
            text::path(paths::support_dir())
        );
        let content = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(self.folders(
                FolderList::Protected,
                "Protected folders",
                "Never cleaned, nor anything inside them, and a folder that holds one stays too. Checked again at the moment of cleaning.",
                cx,
            ))
            .child(self.folders(
                FolderList::Excluded,
                "Excluded folders",
                "Not measured, so their space isn't counted anywhere. Takes effect with the next scan.",
                cx,
            ))
            .child(section(
                "Suggestions",
                "",
                surface(cx).px_4().child(setting(
                    "Suggest folders untouched for",
                    "Big folders where nothing has changed for this long are listed for you to look at. They're never ticked for you.",
                    stale.into_any_element(),
                    cx,
                )),
                cx,
            ))
            .child(section(
                "Free space",
                "",
                surface(cx)
                    .px_4()
                    .child(setting(
                        "Warn when space runs low",
                        "On Home, whenever Ballast is open.",
                        warn.into_any_element(),
                        cx,
                    ))
                    .when(preferences.low_space_alert, |this| {
                        this.child(hairline(cx)).child(setting("Below", "", low.into_any_element(), cx)).child(hairline(cx)).child(
                            setting(
                                "Also while Ballast is closed",
                                "The system's scheduler looks at free space once an hour and shows a notification. Nothing of Ballast stays running.",
                                hourly,
                                cx,
                            ),
                        )
                    }),
                cx,
            ))
            .child(self.auto_clean(cx))
            .child(section(
                "Appearance",
                "",
                surface(cx).p_3().child(div().flex().flex_wrap().gap_1().children(looks)),
                cx,
            ))
            .child(quiet(about, cx).px_1());
        ui::page("settings", &self.scroll, content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_from_any_saved_value_and_stops_at_the_ends() {
        assert_eq!([stepped(&MONTHS, 6, true), stepped(&MONTHS, 6, false)], [12, 3]);
        assert_eq!([stepped(&GIGABYTES, 37, true), stepped(&GIGABYTES, 37, false)], [50, 20]);
        assert_eq!([stepped(&MONTHS, 36, true), stepped(&MONTHS, 3, false)], [36, 3]);
    }
}
