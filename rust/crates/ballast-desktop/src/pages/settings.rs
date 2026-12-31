//! What's never cleaned, what isn't measured, and when to warn.

use ballast_core::preferences::Preferences;
use ballast_core::{format, paths};
use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, Entity, FontWeight, IntoElement, ParentElement, PathPromptOptions,
    Render, ScrollHandle, Styled, Window, div, prelude::*, px,
};

use super::Page;
use crate::logic::saved::Appearance;
use crate::logic::text;
use crate::state::Ballast;
use crate::ui::input::{Field, FieldEvent};
use crate::ui::{self, Button, Theme, hairline, icon, quiet, surface, switch, tabular, theme};

pub const PAGE: Page = Page {
    id: "settings",
    title: "Settings",
    icon: "settings",
    group: "Ballast",
    needs_index: false,
    badge: |_| 0,
    open: |model, window, cx| AnyView::from(cx.new(|cx| Settings::new(model, window, cx))),
};

#[derive(Clone, Copy, PartialEq)]
enum List {
    Protected,
    Excluded,
}

impl List {
    fn of(self, preferences: &mut Preferences) -> &mut Vec<String> {
        match self {
            Self::Protected => &mut preferences.protected_folders,
            Self::Excluded => &mut preferences.excluded_folders,
        }
    }
    fn key(self) -> &'static str {
        if self == Self::Protected { "protected" } else { "excluded" }
    }
}

struct Settings {
    model: Entity<Ballast>,
    protected: Entity<Field>,
    excluded: Entity<Field>,
    /// Why a typed folder wasn't added.
    problem: Option<(List, String)>,
    scroll: ScrollHandle,
}

impl Settings {
    fn new(model: Entity<Ballast>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        let field = |list: List, cx: &mut Context<Self>| {
            let field = cx.new(|cx| Field::new("Type or paste a folder", Some("folder"), cx));
            cx.subscribe(&field, move |this: &mut Self, _, event, cx| match event {
                FieldEvent::Submitted => this.add_typed(list, cx),
                FieldEvent::Changed => this.problem = None,
            })
            .detach();
            field
        };
        let (protected, excluded) = (field(List::Protected, cx), field(List::Excluded, cx));
        Self { model, protected, excluded, problem: None, scroll: ScrollHandle::new() }
    }

    fn field(&self, list: List) -> &Entity<Field> {
        if list == List::Protected { &self.protected } else { &self.excluded }
    }

    fn add_typed(&mut self, list: List, cx: &mut Context<Self>) {
        let typed = self.field(list).read(cx).text().trim().to_owned();
        if typed.is_empty() {
            return;
        }
        let path = match typed.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("{}{rest}", paths::home()),
            _ => typed,
        };
        // A name that isn't a folder would protect nothing without saying so.
        if !paths::native(&paths::normalize_separators(&path)).is_dir() {
            self.problem = Some((list, format!("There's no folder at {path}.")));
            return cx.notify();
        }
        self.add(list, vec![path], cx);
        self.field(list).clone().update(cx, |field, cx| field.set_text("", cx));
    }

    fn add(&mut self, list: List, folders: Vec<String>, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            model.change_preferences(
                |preferences| {
                    let saved = list.of(preferences);
                    for folder in folders {
                        let folder = Preferences::normalized(&folder);
                        if !saved.contains(&folder) {
                            saved.push(folder);
                        }
                    }
                },
                cx,
            );
        });
    }

    fn browse(&mut self, list: List, cx: &mut Context<Self>) {
        let options =
            PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Choose".into()) };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let result = chosen.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(folders))) => {
                    this.add(list, folders.iter().filter_map(|p| paths::from_native(p)).collect(), cx);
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

    fn folders(&self, list: List, title: &'static str, note: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let mut preferences = self.model.read(cx).preferences.clone();
        let folders = std::mem::take(list.of(&mut preferences));
        let mut rows = surface(cx).px_4().py_1();
        for folder in &folders {
            let removed = folder.clone();
            let remove = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.model.update(cx, |model, cx| {
                    model.change_preferences(|p| list.of(p).retain(|f| *f != removed), cx);
                });
            });
            rows = rows
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_1()
                        .child(icon(if list == List::Protected { "lock" } else { "eye" }, 16., t.quiet))
                        .child(div().flex_1().min_w_0().truncate().child(text::path(folder)))
                        .child(
                            Button::new(
                                gpui::ElementId::Name(format!("remove-{}-{folder}", list.key()).into()),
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
                Button::new(gpui::ElementId::Name(format!("add-{}", list.key()).into()), "Add")
                    .on_click(cx.listener(move |this, _, _, cx| this.add_typed(list, cx))),
            )
            .child(
                Button::new(gpui::ElementId::Name(format!("browse-{}", list.key()).into()), "Choose…")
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
                    this.model.update(cx, |model, cx| model.change_preferences(|p| change(p, up), cx));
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

    fn choose(&mut self, appearance: Appearance, window: &Window, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            model.saved.appearance = appearance;
            model.save(cx);
        });
        Theme::apply(appearance, window.appearance(), cx);
    }
}

const MONTHS: [i64; 5] = [3, 6, 12, 24, 36];
const GIGABYTES: [i64; 9] = [5, 10, 15, 20, 30, 50, 75, 100, 200];

/// The next step up or down, from whatever was saved.
fn stepped(steps: &[i64], value: i64, up: bool) -> i64 {
    let next = if up { steps.iter().find(|s| **s > value) } else { steps.iter().rev().find(|s| **s < value) };
    next.copied().unwrap_or(value)
}

fn section(title: &'static str, note: &str, content: impl IntoElement, cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .px_1()
                .child(ui::heading(title))
                .when(!note.is_empty(), |this| this.child(quiet(note.to_owned(), cx))),
        )
        .child(content)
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
        let entity = self.model.clone();
        let warn = switch("warn", "Warn when space runs low", preferences.low_space_alert, cx, move |on, _, cx| {
            entity.update(cx, |model, cx| model.change_preferences(|p| p.low_space_alert = on, cx));
        });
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
                List::Protected,
                "Protected folders",
                "Never cleaned, nor anything inside them, and a folder that holds one stays too. Checked again at the moment of cleaning.",
                cx,
            ))
            .child(self.folders(
                List::Excluded,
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
                        "On Home, whenever Ballast is open. Nothing runs in the background.",
                        warn.into_any_element(),
                        cx,
                    ))
                    .when(preferences.low_space_alert, |this| {
                        this.child(hairline(cx)).child(setting("Below", "", low.into_any_element(), cx))
                    }),
                cx,
            ))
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
        assert_eq!([stepped(&GIGABYTES, 37, true), stepped(&GIGABYTES, 37, false)], [50, 30]);
        assert_eq!([stepped(&MONTHS, 36, true), stepped(&MONTHS, 3, false)], [36, 3]);
    }
}
