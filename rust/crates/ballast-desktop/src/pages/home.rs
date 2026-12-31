//! Free space, what fills the disk, and what's worth doing about it.

use ballast_core::platform;
use ballast_core::status::{self, Kind};
use ballast_core::sync::unix_now;
use ballast_core::{format, paths};
use gpui::{
    AnyElement, AnyView, App, Bounds, Context, CursorStyle, Entity, FontWeight, IntoElement, MouseMoveEvent,
    ParentElement, PathBuilder, Pixels, Render, Role, ScrollHandle, Styled, Window, canvas, div, point, prelude::*, px,
};

use super::{Page, cleanup};
use crate::logic::block::{self, Part, Scene};
use crate::logic::cleanup::{Filter, View};
use crate::logic::engine::{DiskId, Place};
use crate::logic::findings::Finding;
use crate::logic::text::TRASH;
use crate::state::{Ballast, Event};
use crate::ui::{self, Button, HERO, Theme, hairline, icon, quiet, surface, tabular, theme, verdict_icon};

pub const PAGE: Page = Page {
    id: "home",
    title: "Home",
    icon: "house",
    group: "",
    needs_index: true,
    badge: |_| 0,
    open: |model, _, cx| AnyView::from(cx.new(|cx| Home::new(model, cx))),
};

/// Few enough to read at a glance.
const SHORT_LIST: usize = 5;

struct Home {
    model: Entity<Ballast>,
    scroll: ScrollHandle,
    pointed: Option<Part>,
    shows_all: bool,
}

impl Home {
    fn new(model: Entity<Ballast>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self { model, scroll: ScrollHandle::new(), pointed: None, shows_all: false }
    }

    fn point(&mut self, part: Option<Part>, cx: &mut Context<Self>) {
        if self.pointed != part {
            self.pointed = part;
            cx.notify();
        }
    }

