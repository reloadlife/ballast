//! What the computer is busy with, while this page is open and the window is
//! in front. Nothing is measured otherwise.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ballast_core::monitor::groups::{Group, Severity};
use ballast_core::monitor::history::{Event as NotedEvent, History, Range};
use ballast_core::monitor::snapshot::{Pressure, Snapshot};
use ballast_core::monitor::stop::{self, Action};
use ballast_core::monitor::thermal::Thermals;
use ballast_core::monitor::{Monitor, missing_sensors, text as words};
use ballast_core::sync::unix_now;
use ballast_core::{dates, format};
use gpui::{
    AnyElement, AnyView, App, ClipboardItem, Context, Entity, FontWeight, IntoElement, ParentElement, PathBuilder,
    Render, ScrollHandle, Styled, Task, Window, canvas, div, point, prelude::*, px, relative,
};

use super::Page;
use crate::logic::performance::{self, Sort, Trail, busiest, points};
use crate::logic::text::{self, plural};
use crate::state::{Ballast, Question, read};
use crate::ui::{self, Button, HERO, hairline, icon, quiet, section, surface, tabular, theme};

pub const PAGE: Page = Page {
    id: "performance",
    title: "Performance",
    icon: "activity",
    group: "This Computer",
    needs_index: false,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Performance::new(model, cx))),
};

const PAUSE: Duration = Duration::from_secs(2);
/// The first sample has nothing to compare with.
const FIRST: Duration = Duration::from_millis(400);
const LISTED: usize = 30;
/// Wide enough for the buttons at the end of a row.
const ACTIONS: gpui::Pixels = px(88.);

/// Measures, and notes it in the history the command line reads too: that's
/// how load that lasts is told from a spike. It writes once in a while.
struct Watch {
    monitor: Monitor,
    history: History,
}

impl Watch {
    fn sample(&mut self, notes: bool) -> Snapshot {
        let now = self.monitor.sample();
        if notes {
            // Without a history the figures are as good.
            let _ = self.history.record(&now);
        }
        now
    }
}

struct Performance {
    model: Entity<Ballast>,
    watch: Arc<Mutex<Watch>>,
    /// What stood out lately, the newest first.
    events: Vec<NotedEvent>,
    now: Option<Snapshot>,
    trail: Trail,
    sort: Sort,
    watching: Option<Task<()>>,
    scroll: ScrollHandle,
}

