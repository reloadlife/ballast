//! Snapshots other tools made, what they take, and removing them through
//! the tool that made each. Read when the page is first opened and on a
//! click.

use ballast_core::snapshots::{self, Snapshot, Step, Survey};
use ballast_core::sync::CancelFlag;
use ballast_core::{format, platform, text as words};
use gpui::{
    AnyElement, AnyView, Context, Entity, FontWeight, IntoElement, ListAlignment, ListState, ParentElement, Render,
    ScrollHandle, Styled, Task, Window, div, list, prelude::*, px,
};

use super::Page;
use crate::logic::cleanup::Tick;
use crate::logic::snapshots::{self as logic, Ticked};
use crate::logic::text::{as_administrator, command, plural};
use crate::state::{Ballast, Progress, Question, Typed, Work, read};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, hairline, icon, quiet, surface, tabular, theme, tick_box};

pub const PAGE: Page = Page {
    id: "snapshots",
    title: "Snapshots",
    icon: "camera",
    group: "Storage",
    needs_index: false,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Snapshots::new(model, cx))),
};

const TITLE: &str = "Removing snapshots";

struct Snapshots {
    model: Entity<Ballast>,
    survey: Option<Survey>,
    ticked: Ticked,
    /// The command that came with the app, for an administrator.
    command: String,
    reading: Option<Task<()>>,
    rows: ListState,
    scroll: ScrollHandle,
}

impl Snapshots {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            model,
            survey: None,
            ticked: Ticked::default(),
            command: command(),
            reading: None,
            rows: ListState::new(0, ListAlignment::Top, px(400.)),
            scroll: ScrollHandle::new(),
        };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.survey = None;
        self.ticked.clear();
        self.reading = Some(read(cx, snapshots::survey, |this, survey, cx| {
            // The first line is what stands above the list.
            this.rows.reset(survey.snapshots.len() + 1);
            this.survey = Some(survey);
            this.reading = None;
            cx.notify();
        }));
        cx.notify();
    }

    fn ask(&mut self, steps: Vec<Step>, cx: &mut Context<Self>) {
        let (this, count) = (cx.weak_entity(), logic::count(&steps));
        let typed = Typed { word: logic::word(&steps), items: logic::listed(&steps) };
        let question = Question {
            title: format!("Remove {}?", plural(count, "snapshot")),
            text: vec![
                "Each goes through the tool that made it, never to the Trash, and isn't in Ballast's History.".into(),
                "Files only a snapshot still has are gone for good.".into(),
            ],
            confirm: "Remove".into(),
            is_irreversible: true,
            typed: Some(typed),
            action: Box::new(move |model, cx| {
                let stop = CancelFlag::new();
                let flag = stop.clone();
                let task = move |report: &(dyn Fn(Progress) + Sync)| {
                    let say = |detail, fraction| {
                        report(Progress { title: TITLE.into(), detail, fraction: Some(fraction) });
                    };
                    logic::remove(&steps, &flag, say)
                };
                model.begin(Work::Change, TITLE, Some(stop), cx, task, move |model, result, cx| {
                    match result.map(|removed| logic::outcome(&removed)) {
                        Ok(Ok(text)) => model.notice = Some(text),
                        Ok(Err(text)) => model.error = Some(text),
                        Err(error) => model.fail(Some(error)),
                    }
                    let _ = this.update(cx, |this, cx| this.read(cx));
                });
            }),
        };
        self.model.update(cx, |model, cx| model.show(question, cx));
    }

    // MARK: Drawing

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_busy = self.model.read(cx).job.is_some() || self.reading.is_some();
        let count = self.survey.as_ref().map_or(0, |s| s.snapshots.len());
        let title = if count == 0 { "Snapshots".to_owned() } else { plural(count, "snapshot") };
        let can_go = self.survey.as_ref().is_some_and(|s| s.snapshots.iter().any(Snapshot::can_remove));
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w(px(240.))
                    .child(ui::heading(title))
                    .child(quiet("Files as they once were. They keep what you deleted since.", cx)),
            )
            .when(can_go, |this| {
                this.child(
                    Button::new("one-older", "Tick the Oldest")
                        .hint("Each click ticks one more, oldest first")
                        .disabled(is_busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(survey) = &this.survey {
                                this.ticked.one_older(survey);
                            }
                            cx.notify();
                        })),
                )
                .child(Button::new("untick-snapshots", "Untick All").disabled(is_busy).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.ticked.clear();
                        cx.notify();
                    }),
                ))
            })
            .child(
                Button::new("look-for-snapshots", "Look Again")
                    .icon_only("refresh-cw")
                    .disabled(is_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
            )
    }

    /// What they take, and what couldn't be looked at.
    fn above(&self, survey: &Survey, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let mut places = surface(cx).px_4();
        for (i, place) in survey.space.iter().enumerate() {
            let (figure, notes) = logic::space(place);
            let row = div()
                .flex()
                .items_start()
                .gap_3()
                .py_3()
                .child(div().pt(px(1.)).child(icon("hard-drive", 18., t.depth[3])))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!("All snapshots of {}", words::plain(&place.place))),
                        )
                        .children(notes.into_iter().map(|note| quiet(note, cx))),
                )
                .child(tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(figure)));
            places = places.when(i > 0, |this| this.child(hairline(cx))).child(row);
        }
        let mut hidden = surface(cx).p_4().gap_3();
        for (i, unread) in survey.unread.iter().enumerate() {
            let line = unread.command.as_ref().map(|c| ui::command(("unread", i), words::plain(c)));
            hidden = hidden.child(div().child(quiet(logic::unread(unread), cx)).children(line));
        }
        if !platform::is_administrator() {
            let line = as_administrator(&self.command, &["snapshots"]);
            let text = if cfg!(windows) {
                "In a Command Prompt opened as administrator, this shows all of them:"
            } else {
                "As an administrator, this shows all of them:"
            };
            hidden = hidden.child(div().child(quiet(text, cx)).child(ui::command("show-all", line)));
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .when(!survey.space.is_empty(), |this| this.child(places))
            .when(!survey.unread.is_empty(), |this| this.child(hidden))
    }

    fn row(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(survey) = &self.survey else { return div().into_any_element() };
        if at == 0 {
            let above = self.above(survey, cx);
            let has_any = !survey.space.is_empty() || !survey.unread.is_empty();
            return ui::in_column(above).when(has_any, |this| this.pb_4()).into_any_element();
        }
        let (at, count) = (at - 1, survey.snapshots.len());
        let Some(snapshot) = survey.snapshots.get(at) else { return div().into_any_element() };
        let t = theme(cx);
        let title = logic::title(snapshot);
        let turned = snapshot.clone();
        let mark = match &snapshot.kept {
            Some(_) => div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.))
                .child(icon("lock", 15., t.quiet))
                .into_any_element(),
            None => {
                let tick = if self.ticked.has(snapshot) { Tick::On } else { Tick::Off };
                let turn = cx.processor(move |this, on: bool, _, cx| {
                    this.ticked.turn(&turned, on);
                    cx.notify();
                });
                tick_box(("snapshot", at), title.clone(), tick, cx, move |on, window, cx| turn(on, window, cx))
                    .into_any_element()
            }
        };
        let line = div()
            .flex()
            .items_start()
            .gap_3()
            .px_3()
            .py_2()
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(title))
                    .child(quiet(logic::facts(snapshot), cx))
                    .children(snapshot.kept.as_ref().map(|why| quiet(format!("Stays. {}", words::plain(why)), cx))),
            )
            .children(
                snapshot
                    .bytes
                    .map(|b| tabular(div().flex_none().font_weight(FontWeight::MEDIUM).child(format::bytes(b)))),
            );
        ui::in_column(
            div()
                .bg(t.shoal)
                .when(at == 0, |this| this.rounded_t(px(8.)))
                .when(at + 1 == count, |this| this.rounded_b(px(8.)))
                .when(at > 0, |this| this.child(hairline(cx)))
                .child(line),
        )
        .into_any_element()
    }

    fn footer(&self, survey: &Survey, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_busy = self.model.read(cx).job.is_some();
        let steps = self.ticked.steps(survey).unwrap_or_default();
        let count = logic::count(&steps);
        let text = match (count, logic::bytes(&steps)) {
            (0, _) => "Nothing ticked".to_owned(),
            (_, Some(bytes)) => format!("{}, {}", plural(count, "snapshot"), format::bytes(bytes)),
            (_, None) => plural(count, "snapshot"),
        };
        let by_hand = snapshots::need_administrator(&steps).then(|| logic::by_hand(&self.command, &steps));
        let go = Button::new("remove-snapshots", "Remove…")
            .primary()
            .disabled(count == 0 || is_busy)
            .on_click(cx.listener(move |this, _, _, cx| this.ask(steps.clone(), cx)));
        let line = div()
            .flex()
            .items_center()
            .gap_3()
            .child(tabular(div().flex_1().text_lg().font_weight(FontWeight::SEMIBOLD).child(text)));
        let content = match by_hand {
            None => line.child(go),
            Some(command) => {
                let text = if cfg!(windows) {
                    "Only an administrator may remove these, in a Command Prompt opened as one:"
                } else {
                    "Only an administrator may remove these. In a terminal, it asks before it does:"
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(line)
                    .child(quiet(text, cx))
                    .child(ui::command("by-hand", command))
            }
        };
        ui::in_column(content).py_3().border_t_1().border_color(theme(cx).contour)
    }
}

