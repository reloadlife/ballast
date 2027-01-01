//! What's in each folder, as a map and as a list, on any scanned disk.

use std::time::Duration;

use ballast_core::cleaner::PlanItem;
use ballast_core::{format, paths};
use gpui::{
    AnyElement, AnyView, App, Bounds, ClickEvent, Context, CursorStyle, Entity, FocusHandle, Focusable, FontWeight,
    IntoElement, ParentElement, Pixels, Render, Role, ScrollStrategy, Styled, Task, UniformListScrollHandle, Window,
    canvas, div, prelude::*, px, relative, uniform_list,
};

use super::Page;
use crate::app::{Back, Down, Open, Up};
use crate::logic::cleanup;
use crate::logic::engine::{self, DiskId, Place};
use crate::logic::explorer::{
    FolderPage, Row, Showing, Sort, Tile, View, band, export_name, front, hidden_crumbs, step,
};
use crate::logic::text::{self, plural};
use crate::logic::tools;
use crate::logic::treemap::{Rect, layout};
use crate::state::{Ballast, Event};
use crate::ui::input::{Field, FieldEvent};
use crate::ui::scrollbar::scrollbar;
use crate::ui::{self, Button, icon, quiet, tabular, theme, verdict_icon};

pub const PAGE: Page = Page {
    id: "explorer",
    title: "Explorer",
    icon: "folder-tree",
    group: "Storage",
    needs_index: true,
    badge: |_| 0,
    open: |model, window, cx| AnyView::from(cx.new(|cx| Explorer::new(model, window, cx))),
};

const ROW: Pixels = px(38.);

struct Explorer {
    model: Entity<Ballast>,
    disk: DiskId,
    search: Entity<Field>,
    focus: FocusHandle,
    view: View,
    selected: Option<usize>,
    /// The verdict on what's selected, once it's known.
    judged: Option<PlanItem>,
    pointed: Option<usize>,
    error: Option<String>,
    is_reading: bool,
    /// The map's size, from the last time it was drawn.
    map: Option<(Pixels, Pixels)>,
    scroll: UniformListScrollHandle,
    /// The read that's going on; a newer one replaces it.
    reading: Option<Task<()>>,
    judging: Option<Task<()>>,
}