impl Performance {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |this, _, cx| this.watch(cx)).detach();
        let mut this = Self {
            model,
            watch: Arc::new(Mutex::new(Watch { monitor: Monitor::new(), history: History::default() })),
            events: Vec::new(),
            now: None,
            trail: Trail::default(),
            sort: Sort::Processor,
            watching: None,
            scroll: ScrollHandle::new(),
        };
        this.watch(cx);
        this
    }

    /// Starts or stops measuring, as the page comes and goes.
    fn watch(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let is_seen = model.is_active && model.current == PAGE.id;
        if is_seen == self.watching.is_some() {
            return;
        }
        cx.notify();
        if !is_seen {
            self.watching = None;
            let watch = self.watch.clone();
            let save = move || watch.lock().map(|mut w| w.history.flush().is_ok()).is_ok();
            cx.background_executor().spawn(async move { save() }).detach();
            return;
        }
        read(
            cx,
            || History::default().events(Range::Day, 10, unix_now()).unwrap_or_default(),
            |this, events, cx| {
                this.events = events;
                cx.notify();
            },
        )
        .detach();
        let watch = self.watch.clone();
        self.watching = Some(cx.spawn(async move |this, cx| {
            let mut is_first = true;
            loop {
                let watch = watch.clone();
                let sample =
                    cx.background_executor().spawn(async move { watch.lock().ok().map(|mut w| w.sample(!is_first)) });
                let Some(sample) = sample.await else { return };
                if !is_first {
                    let seen = this.update(cx, |this, cx| {
                        this.trail.add(&sample);
                        this.now = Some(sample);
                        cx.notify();
                    });
                    if seen.is_err() {
                        return;
                    }
                }
                cx.background_executor().timer(if is_first { FIRST } else { PAUSE }).await;
                is_first = false;
            }
        }));
    }

    fn ask(&mut self, group: Group, action: Action, cx: &mut Context<Self>) {
        let is_forced = action == Action::Force;
        let name = group.name.clone();
        let program = group.processes.iter().find(|p| p.pid == group.primary).map(|p| text::path(&p.program.path));
        let which = format!("{} · process {}", program.unwrap_or_default(), group.primary);
        let question = Question {
            title: if is_forced { format!("Force {name} to quit?") } else { format!("Quit {name}?") },
            text: vec![
                if is_forced {
                    "It ends at once, and what isn't saved in it is lost.".into()
                } else {
                    "It's asked to close, so it can save first. If it doesn't close, you can force it.".into()
                },
                // Several can have one name.
                which,
            ],
            confirm: if is_forced { "Force Quit".into() } else { "Quit".into() },
            is_irreversible: is_forced,
            action: Box::new(move |model, cx| {
                let results = stop::targets(&group).into_iter().map(|process| stop::act(process, action));
                if let Some(error) = results.filter_map(Result::err).next() {
                    model.fail(Some(error));
                }
                cx.notify();
            }),
        };
        self.model.update(cx, |model, cx| model.show(question, cx));
    }

    fn tiles(&self, now: &Snapshot, cx: &App) -> impl IntoElement + use<> {
        let t = theme(cx);
        let (memory, cpu) = (&now.memory, &now.cpu);
        let cores = plural(cpu.per_core.len(), "core");
        let load = cpu.load.map_or(cores.clone(), |[one, ..]| format!("{cores} · load {one:.1}"));
        let pressure = match memory.pressure {
            Pressure::Normal => format!("{} of {}", words::memory(memory.used), words::memory(memory.total)),
            other => format!(
                "{} of {} · pressure {}",
                words::memory(memory.used),
                words::memory(memory.total),
                other.title().to_lowercase()
            ),
        };
        let mut small: Vec<(&str, String, String)> = vec![
            (
                "Disk",
                format!("{} read", words::rate(now.disk.read)),
                format!("{} written", words::rate(now.disk.write)),
            ),
            (
                "Network",
                format!("{} down", words::rate(now.network.down)),
                format!("{} up", words::rate(now.network.up)),
            ),
        ];
        if memory.swap_total > 0 {
            small.push(("Swap", words::memory(memory.swap_used), format!("of {}", words::memory(memory.swap_total))));
        }
        if let Some(gpu) = now.gpu {
            small.push(("Graphics", format!("{:.0}%", gpu * 100.), String::new()));
        }
        if let Some(celsius) = now.thermals.cpu() {
            small.push(("Processor heat", format!("{celsius:.0} °C"), String::new()));
        }
        if let Some(battery) = now.battery {
            let state = match (battery.charging, battery.plugged_in, battery.minutes_left) {
                (true, ..) => "charging".to_owned(),
                (_, true, _) => "plugged in".into(),
                (.., Some(minutes)) => format!("{} left", words::uptime(minutes as f64 * 60.)),
                _ => "on battery".into(),
            };
            small.push(("Battery", format!("{}%", battery.percent), state));
        }
        small.push(("Running for", words::uptime(now.uptime), String::new()));
        let small = small.into_iter().map(|(name, first, second)| {
            div()
                .min_w(px(130.))
                .child(quiet(name, cx))
                .child(tabular(div().font_weight(FontWeight::MEDIUM).child(first)))
                .when(!second.is_empty(), |this| this.child(tabular(quiet(second, cx))))
        });
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_4()
                    .child(tile("Processor", format!("{}%", cpu.percent()), load, &self.trail.cpu, cx))
                    .child(tile("Memory", format!("{}%", memory.percent()), pressure, &self.trail.memory, cx)),
            )
            .child(cores_strip(&cpu.per_core, cx))
            .child(surface(cx).p_4().child(div().flex().flex_wrap().gap_x_6().gap_y_3().children(small)))
            .text_color(t.text)
    }

    fn culprits(&self, now: &Snapshot, cx: &App) -> Option<impl IntoElement + use<>> {
        if now.culprits.is_empty() {
            return None;
        }
        let t = theme(cx);
        let mut list = surface(cx).px_4();
        for (i, culprit) in now.culprits.iter().take(5).enumerate() {
            let color = if culprit.severity == Severity::Critical { t.hazard } else { t.caution };
            list = list.when(i > 0, |this| this.child(hairline(cx))).child(
                div().flex().items_center().gap_3().py_2().child(icon("triangle-alert", 17., color)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::MEDIUM).truncate().child(culprit.group.name.clone()))
                        .child(quiet(culprit.summary.clone(), cx)),
                ),
            );
        }
        Some(section("Slowing it down", "", list, cx))
    }

    fn lately(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        if self.events.is_empty() {
            return None;
        }
        let mut list = surface(cx).px_4();
        for (i, event) in self.events.iter().enumerate() {
            list = list.when(i > 0, |this| this.child(hairline(cx))).child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py_2()
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(event.app.clone()))
                    .child(tabular(quiet(event.summary.clone(), cx)).flex_none())
                    .child(quiet(dates::ago(event.at), cx).flex_none().w(px(120.)).text_right()),
            );
        }
        Some(section("Stood out in the last 24 hours", "While this page or another monitor was watching.", list, cx))
    }

    fn apps(&self, now: &Snapshot, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut list = surface(cx).px_4().py_1();
        for (i, at) in busiest(&now.groups, self.sort, LISTED).into_iter().enumerate() {
            let row = self.app(&now.groups[at], cx);
            list = list.when(i > 0, |this| this.child(hairline(cx))).child(row);
        }
        let sorts = [(Sort::Processor, "By Processor"), (Sort::Memory, "By Memory")].map(|(sort, title)| {
            Button::new(title, title).chosen(self.sort == sort).on_click(cx.listener(move |this, _, _, cx| {
                this.sort = sort;
                cx.notify();
            }))
        });
        let shown = now.groups.len().min(LISTED);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.))
                            .child(ui::heading("Apps"))
                            .child(quiet(format!("The {shown} busiest, with their helpers. 100% is one core."), cx)),
                    )
                    .child(div().flex().gap_1().children(sorts)),
            )
            .child(list)
    }

    fn app(&self, group: &Group, cx: &mut Context<Self>) -> AnyElement {
        let count = group.processes.len();
        let id = |what: &str| gpui::ElementId::Name(format!("{what}:{}", group.id).into());
        let (quit, force) = (group.clone(), group.clone());
        let figure = |text: String, width: f32| {
            tabular(div().flex_none().w(px(width)).text_right().font_weight(FontWeight::MEDIUM).child(text))
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .h(px(38.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(group.name.clone()))
                    .when(count > 1, |this| this.child(quiet(format!("×{count}"), cx).flex_none())),
            )
            .child(figure(format!("{:.1}%", group.cpu), 64.))
            .child(figure(words::memory(group.memory), 72.))
            .child(if group.can_stop {
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .w(ACTIONS)
                    .child(
                        Button::new(id("quit"), "Quit…")
                            .link()
                            .on_click(cx.listener(move |this, _, _, cx| this.ask(quit.clone(), Action::Quit, cx))),
                    )
                    .child(
                        Button::new(id("force"), "Force Quit…")
                            .icon_only("x")
                            .on_click(cx.listener(move |this, _, _, cx| this.ask(force.clone(), Action::Force, cx))),
                    )
                    .into_any_element()
            } else {
                // Part of the system, or another account's.
                div().w(ACTIONS).flex_none().into_any_element()
            })
            .into_any_element()
    }
}