    fn open_part(&self, part: Part, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| match part {
            Part::Kind(Kind::YourFiles) => {
                model.explore(DiskId::Startup, Place::Path(paths::home().to_owned()), cx);
            }
            Part::Kind(Kind::Caches | Kind::BuildFiles) => {
                model.view = View { filter: Filter::Ready, ..View::default() };
                cx.emit(Event::Go(cleanup::PAGE.id));
            }
            Part::Trash => {
                model.explore(DiskId::Startup, Place::Path(ballast_core::trash::home()), cx);
            }
            Part::Kind(_) | Part::Free => model.explore(DiskId::Startup, Place::Top, cx),
        });
    }

    fn storage(&self, is_wide: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let Some(status) = model.status() else { return div() };
        let trash = model.loaded.as_ref().map_or(0, |l| l.trash);
        let parts = block::parts(&status.segments, trash);
        let (free, total, used) = (status.free_bytes, status.total_bytes, status.used());
        let is_low = model.preferences.low_space_alert && free < model.preferences.low_space_threshold();
        // Without a name of its own it's "This computer".
        let name = status.volume_name.replacen("This", "this", 1);
        let t = theme(cx);
        let legend = parts.iter().map(|(part, bytes)| self.legend_row(*part, *bytes, cx)).collect::<Vec<_>>();
        let figures = div()
            .flex()
            .flex_col()
            .flex_none()
            .when_else(is_wide, |this| this.w(px(300.)), |this| this.w_full())
            .child(
                div()
                    .font_family(HERO)
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(84.))
                    .line_height(px(84.))
                    .when(is_low, |this| this.text_color(t.hazard))
                    .child(format::bytes(free)),
            )
            .child(div().font_weight(FontWeight::MEDIUM).child(format!("free on {name}")))
            .child(tabular(quiet(format!("{} of {} used", format::bytes(used), format::bytes(total)), cx)))
            .child(div().mt_4().flex().flex_col().children(legend));
        let drawn = DiskBlock { parts, free, lifted: self.pointed, home: cx.entity() };
        div()
            .flex()
            .gap_6()
            .when_else(is_wide, |this| this.items_center(), |this| this.flex_col())
            .child(figures)
            .when(is_wide, |this| this.child(div().flex_1().min_w_0().h(px(340.)).child(drawn)))
    }

    fn legend_row(&self, part: Part, bytes: i64, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let row = div()
            .id(part.title())
            .role(Role::Button)
            .aria_label(format!("{}, {}", part.title(), format::bytes(bytes)))
            .flex()
            .items_center()
            .gap_3()
            .h(px(30.))
            .mx(px(-8.))
            .px(px(6.))
            .rounded(px(6.))
            .border_2()
            .border_color(gpui::transparent_black())
            .tab_index(0)
            .cursor(CursorStyle::PointingHand)
            .when(self.pointed == Some(part), |this| this.bg(t.contour))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.point(over.then_some(part), cx)))
            .on_click(cx.listener(move |this, _, _, cx| this.open_part(part, cx)));
        ui::focus_ring(row, cx)
            .child(swatch(part, &t))
            .child(div().flex_1().child(part.title()))
            .child(tabular(div().font_weight(FontWeight::MEDIUM).child(format::bytes(bytes))))
    }

    fn findings(&self, is_wide: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        if model.loaded.is_none() {
            let text = if model.is_loading { "Looking for what can go…" } else { "What can go isn't known yet." };
            return div().child(surface(cx).p_4().child(quiet(text, cx)));
        }
        let (all, now) = (model.findings(), unix_now());
        let is_busy = model.job.is_some();
        let open: Vec<Finding> = all.iter().filter(|f| !model.saved.dismissed.hides(f, now)).cloned().collect();
        let hidden = all.len() - open.len();
        let count = if self.shows_all { open.len() } else { open.len().min(SHORT_LIST) };
        let list = if open.is_empty() {
            let text = format!("{} has room, and there's nothing worth cleaning.", platform::volume_name());
            surface(cx).child(ui::empty("circle-check", "Nothing to do", &text, None, cx))
        } else {
            let mut list = surface(cx).px_4();
            for (i, finding) in open.iter().take(count).enumerate() {
                if i > 0 {
                    list = list.child(hairline(cx));
                }
                list = list.child(self.finding_row(finding.clone(), i == 0, is_busy, is_wide, cx));
            }
            list
        };
        let more = open.len() > SHORT_LIST;
        div().flex().flex_col().gap_2().child(list).when(more || hidden > 0, |this| {
            this.child(
                div()
                    .flex()
                    .gap_3()
                    .when(more, |this| {
                        let label =
                            if self.shows_all { "Show Fewer".to_owned() } else { format!("Show All {}", open.len()) };
                        this.child(Button::new("show-all", label).link().on_click(cx.listener(|this, _, _, cx| {
                            this.shows_all = !this.shows_all;
                            cx.notify();
                        })))
                    })
                    .when(hidden > 0, |this| {
                        let bring_back = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                            this.model.update(cx, |model, cx| {
                                model.saved.dismissed.clear();
                                model.save(cx);
                            })
                        });
                        this.child(
                            Button::new("bring-back", format!("Bring Back {hidden} Hidden"))
                                .link()
                                .hint("Show again what you put off with Not Now")
                                .on_click(bring_back),
                        )
                    }),
            )
        })
    }

    fn finding_row(
        &self,
        finding: Finding,
        is_first: bool,
        is_busy: bool,
        is_wide: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = theme(cx);
        let mark = match finding.level {
            _ if finding.is_urgent => icon("circle-alert", 20., t.hazard),
            Some(level) => verdict_icon(level, 20., cx),
            None => icon(if finding.id == "trash" { "trash-2" } else { "info" }, 20., t.quiet),
        };
        let action = finding.action;
        let act = Button::new(finding.id, action.title())
            .disabled(is_busy)
            .on_click(cx.listener(move |this, _, _, cx| this.model.update(cx, |model, cx| model.act(action, cx))));
        let act = if is_first { act.primary() } else { act };
        let text = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(
                div()
                    .when_else(is_first, |this| this.text_lg(), |this| this)
                    .font_weight(if is_first { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .child(finding.title.clone()),
            )
            .child(quiet(finding.why.clone(), cx));
        let can_dismiss = !finding.is_urgent;
        let controls = div().flex().flex_none().items_center().gap_1().child(act).when(can_dismiss, |this| {
            this.child(
                Button::new(gpui::ElementId::Name(format!("{}-later", finding.id).into()), "Not Now")
                    .icon_only("x")
                    .hint("Not now: hides this for 30 days, or until it gets worse")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |model, cx| model.dismiss(&finding, cx));
                    })),
            )
        });
        let row = div().flex().gap_4().py(px(if is_first { 16. } else { 12. })).items_center().child(mark);
        if is_wide {
            return row.child(text).child(controls);
        }
        row.items_start().child(div().flex().flex_col().flex_1().min_w_0().gap_2().child(text).child(controls))
    }

    fn locked_note(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let locked = self.model.read(cx).loaded.as_ref()?.locked;
        (locked > 0).then(|| {
            quiet(
                format!(
                    "{} belong to the system or another account and couldn't be measured. Their space is in System and other.",
                    crate::logic::text::plural(locked, "folder")
                ),
                cx,
            )
            .px_1()
        })
    }
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = window.viewport_size().width;
        let content = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(self.storage(width > px(860.), cx))
            .child(self.findings(width > px(700.), cx))
            .children(self.locked_note(cx));
        ui::page("home", &self.scroll, content)
    }
}