impl Explorer {
    fn new(model: Entity<Ballast>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new("Search folders", Some("search"), cx));
        cx.observe_in(&model, window, |this, _, window, cx| this.follow(window, cx)).detach();
        cx.subscribe(&model, |this, _, event, cx| {
            if matches!(event, Event::IndexChanged) {
                this.read_again(cx);
            }
        })
        .detach();
        cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
            FieldEvent::Changed => this.find(cx),
            // On to what was found.
            FieldEvent::Submitted => {
                window.focus(&this.focus, cx);
                this.select((this.view.count() > 0).then_some(0), cx);
            }
        })
        .detach();
        let mut this = Self {
            model,
            disk: DiskId::Startup,
            search,
            focus: cx.focus_handle().tab_stop(true),
            view: View::default(),
            selected: None,
            judged: None,
            pointed: None,
            error: None,
            is_reading: false,
            map: None,
            scroll: UniformListScrollHandle::new(),
            reading: None,
            judging: None,
        };
        if this.model.read(cx).explore.is_some() {
            this.follow(window, cx);
        } else {
            this.open(Place::Top, cx);
            this.search_if_asked(window, cx);
        }
        this
    }

    /// Another page asked for a place on some disk.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (asked, large) = self.model.update(cx, |model, _| (model.explore.take(), model.show_large_files));
        if let Some((disk, place)) = asked {
            self.disk = disk;
            self.search.update(cx, |search, cx| search.set_text("", cx));
            self.open(place, cx);
            if large {
                self.show_files(cx);
            }
            window.focus(&self.focus, cx);
        }
        self.search_if_asked(window, cx);
        cx.notify();
    }

    fn search_if_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.read(cx).find == Some(PAGE.id) {
            self.model.update(cx, |model, _| model.find = None);
            let field = self.search.focus_handle(cx);
            window.focus(&field, cx);
        }
    }

    // MARK: Reading

    fn read<T: Send + 'static>(
        &mut self,
        delay: Duration,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> ballast_core::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.is_reading = true;
        self.reading = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let result = cx.background_executor().spawn(async move { work() }).await;
            let _ = this.update(cx, |this, cx| {
                this.is_reading = false;
                match result {
                    Ok(value) => {
                        this.error = None;
                        done(this, value, cx);
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open(&mut self, place: Place, cx: &mut Context<Self>) {
        let came_from = self.view.page.as_ref().map(|p| p.id);
        let disk = self.disk.clone();
        self.read(
            Duration::ZERO,
            cx,
            move || engine::open_folder(&disk, &place),
            move |this, page, cx| {
                this.view.showing = Showing::Folder;
                this.show(page);
                // Going up leaves the keyboard on the folder it was in.
                let at = this.view.row_of(came_from);
                this.select(at, cx);
                if at.is_none() {
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
            },
        );
    }

    fn show(&mut self, page: FolderPage) {
        self.view.open(page);
        self.pointed = None;
    }

    /// The same view of an index that changed.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        (self.view.files, self.view.hotspots) = (None, None);
        // A full scan numbers folders anew, so the path is what stays.
        let place = self.view.page.as_ref().map_or(Place::Top, |p| Place::Path(p.path.clone()));
        let (disk, showing) = (self.disk.clone(), self.view.showing);
        let read = move || engine::open_folder(&disk, &place).or_else(|_| engine::open_folder(&disk, &Place::Top));
        self.read(Duration::ZERO, cx, read, move |this, page, cx| {
            this.show(page);
            this.select(None, cx);
            match showing {
                Showing::Folder => {}
                Showing::Search => this.find(cx),
                Showing::LargeFiles => this.show_files(cx),
                Showing::Hotspots => this.show_hotspots(cx),
            }
        });
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_owned();
        if query.is_empty() {
            if self.view.showing == Showing::Search {
                self.view.showing = Showing::Folder;
                self.select(None, cx);
            }
            return;
        }
        let disk = self.disk.clone();
        self.read(
            Duration::from_millis(200),
            cx,
            move || engine::search(&disk, &query),
            |this, hits, cx| {
                (this.view.hits, this.view.showing) = (hits, Showing::Search);
                this.select(None, cx);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
            },
        );
    }

    fn show_files(&mut self, cx: &mut Context<Self>) {
        self.view.showing = Showing::LargeFiles;
        self.select(None, cx);
        if self.view.files.is_none() {
            let disk = self.disk.clone();
            let read = move || engine::large_files(&disk);
            self.read(Duration::ZERO, cx, read, |this, files, _| {
                match files {
                    Some(files) => this.view.files = Some(files),
                    None => this.error = Some("Big files are listed after the next scan.".into()),
                }
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
            });
        }
        cx.notify();
    }

    fn show_hotspots(&mut self, cx: &mut Context<Self>) {
        self.view.showing = Showing::Hotspots;
        self.select(None, cx);
        if self.view.hotspots.is_none() {
            let disk = self.disk.clone();
            self.read(
                Duration::ZERO,
                cx,
                move || tools::hotspots(&disk),
                |this, found, _| {
                    this.view.hotspots = Some(found);
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                },
            );
        }
        cx.notify();
    }

    /// Saves the folders on show as a table, where the person says.
    fn export(&mut self, cx: &mut Context<Self>) {
        let is_folder = self.view.showing == Showing::Folder;
        let folder = self.view.page.as_ref().map(|p| p.path.clone()).filter(|_| is_folder);
        let name = export_name(folder.as_deref());
        let home = paths::native(paths::home());
        let asked = cx.prompt_for_new_path(&home, Some(&name));
        let (disk, model) = (self.disk.clone(), self.model.clone());
        cx.spawn(async move |_, cx| {
            let file = match asked.await {
                Ok(Ok(Some(file))) => {
                    paths::from_native(&file).ok_or_else(|| "This file name can't be used.".to_owned())
                }
                // Desktops without a save dialog get it in their home folder.
                Ok(Err(_)) => Ok(paths::join(paths::home(), &name)),
                _ => return,
            };
            let work = move || {
                let file = file?;
                let count = tools::export(&disk, folder.as_deref(), &file).map_err(|e| e.to_string())?;
                Ok::<_, String>(format!("{} written to {}.", plural(count, "folder"), text::path(&file)))
            };
            let result = cx.background_executor().spawn(async move { work() }).await;
            model.update(cx, |model, cx| {
                (model.notice, model.error) = match result {
                    Ok(done) => (Some(done), None),
                    Err(error) => (None, Some(error)),
                };
                cx.notify();
            });
        })
        .detach();
    }

    // MARK: Rows

    /// The verdict comes a moment later: holding an arrow key down
    /// shouldn't look every folder up.
    fn select(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        (self.selected, self.judged, self.judging) = (index, None, None);
        cx.notify();
        let Some((index, row)) = index.and_then(|i| Some((i, self.view.row(i)?))) else { return };
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        // What's on Clean Up's list keeps the way it's cleaned there.
        if let Some(listed) = self.model.read(cx).list().iter().find(|s| s.item.path == row.path) {
            self.judged = Some(listed.item.clone());
            return;
        }
        self.judging = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let judge = async move { engine::judge(&row.path, row.bytes) };
            let judged = cx.background_executor().spawn(judge).await;
            let _ = this.update(cx, |this, cx| {
                this.judged = judged.ok();
                cx.notify();
            });
        }));
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.select(step(self.selected, by, self.view.count()), cx);
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected.and_then(|i| self.view.row(i)).and_then(|r| r.folder) {
            self.open(Place::Row(id), cx);
        }
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        match self.view.showing {
            Showing::Folder => {
                if let Some(id) = self.view.page.as_ref().and_then(FolderPage::parent) {
                    self.open(Place::Row(id), cx);
                }
            }
            Showing::Search => self.search.update(cx, |search, cx| search.set_text("", cx)),
            Showing::LargeFiles | Showing::Hotspots => {
                self.view.showing = Showing::Folder;
                self.select(None, cx);
            }
        }
    }

    fn click(&mut self, index: usize, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if clicks > 1 {
            self.open_selected(cx);
        } else if self.selected != Some(index) {
            self.select(Some(index), cx);
        }
    }

    fn sort_by(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.view.sort_by(sort);
        self.select(None, cx);
    }

    // MARK: Drawing

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_wide = window.viewport_size().width > px(980.);
        let (is_files, is_hotspots) =
            (self.view.showing == Showing::LargeFiles, self.view.showing == Showing::Hotspots);
        let can_export = is_hotspots || self.view.showing == Showing::Folder && self.view.page.is_some();
        let tabs = div()
            .flex()
            .gap_1()
            .child(Button::new("folders", "Folders").icon("layout-grid").chosen(!is_files && !is_hotspots).on_click(
                cx.listener(|this, _, _, cx| {
                    if matches!(this.view.showing, Showing::LargeFiles | Showing::Hotspots) {
                        this.back(cx);
                    }
                }),
            ))
            .child(
                Button::new("large-files", "Large Files")
                    .icon("file")
                    .chosen(is_files)
                    .on_click(cx.listener(|this, _, _, cx| this.show_files(cx))),
            )
            .child(
                Button::new("hotspots", "Hotspots")
                    .icon("flame")
                    .chosen(is_hotspots)
                    .hint("Folders that hold much themselves, wherever they are")
                    .on_click(cx.listener(|this, _, _, cx| this.show_hotspots(cx))),
            )
            .child(
                Button::new("export", "Export This List…")
                    .icon_only("download")
                    .disabled(!can_export)
                    .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
            );
        let search = div().when_else(is_wide, |this| this.w(px(260.)), |this| this.w_full()).child(self.search.clone());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().flex().flex_wrap().items_center().justify_between().gap_2().child(tabs).child(search))
            .child(self.crumbs(cx))
    }

    fn crumbs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let line = div().flex().items_center().gap_1().h(px(30.));
        if let Some((title, note)) = self.view.title(self.search.read(cx).text()) {
            return line.child(line_title(title)).when(!note.is_empty(), |this| this.child(quiet(note, cx).truncate()));
        }
        let Some(page) = &self.view.page else { return line };
        let count = page.trail.len();
        let hidden = hidden_crumbs(count);
        let mut row = line.min_w_0().overflow_hidden();
        for (i, crumb) in page.trail.iter().enumerate() {
            if i > 0 && i <= hidden {
                if i == hidden {
                    row = row.child(icon("chevron-right", 13., t.quiet)).child(quiet("…", cx));
                }
                continue;
            }
            if i > 0 {
                row = row.child(icon("chevron-right", 13., t.quiet));
            }
            let name = if i == 0 { self.disk_name(cx) } else { crumb.name.clone() };
            let id = crumb.id;
            row = row.child(if i + 1 == count {
                div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).px_1().child(name).into_any_element()
            } else {
                Button::new(("crumb", id as u64), name)
                    .link()
                    .on_click(cx.listener(move |this, _, _, cx| this.open(Place::Row(id), cx)))
                    .into_any_element()
            });
        }
        row.child(div().flex_1())
            .child(
                tabular(quiet(format!("{} · {} files", format::bytes(page.bytes), format::count(page.files)), cx))
                    .flex_none(),
            )
            .child(
                Button::new("up", "Enclosing Folder (Backspace)")
                    .icon_only("arrow-up")
                    .disabled(page.parent().is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
            )
    }

    fn disk_name(&self, cx: &App) -> String {
        let model = self.model.read(cx);
        match &self.disk {
            DiskId::Startup => {
                model.status().map(|s| s.volume_name.clone()).unwrap_or_else(ballast_core::platform::volume_name)
            }
            DiskId::Drive(id) => {
                let drives = model.drives.iter().flat_map(|d| &d.disks);
                drives.filter(|d| d.id == *id).map(|d| d.name.clone()).next().unwrap_or_else(|| "Drive".into())
            }
        }
    }

    /// Tiles are laid out for the size the map had last time; when that
    /// changes it's drawn once more.
    fn map(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let measured = self.map;
        let measure = canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                let size = (bounds.size.width, bounds.size.height);
                if measured != Some(size) {
                    window.on_next_frame(move |_, cx| {
                        entity.update(cx, |this, cx| {
                            this.map = Some(size);
                            cx.notify();
                        });
                    });
                }
            },
            |_, (), _, _| (),
        );
        let mut area = div().id("map").relative().w_full().h_full().child(measure.absolute().size_full());
        let Some((width, height)) = self.map else { return area };
        let values: Vec<f64> = self.view.tiles.iter().map(|t| t.bytes as f64).collect();
        let largest = self.view.page.as_ref().map_or(1, FolderPage::largest);
        let rects = layout(&values, Rect::new(0., 0., f64::from(width), f64::from(height)));
        for (index, (tile, rect)) in self.view.tiles.iter().zip(rects).enumerate() {
            if rect.width >= 2. && rect.height >= 2. {
                area = area.child(self.tile(index, tile, rect, largest, cx));
            }
        }
        area
    }

    fn tile(
        &self,
        index: usize,
        tile: &Tile,
        rect: Rect,
        largest: i64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = theme(cx);
        let (fill, label) = match tile.entry {
            Some(_) => {
                let band = band(tile.bytes, largest);
                (t.depth[band], t.on_depth[band])
            }
            None => (t.land, t.on_depth[0]),
        };
        let (width, height) = (rect.width as f32 - 2., rect.height as f32 - 2.);
        let front = front(tile.bytes, largest).min(height / 4.);
        let is_selected = tile.entry.is_some() && tile.entry == self.selected;
        let is_pointed = self.pointed == Some(index);
        let entry = tile.entry;
        div()
            .id(("tile", index))
            .absolute()
            .left(px(rect.x as f32 + 1.))
            .top(px(rect.y as f32 + 1.))
            .w(px(width.max(1.)))
            .h(px(height.max(1.)))
            .rounded(px(3.))
            .overflow_hidden()
            .bg(fill.blend(gpui::black().opacity(0.42)))
            .when(entry.is_some(), |this| this.cursor(CursorStyle::PointingHand))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let next = over.then_some(index);
                if *over || this.pointed == Some(index) {
                    this.pointed = next;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if let Some(entry) = entry {
                    this.click(entry, event.click_count(), window, cx);
                }
            }))
            .child(
                div()
                    .w_full()
                    .h(px((height - front).max(1.)))
                    .rounded(px(3.))
                    .overflow_hidden()
                    .bg(fill)
                    .border_2()
                    .border_color(if is_selected {
                        t.accent
                    } else if is_pointed {
                        label.opacity(0.7)
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(label)
                    .when(width > 62. && height > 28., |this| {
                        this.px(px(6.))
                            .py(px(3.))
                            .child(
                                div().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(tile.name.clone()),
                            )
                            .when(height > 50., |this| {
                                this.child(tabular(div().text_sm().truncate().child(format::bytes(tile.bytes))))
                            })
                    }),
            )
    }

    /// What the pointer is on, in words, under the map.
    fn map_note(&self, cx: &App) -> impl IntoElement {
        let text = self.view.about_tile(self.pointed);
        tabular(quiet(text, cx)).truncate().px_1()
    }

    fn columns(&self, is_wide: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let can_sort = self.view.showing == Showing::Folder;
        let column = |id: &'static str, title: &'static str, sort: Sort, cx: &mut Context<Self>| {
            let is_on = can_sort && self.view.sort == sort;
            let label = if is_on { format!("{title} ↓") } else { title.to_owned() };
            Button::new(id, label)
                .link()
                .disabled(!can_sort)
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(sort, cx)))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_3()
            .border_b_1()
            .border_color(theme(cx).contour)
            .child(div().flex_1().min_w_0().flex().child(column("by-name", "Name", Sort::Name, cx)))
            .when(is_wide, |this| {
                this.child(div().w(px(120.)).flex().justify_end().child(column(
                    "by-change",
                    "Changed",
                    Sort::Changed,
                    cx,
                )))
            })
            .child(div().w(px(84.)).flex().justify_end().child(column("by-size", "Size", Sort::Size, cx)))
    }

    fn line(&self, index: usize, row: Row, largest: i64, is_wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let is_selected = self.selected == Some(index);
        let share = (row.bytes.max(0) as f32 / largest as f32).clamp(0., 1.);
        let (bytes, kind, when) = (row.size(), row.icon(), row.when());
        div()
            .id(("row", index))
            .role(Role::ListItem)
            .aria_label(format!("{}, {bytes}", row.name))
            .aria_selected(is_selected)
            .h(ROW)
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .rounded(px(6.))
            .when(is_selected, |this| this.bg(t.contour.opacity(t.contour.a * 1.6)))
            .hover(|style| style.bg(t.contour))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click(index, event.click_count(), window, cx);
            }))
            .child(icon(kind, 16., t.quiet))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().min_w_0().truncate().child(row.name))
                    .when(is_wide, |this| {
                        this.child(div().flex_1().min_w_0().text_sm().text_color(t.quiet).truncate().child(row.note))
                    }),
            )
            .when(is_wide, |this| {
                this.child(
                    div()
                        .w(px(90.))
                        .h(px(4.))
                        .flex_none()
                        .rounded_full()
                        .bg(t.depth[0])
                        .child(div().h_full().rounded_full().w(relative(share)).bg(t.depth[3])),
                )
                .child(tabular(
                    div().w(px(120.)).flex_none().text_right().text_sm().text_color(t.quiet).truncate().child(when),
                ))
            })
            .child(tabular(div().w(px(84.)).flex_none().text_right().font_weight(FontWeight::MEDIUM).child(bytes)))
            .into_any_element()
    }

    fn rows(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let count = self.view.count();
        let is_wide = window.viewport_size().width > px(860.);
        if count == 0 {
            let (title, text) = self.view.nothing(self.is_reading);
            let area = div().flex_1().min_h_0().flex().items_center();
            return area.child(ui::empty("folder-open", title, &text, None, cx)).into_any_element();
        }
        let largest = self.view.largest();
        let rows = uniform_list(
            "rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|i| Some(this.line(i, this.view.row(i)?, largest, is_wide, cx))).collect::<Vec<_>>()
            }),
        );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(rows.track_scroll(&self.scroll).size_full())
            .child(scrollbar(self.scroll.clone()))
            .into_any_element()
    }

    /// What's selected: its verdict, and what can be done with it.
    fn details(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = theme(cx);
        let row = self.selected.and_then(|i| self.view.row(i))?;
        let model = self.model.read(cx);
        let verdict = self.judged.as_ref();
        let can_add = verdict.is_some_and(cleanup::can_tick);
        let is_added = verdict.is_some_and(|item| model.plan.ticks.has(item));
        let native = paths::native(&row.path);
        let copied = text::path(&row.path);
        let (item, disk) = (self.judged.clone(), self.disk.clone());
        let add = Button::new("add", if is_added { "Added to Clean Up" } else { "Add to Clean Up" })
            .icon(if is_added { "check" } else { "plus" })
            .disabled(!can_add || is_added)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(item) = item.clone() {
                    this.model.update(cx, |model, cx| model.pick(item, &disk, cx));
                }
            }));
        let is_wide = window.viewport_size().width > px(980.);
        let reason = verdict.map_or("Checking…".to_owned(), |item| {
            format!("{}. {}", cleanup::verdict(item.safety.level), item.safety.reason)
        });
        let actions = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap_2()
            .when(row.folder.is_some(), |this| {
                this.child(Button::new("open", "Open").on_click(cx.listener(|this, _, _, cx| this.open_selected(cx))))
            })
            .child(
                Button::new("reveal", "Show in File Manager")
                    .icon_only("external-link")
                    .on_click(move |_, _, cx| cx.reveal_path(&native)),
            )
            .child(Button::new("copy", "Copy Path").icon_only("copy").on_click(move |_, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()));
            }))
            .child(add);
        Some(
            div()
                .flex()
                .flex_none()
                .gap_3()
                .p_3()
                .rounded(px(8.))
                .bg(t.shoal)
                .when_else(is_wide, |this| this.items_center(), |this| this.flex_col())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .gap_3()
                        .children(verdict.map(|item| verdict_icon(item.safety.level, 18., cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().font_weight(FontWeight::MEDIUM).truncate().child(text::path(&row.path)))
                                .child(quiet(reason, cx)),
                        ),
                )
                .child(actions),
        )
    }
}