/// A figure, and how it got there over the last two minutes.
fn tile(name: &'static str, figure: String, note: String, trail: &VecDeque<f32>, cx: &App) -> impl IntoElement + use<> {
    let t = theme(cx);
    let trail = trail.clone();
    let (line, area) = (t.depth[3], t.depth[0]);
    surface(cx)
        .flex_1()
        .min_w(px(260.))
        .p_4()
        .gap_1()
        .child(quiet(name, cx))
        .child(
            tabular(div().font_family(HERO).font_weight(FontWeight::BOLD).text_size(px(48.)).line_height(px(48.)))
                .child(figure),
        )
        .child(tabular(quiet(note, cx)))
        .child(
            div().mt_2().h(px(48.)).w_full().border_b_1().border_color(t.contour).child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                        let points = points(&trail, width, height - 2.);
                        let (Some(first), Some(last)) = (points.first(), points.last()) else { return };
                        let at = |(x, y): (f32, f32)| bounds.origin + point(px(x), px(y + 1.));
                        let mut fill = PathBuilder::fill();
                        fill.move_to(at((first.0, height)));
                        points.iter().for_each(|p| fill.line_to(at(*p)));
                        fill.line_to(at((last.0, height)));
                        fill.close();
                        let mut stroke = PathBuilder::stroke(px(1.5));
                        stroke.move_to(at(*first));
                        points[1..].iter().for_each(|p| stroke.line_to(at(*p)));
                        for (path, color) in [(fill, area), (stroke, line)] {
                            if let Ok(path) = path.build() {
                                window.paint_path(path, color);
                            }
                        }
                    },
                )
                .size_full(),
            ),
        )
}