impl Render for Snapshots {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let head = self.head(cx);
        let job = self.model.read(cx).job.as_ref().filter(|j| j.title == TITLE);
        let instead = match (job, &self.survey) {
            (Some(job), _) => Some(ui::working(job, self.model.clone(), cx)),
            (None, None) => Some(surface(cx).p_4().child(quiet("Asking the tools that make them…", cx))),
            (None, Some(survey)) if survey.snapshots.is_empty() && survey.unread.is_empty() => {
                let text = "Ballast looks for those of Snapper, Timeshift, ZFS and Btrfs, and for Windows' restore points and shadow copies.";
                Some(surface(cx).child(ui::empty("camera", "There are no snapshots", text, None, cx)))
            }
            _ => None,
        };
        if let Some(instead) = instead {
            return ui::page("snapshots", &self.scroll, div().flex().flex_col().gap_6().child(head).child(instead));
        }
        let footer = self
            .survey
            .as_ref()
            .filter(|s| s.snapshots.iter().any(Snapshot::can_remove))
            .map(|survey| self.footer(survey, cx));
        let entity = cx.entity();
        let rows = list(self.rows.clone(), move |at, _, cx| entity.update(cx, |this, cx| this.row(at, cx)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::in_column(head).pt_6().pb_4())
            .child(div().relative().flex_1().min_h_0().child(rows.size_full()).child(scrollbar(self.rows.clone())))
            .children(footer)
    }
}