/// Hatched for the Trash: on its way out, by line and not by hue.
fn swatch(part: Part, t: &Theme) -> impl IntoElement + use<> {
    let square = div().size(px(13.)).flex_none().rounded(px(3.)).overflow_hidden().bg(t.part(part));
    if part == Part::Trash {
        return square.child(div().size_full().bg(gpui::pattern_slash(t.quiet, 1.5, 3.)));
    }
    square
}

/// The disk as a solid object. It's drawn when something changed, and never
/// moves by itself.
#[derive(IntoElement)]
struct DiskBlock {
    parts: Vec<(Part, i64)>,
    free: i64,
    lifted: Option<Part>,
    home: Entity<Home>,
}

impl RenderOnce for DiskBlock {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx);
        let summary: Vec<String> =
            self.parts.iter().map(|(part, bytes)| format!("{} {}", part.title(), format::bytes(*bytes))).collect();
        let (home, leaving, clicked) = (self.home.clone(), self.home.clone(), self.home.clone());
        let Self { parts, free, lifted, .. } = self;
        div()
            .id("disk")
            .role(Role::Image)
            .aria_label(format!("{}, {} free", summary.join(", "), format::bytes(free)))
            .size_full()
            .cursor(CursorStyle::PointingHand)
            .on_hover(move |over, _, cx| {
                if !over {
                    leaving.update(cx, |home, cx| home.point(None, cx));
                }
            })
            .on_click(move |_, _, cx| {
                clicked.update(cx, |home, cx| {
                    if let Some(part) = home.pointed {
                        home.open_part(part, cx);
                    }
                });
            })
            .child(
                canvas(
                    move |bounds, _, _| {
                        let (width, height) = (f64::from(bounds.size.width), f64::from(bounds.size.height));
                        // Pointing works on the blocks at rest, or a lifted
                        // one could slip out from under the pointer.
                        let rest = block::scene(&parts, free, None, width, height);
                        (block::scene(&parts, free, lifted, width, height), rest)
                    },
                    move |bounds, (scene, rest), window, _| {
                        draw(&scene, bounds, &t, window);
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase != gpui::DispatchPhase::Bubble || !bounds.contains(&event.position) {
                                return;
                            }
                            let at = event.position - bounds.origin;
                            let part = rest.part_at((f64::from(at.x), f64::from(at.y)));
                            home.update(cx, |home, cx| home.point(part, cx));
                        });
                    },
                )
                .size_full(),
            )
    }
}