/// Every sensor and fan. Holding a fan stays with the command line, which
/// needs an administrator and gives it back however it ends.
fn heat(now: &Thermals, cx: &App) -> impl IntoElement + use<> {
    let t = theme(cx);
    let mut list = surface(cx).px_4();
    let mut is_first = true;
    let mut add = |list: gpui::Div, mark: &'static str, name: String, note: String, figure: String| {
        let row = div()
            .flex()
            .items_center()
            .gap_3()
            .py_2()
            .child(icon(mark, 17., t.depth[3]))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(quiet(note, cx).flex_none())
            .child(tabular(div().flex_none().w(px(86.)).text_right().font_weight(FontWeight::MEDIUM).child(figure)));
        let list = list.when(!is_first, |this| this.child(hairline(cx)));
        is_first = false;
        list.child(row)
    };
    for sensor in &now.sensors {
        let limit = sensor.limit.map_or(String::new(), |l| format!(", critical at {l:.0} °C"));
        let note = format!("{}{limit}", sensor.group.title());
        list = add(list, "thermometer", sensor.label.clone(), note, format!("{:.0} °C", sensor.celsius));
    }
    for fan in &now.fans {
        list = add(list, "fan", fan.name.clone(), performance::mode(fan), format!("{} RPM", format::count(fan.rpm)));
    }
    if is_first {
        list = list.py_3().child(quiet("This computer reports no temperatures or fans.", cx));
    }
    let note = missing_sensors().unwrap_or_default();
    let hold = performance::hold_command(&now.fans).map(|command| {
        let copied = command.clone();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_1()
            .child(quiet("Fans follow the temperature. The ballast command can hold one for as long as it runs:", cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(command))
                    .child(Button::new("copy-hold", "Copy the Command").icon_only("copy").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                    })),
            )
    });
    div().flex().flex_col().gap_2().child(section("Temperatures and fans", note, list, cx)).children(hold)
}

/// How busy each core is, side by side.
fn cores_strip(cores: &[f64], cx: &App) -> impl IntoElement + use<> {
    let t = theme(cx);
    let bars = cores.iter().map(|busy| {
        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .justify_end()
            .rounded(px(2.))
            .bg(t.depth[0])
            .child(div().w_full().h(relative(busy.clamp(0., 1.) as f32)).rounded(px(2.)).bg(t.depth[3]))
    });
    surface(cx).p_4().gap_2().child(quiet("Each core", cx)).child(div().flex().gap(px(3.)).h(px(36.)).children(bars))
}

impl Render for Performance {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let head = div().child(ui::heading("Performance")).child(quiet(
            if self.watching.is_some() {
                "Measured every two seconds, only while you're looking."
            } else {
                "Paused while another window is in front."
            },
            cx,
        ));
        let Some(now) = self.now.take() else {
            let content =
                div().flex().flex_col().gap_4().child(head).child(surface(cx).p_4().child(quiet("Measuring…", cx)));
            return ui::page("performance", &self.scroll, content);
        };
        let content = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(head)
            .child(self.tiles(&now, cx))
            .children(self.culprits(&now, cx))
            .child(self.apps(&now, cx))
            .children(self.lately(cx))
            .child(heat(&now.thermals, cx));
        self.now = Some(now);
        ui::page("performance", &self.scroll, content)
    }
}