fn line_title(title: String) -> impl IntoElement {
    div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).px_1().child(title)
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let size = window.viewport_size();
        let is_wide = size.width > px(860.);
        // A short window has room for the list only.
        let shows_map = self.view.showing == Showing::Folder && size.height > px(560.) && !self.view.tiles.is_empty();
        let map_height = (size.height * 0.34).min(px(340.));
        let is_focused = self.focus.is_focused(window) && window.last_input_was_keyboard();
        div()
            .id("explorer")
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .px_6()
            .py_4()
            .child(self.header(window, cx))
            .children(
                self.error.clone().map(|error| {
                    div().flex().gap_2().child(icon("circle-alert", 16., t.hazard)).child(quiet(error, cx))
                }),
            )
            .when(shows_map, |this| {
                this.child(div().flex_none().h(map_height).child(self.map(cx))).child(self.map_note(cx))
            })
            .child(
                div()
                    .id("folder-list")
                    .role(Role::List)
                    .aria_label("Folders and files")
                    .track_focus(&self.focus)
                    .key_context("Rows")
                    .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
                    .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
                    .on_action(cx.listener(|this, _: &Open, _, cx| this.open_selected(cx)))
                    .on_action(cx.listener(|this, _: &Back, _, cx| this.back(cx)))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(8.))
                    .border_2()
                    .border_color(if is_focused && self.selected.is_none() {
                        t.depth[3]
                    } else {
                        gpui::transparent_black()
                    })
                    .child(self.columns(is_wide, cx))
                    .child(self.rows(window, cx)),
            )
            .children(self.details(window, cx))
    }
}