fn draw(scene: &Scene, bounds: Bounds<Pixels>, t: &Theme, window: &mut Window) {
    let mut fill = |points: &[block::Point; 4], color: gpui::Hsla| {
        let mut path = PathBuilder::fill();
        let at = |(x, y): block::Point| bounds.origin + point(px(x as f32), px(y as f32));
        path.move_to(at(points[0]));
        points[1..].iter().for_each(|p| path.line_to(at(*p)));
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    let black = gpui::black();
    let shaded = |color: gpui::Hsla, dark: f64| color.blend(black.opacity(dark as f32));
    for side in &scene.deck_sides {
        fill(&side.points, shaded(t.shoal, 0.34 - 0.18 * side.light));
    }
    fill(&scene.deck.points, t.shoal);
    for block in &scene.blocks {
        fill(&block.shade, black.opacity(if t.is_dark { 0.32 } else { 0.12 }));
    }
    for block in &scene.blocks {
        let color = t.part(block.part);
        for side in &block.sides {
            fill(&side.points, shaded(color, 0.5 - 0.36 * side.light));
        }
        fill(&block.top.points, color);
    }
}

// MARK: Before the first scan

/// What Ballast does, and the button that starts it.
pub fn welcome(model: &Entity<Ballast>, _: &Window, cx: &mut App) -> impl IntoElement {
    let t = theme(cx);
    let used = status::capacity();
    let this = model.read(cx);
    let job = this.job.as_ref().map(|j| (j.title.clone(), j.detail.clone(), j.fraction, j.is_stopping()));
    let is_scanning = job.is_some();
    let action: AnyElement = match job {
        Some((title, detail, fraction, is_stopping)) => {
            let model = model.clone();
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .w(px(360.))
                .max_w_full()
                .child(ui::progress(fraction, cx))
                .child(tabular(quiet(
                    if is_stopping {
                        "Stopping…".into()
                    } else if detail.is_empty() {
                        title
                    } else {
                        detail
                    },
                    cx,
                )))
                .child(
                    Button::new("stop-first", "Stop")
                        .disabled(is_stopping)
                        .on_click(move |_, _, cx| model.update(cx, Ballast::stop)),
                )
                .into_any_element()
        }
        None => {
            let model = model.clone();
            Button::new("first-scan", "Scan This Disk")
                .primary()
                .on_click(move |_, _, cx| model.update(cx, |model, cx| model.scan(DiskId::Startup, cx)))
                .into_any_element()
        }
    };
    let fact = |name: &'static str, title: &str, text: String| {
        div().flex().gap_3().child(icon(name, 18., t.depth[3])).child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(title.to_owned()))
                .child(quiet(text, cx)),
        )
    };
    let facts = div()
        .flex()
        .flex_col()
        .gap_4()
        .max_w(px(480.))
        .child(fact(
            "folder-tree",
            "It only reads",
            "A scan looks at names and sizes, never inside your files, and changes nothing on the disk but Ballast's own index.".into(),
        ))
        .child(fact(
            "circle-check",
            "Everything gets a verdict",
            "Each item says whether it's safe to clean and why. Your documents, keys and app data are protected.".into(),
        ))
        .child(fact(
            "undo-2",
            "You can change your mind",
            format!("Cleaning moves things to the {TRASH} unless you say otherwise, and Put Back returns them."),
        ));
    div().id("welcome").size_full().overflow_y_scroll().child(
        div()
            .min_h_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_6()
            .p_8()
            .children(used.map(|c| {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .font_family(HERO)
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(72.))
                            .line_height(px(76.))
                            .child(format::bytes(c.free)),
                    )
                    .child(quiet(format!("free of {}", format::bytes(c.total)), cx))
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).text_center().child(if is_scanning {
                        "Measuring your disk…"
                    } else {
                        "See what's taking up space"
                    }))
                    .child(div().max_w(px(480.)).text_center().text_color(t.quiet).child(
                        "Ballast measures every folder once, which takes a minute or two on most disks. After that it opens at once, and scans again only when you ask.",
                    )),
            )
            .child(action)
            .child(facts),
    )
}
