//! Repositories and other projects: what their builds take up, and the extra
//! Git worktrees they still have.

use std::collections::HashMap;

use ballast_app::projects as words;
use ballast_app::text;
use ballast_app::tools::{self, Tree};
use ballast_core::projects::{Project, Sort};
use ballast_core::{Result, format};
use bhoo::{Background, Frame, Key, PickList, PickListState, PickRow, Rect, TextEditor, TextStyle};

use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MARGIN, MEDIUM, Space, TALL, TEXT};

const LIST: u64 = 2701;
const SEARCH: u64 = 2702;
const CLEAR: u64 = 2703;
const SORTS: u64 = 2710;

const INSET: f32 = 16.;
const BETWEEN: f32 = 8.;
/// Over and under what's in a row.
const AIR: f32 = 8.;
const MARK: f32 = 18.;
const SEARCH_WIDTH: f32 = 230.;
/// With less than this, a row's buttons go under its words.
const WIDE: f32 = 620.;
const SIZE: TextStyle = TextStyle { align: 2, ..MEDIUM };

/// A repository's worktrees, once someone asked.
enum Trees {
    Reading(Background<Result<Vec<Tree>>>),
    Known(Vec<Tree>),
    Problem(String),
}

/// What a row of the list is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    Room,
    /// The project with this number.
    Project(usize),
    /// What there is to say in place of its worktrees.
    Said(usize),
    Tree(usize, usize),
}

/// What was clicked. Done after the frame is drawn.
enum Action {
    Sort(Sort),
    /// Shows its worktrees, or doesn't.
    Open(usize),
    Clean(usize),
    Explore(usize),
    Remove(usize, usize),
}

pub struct Projects {
    search: TextEditor,
    /// What the rows were searched for.
    query: String,
    sort: Sort,
    /// None until they're read.
    all: Option<Vec<Project>>,
    /// The places in `all` that match the search.
    shown: Vec<usize>,
    reading: Option<Background<Result<Vec<Project>>>>,
    /// From which index.
    read_from: Option<u64>,
    /// By the repository's path.
    trees: HashMap<String, Trees>,
    /// One of its worktrees was asked about.
    asked: Option<String>,
    error: Option<String>,
    rows: Vec<Row>,
    tops: Vec<f32>,
    headings: Vec<usize>,
    /// For this width, and None once there are others to show.
    width: Option<f32>,
    list: PickListState,
}

impl Default for Projects {
    fn default() -> Self {
        Self {
            search: TextEditor::new(""),
            query: String::new(),
            sort: Sort::Reclaim,
            all: None,
            shown: Vec::new(),
            reading: None,
            read_from: None,
            trees: HashMap::new(),
            asked: None,
            error: None,
            rows: Vec::new(),
            tops: Vec::new(),
            headings: Vec::new(),
            width: None,
            list: PickListState::default(),
        }
    }
}

impl Projects {
    pub fn find(&self, frame: &mut Frame<'_>) {
        frame.request_focus(SEARCH);
    }

    fn listen(&mut self, state: &State) {
        if let Some(reading) = &self.reading {
            let (found, is_done) = (reading.take(), reading.is_done());
            if found.is_some() || is_done {
                self.reading = None;
            }
            match found {
                Some(Ok(all)) => {
                    (self.all, self.error) = (Some(all), None);
                    self.arrange();
                }
                Some(Err(error)) => self.error = Some(error.to_string()),
                None => {}
            }
        }
        for trees in self.trees.values_mut() {
            let Trees::Reading(reading) = trees else { continue };
            let (found, is_done) = (reading.take(), reading.is_done());
            *trees = match found {
                Some(Ok(found)) => Trees::Known(found),
                Some(Err(error)) => Trees::Problem(error.to_string()),
                None if is_done => Trees::Problem("Git's answer was lost. Ask again.".into()),
                None => continue,
            };
            self.width = None;
        }
        if self.reading.is_none() && self.read_from != Some(state.index) && !state.is_changing_files() {
            self.read_from = Some(state.index);
            self.reading = Some(state.read(tools::projects));
            // What was asked about may be gone now.
            if let Some(path) = self.asked.take()
                && self.trees.contains_key(&path)
            {
                self.ask_git(path, state);
            }
        }
    }

    fn ask_git(&mut self, path: String, state: &State) {
        let repository = path.clone();
        self.trees.insert(path, Trees::Reading(state.read(move || tools::worktrees(&repository))));
        self.width = None;
    }

    /// Sorts them, and finds the ones to show. The selected one stays that.
    fn arrange(&mut self) {
        let selected = self.selected();
        let Some(all) = &mut self.all else { return };
        self.shown = words::arrange(all, self.sort, &self.query);
        self.lay_out_again(selected.as_deref());
    }

    /// The project that's selected, or whose worktree is.
    fn selected(&self) -> Option<String> {
        match self.rows.get(self.list.selected()?)? {
            Row::Project(at) | Row::Said(at) | Row::Tree(at, _) => self.path(*at).map(str::to_owned),
            Row::Room => None,
        }
    }

    fn path(&self, at: usize) -> Option<&str> {
        self.all.as_ref()?.get(at).map(|project| project.path.as_str())
    }

    /// The rows in their order, and the project with this path selected.
    /// How high they are depends on the width.
    fn lay_out_again(&mut self, selected: Option<&str>) {
        self.rows.clear();
        let Some(all) = &self.all else { return };
        for &at in &self.shown {
            self.rows.push(Row::Project(at));
            match self.trees.get(&all[at].path).filter(|_| all[at].worktrees > 0) {
                Some(Trees::Known(trees)) => self.rows.extend((0..trees.len()).map(|tree| Row::Tree(at, tree))),
                Some(_) => self.rows.push(Row::Said(at)),
                None => {}
            }
        }
        let is_selected = |row: &Row| matches!(row, Row::Project(at) if Some(all[*at].path.as_str()) == selected);
        let selected = self.rows.iter().position(is_selected);
        self.rows.push(Row::Room);
        self.list.move_selection(selected);
        self.width = None;
    }

    fn refresh(&mut self, frame: &Frame<'_>, width: f32) {
        if self.width == Some(width) {
            return;
        }
        if self.width.is_none() {
            let selected = self.selected();
            self.lay_out_again(selected.as_deref());
        }
        let Some(all) = &self.all else { return };
        let mut top = 0.;
        self.tops = vec![top];
        for row in &self.rows {
            top += match *row {
                Row::Room => MARGIN,
                Row::Project(at) => project_height(width, &all[at]),
                Row::Said(at) => {
                    let lines = frame.paragraph_lines(self.said(&all[at].path), tree_width(width), TEXT).max(1);
                    lines as f32 * LINE + AIR * 2.
                }
                Row::Tree(at, tree) => self.tree(all, at, tree).map_or(0., |tree| tree_height(frame, width, tree)),
            };
            self.tops.push(top);
        }
        self.headings =
            (0..self.rows.len()).filter(|&row| matches!(self.rows[row], Row::Room | Row::Said(_))).collect();
        self.width = Some(width);
    }

    fn tree<'a>(&'a self, all: &[Project], at: usize, tree: usize) -> Option<&'a Tree> {
        match self.trees.get(&all.get(at)?.path)? {
            Trees::Known(trees) => trees.get(tree),
            _ => None,
        }
    }

    fn said(&self, path: &str) -> &str {
        match self.trees.get(path) {
            Some(Trees::Problem(problem)) => problem,
            _ => words::ASKING,
        }
    }

    // MARK: Drawing

    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        self.listen(state);
        let mut actions = Vec::new();
        frame.within(area, |frame| {
            let mut space = Space(area);
            self.head(frame, look, &mut space, &mut actions);
            if self.shown.is_empty() {
                self.nothing(frame, look, space.column().0);
            } else {
                self.choosing(frame, look, space, state, &mut actions);
            }
        });
        if !actions.is_empty() {
            frame.request_animation();
        }
        actions.into_iter().for_each(|action| self.act(action, state));
    }

    fn act(&mut self, action: Action, state: &mut State) {
        let path = |at: usize| self.path(at).map(str::to_owned);
        match action {
            Action::Sort(sort) => {
                self.sort = sort;
                self.arrange();
                self.list.scroll_to_top();
            }
            Action::Open(at) => {
                let Some(path) = path(at) else { return };
                if self.trees.contains_key(&path) {
                    self.lay_out_without(&path);
                } else {
                    self.ask_git(path, state);
                }
            }
            Action::Clean(at) => {
                if let Some(path) = path(at) {
                    state.open_clean_up(words::builds(&path));
                }
            }
            Action::Explore(at) => {
                if let Some(path) = path(at) {
                    state.show_in_explorer(path);
                }
            }
            Action::Remove(at, tree) => {
                let (Some(all), Some(path)) = (&self.all, path(at)) else { return };
                if let Some(tree) = self.tree(all, at, tree) {
                    state.ask_to_remove_tree(tree.clone(), path.clone());
                    self.asked = Some(path);
                }
            }
        }
    }

    /// Its worktrees don't show any more, and it's the one that's selected if
    /// one of them was.
    fn lay_out_without(&mut self, path: &str) {
        let selected = self.selected();
        self.trees.remove(path);
        self.lay_out_again(selected.as_deref());
    }

    fn head(&mut self, frame: &mut Frame<'_>, look: &Look, space: &mut Space, actions: &mut Vec<Action>) {
        let p = &look.palette;
        let mut column = Space(space.column().0);
        column.top(MARGIN, 0.);
        let line = column.top(TALL, 0.);
        ui::text(frame, line, "Projects", HEADING, p.text);
        column.paragraph(frame, words::NOTE, TEXT, p.quiet, GAP);

        let buttons: Vec<_> = (SORTS..)
            .zip(words::SORTS)
            .map(|(id, (sort, label))| (id, Button { label, chosen: Some(self.sort == sort), ..Button::default() }))
            .collect();
        let width = column.0.width;
        let is_wide = ui::flow_width(frame, &buttons) + GAP + SEARCH_WIDTH <= width;
        let mut ways = Space(Rect { height: f32::MAX, ..column.0 });
        if let Some(at) = ui::flow(frame, look, &mut ways, &buttons) {
            actions.push(Action::Sort(words::SORTS[at].0));
        }
        let field = if is_wide {
            Space(column.top(CONTROL, GAP)).right(SEARCH_WIDTH, 0.)
        } else {
            column.top(ui::flow_height(frame, width, &buttons), BETWEEN);
            column.top(CONTROL, GAP)
        };
        let answer = ui::search_field(frame, look, (SEARCH, CLEAR), field, words::FILTER, &mut self.search);
        let is_left = frame.focused_id() == Some(SEARCH) && frame.pressed_key(Key::Escape);
        if answer.is_cleared || is_left && !self.search.is_empty() {
            self.search.set_text("");
            frame.request_animation();
        }
        if self.search.text() != self.query {
            self.query = self.search.text().to_owned();
            self.arrange();
            self.list.scroll_to_top();
        }
        // On to what was found.
        if answer.is_submitted && !self.shown.is_empty() {
            self.list.select(Some(0));
            frame.request_focus(LIST);
        }
        space.top(column.0.y - space.0.y, 0.);
    }

    fn nothing(&self, frame: &mut Frame<'_>, look: &Look, column: Rect) {
        let Some(all) = &self.all else {
            let said = self.error.as_deref().unwrap_or(words::READING);
            let height = frame.paragraph_lines(said, column.width - INSET * 2., TEXT).max(1) as f32 * LINE + INSET * 2.;
            let surface = Rect { height, ..column };
            ui::surface(frame, look, surface);
            return frame.paragraph(Space(surface).inset(INSET, INSET).0, said, look.palette.quiet, TEXT, LINE);
        };
        let surface = Rect { height: 200., ..column };
        ui::surface(frame, look, surface);
        let (icon, title, note) = words::nothing(!all.is_empty());
        ui::empty(frame, look, Space(surface).inset(INSET, 0.).0, icon, title, note);
    }

    fn choosing(&mut self, frame: &mut Frame<'_>, look: &Look, space: Space, state: &State, actions: &mut Vec<Action>) {
        self.refresh(frame, space.column().0.width);
        let mut list = std::mem::take(&mut self.list);
        self.rows(frame, look, space, (&mut list, state), actions);
        self.list = list;
    }

    fn rows(
        &self,
        frame: &mut Frame<'_>,
        look: &Look,
        space: Space,
        (selection, state): (&mut PickListState, &State),
        actions: &mut Vec<Action>,
    ) {
        let column = space.column().0;
        let Some(all) = &self.all else { return };
        let is_arrow = frame.pressed_key(Key::Down) || frame.pressed_key(Key::Up);
        if state.are_arrows_free && is_arrow {
            frame.request_focus(LIST);
        }
        let is_busy = state.job.is_some();
        let can_go = |at: usize, tree: usize| self.tree(all, at, tree).is_some_and(|t| t.blocked.is_none()) && !is_busy;
        if frame.focused_id() == Some(LIST)
            && let Some(Row::Project(at) | Row::Said(at) | Row::Tree(at, _)) =
                selection.selected().and_then(|row| self.rows.get(row)).copied()
        {
            let (project, is_open) = (&all[at], self.trees.contains_key(&all[at].path));
            let key = if is_open { Key::Left } else { Key::Right };
            if project.worktrees > 0 && frame.pressed_key(key) {
                actions.push(Action::Open(at));
            }
            if !project.folders.is_empty() && frame.pressed_key(Key::Character('c')) {
                actions.push(Action::Clean(at));
            }
        }
        let list = PickList {
            label: "Projects",
            height: space.0.height,
            row_height: LINE,
            count: self.rows.len(),
            tops: &self.tops,
            headings: &self.headings,
            margin: column.x - space.0.x,
            plain: true,
        };
        let mut answer = None;
        frame.within(space.0, |frame| {
            answer = Some(frame.pick_list(LIST, list, selection, |frame, part| {
                let row = self.rows[part.index];
                let is_last = matches!(self.rows.get(part.index + 1), None | Some(Row::Room));
                let (is_first, bounds) = (part.index == 0, part.bounds);
                if row != Row::Room {
                    surface_of(frame, look, &part, (is_first, is_last));
                }
                match row {
                    Row::Room => {}
                    Row::Project(at) => {
                        let is_open = self.trees.contains_key(&all[at].path);
                        if !is_first {
                            ui::hairline(frame, look, Space(bounds).inset(INSET, 0.).0);
                        }
                        project_row(frame, look, bounds, (at, &all[at], is_open), actions);
                    }
                    Row::Said(at) => {
                        let place = Space(bounds).inset(INSET, AIR).0;
                        let place = Rect { x: place.x + MARK + GAP, width: tree_width(column.width), ..place };
                        frame.paragraph(place, self.said(&all[at].path), look.palette.quiet, TEXT, LINE);
                    }
                    Row::Tree(at, tree) => {
                        let Some(shown) = self.tree(all, at, tree) else { return };
                        if tree_row(frame, look, bounds, shown, can_go(at, tree)) {
                            actions.push(Action::Remove(at, tree));
                        }
                    }
                }
            }));
        });
        let Some(answer) = answer else { return };
        if answer.changed {
            frame.request_animation();
        }
        match answer.opened.map(|row| self.rows[row]) {
            Some(Row::Project(at)) => actions.push(Action::Explore(at)),
            // By key only: a double click is too easily made for this.
            Some(Row::Tree(at, tree)) if answer.clicked.is_none() && can_go(at, tree) => {
                actions.push(Action::Remove(at, tree));
            }
            _ => {}
        }
    }
}

// MARK: The rows

/// One for all of them, drawn row by row.
fn surface_of(frame: &mut Frame<'_>, look: &Look, part: &PickRow, (is_first, is_last): (bool, bool)) {
    let p = &look.palette;
    let (top, bottom) = (if is_first { 8. } else { 0. }, if is_last { 8. } else { 0. });
    frame.paint_asym_rect(part.bounds, top, bottom, p.shoal);
    if part.selected {
        frame.paint_asym_rect(part.bounds, top, bottom, p.text.opacity(0.08));
    }
}

fn project_height(width: f32, project: &Project) -> f32 {
    let has_buttons = project.worktrees > 0 || !project.folders.is_empty();
    let under = if width < WIDE && has_buttons { BETWEEN + CONTROL } else { 0. };
    AIR * 2. + LINE * 3. + under
}

fn size_width(frame: &Frame<'_>) -> f32 {
    frame.text_width("888.8 MB", SIZE).ceil() + 1.
}

fn project_row(
    frame: &mut Frame<'_>,
    look: &Look,
    bounds: Rect,
    (at, project, is_open): (usize, &Project, bool),
    actions: &mut Vec<Action>,
) {
    let p = &look.palette;
    let id = |what: &str| ui::id_of(what, &project.path);
    let space = Space(bounds).inset(INSET, AIR);
    let words_height = LINE * 3.;
    let mut line = Space(Rect { height: words_height, ..space.0 });
    let under = Space(Rect { y: space.0.y + words_height + BETWEEN, height: CONTROL, ..space.0 });
    let is_wide = bounds.width >= WIDE;

    let place = Rect { height: LINE, ..line.left(MARK, GAP) };
    ui::icon(frame, words::icon(project), place, MARK, p.depth[3]);
    let (label, icon) = ("Show in Explorer", Some("folder-tree"));
    let explore = Button { label, icon, is_icon_only: true, ..Button::default() };
    let place = line.right(CONTROL, BETWEEN);
    let place = middle(if is_wide { place } else { Rect { height: LINE, ..place } }, CONTROL);
    if explore.in_row(frame, look, id("explore"), place) {
        actions.push(Action::Explore(at));
    }
    let clean_hint = format!("{} (C)", words::CLEAN_HINT);
    let clean = Button { label: words::CLEAN, hint: &clean_hint, ..Button::default() };
    let trees_label = words::worktrees(project);
    let mark = Some(if is_open { "chevron-down" } else { "chevron-right" });
    let trees = Button { label: &trees_label, icon: mark, ..Button::default() };
    let (clean_width, trees_width) = (clean.width(frame), trees.width(frame));
    // Kept free where there's nothing to clean, so the sizes are on one edge.
    let mut side = Space(Rect { x: under.0.x + MARK + GAP, width: under.0.width - MARK - GAP, ..under.0 });
    let clean_place = if is_wide { line.right(clean_width, GAP) } else { side.0 };
    let size_place = line.right(size_width(frame), GAP);
    if let Some(size) = words::size(project) {
        // "at least 3 GB" needs more.
        let width = frame.text_width(&size, SIZE).ceil() + 1.;
        let more = (width - size_place.width).max(0.);
        line.right(more, 0.);
        let place = Rect { x: size_place.x - more, width: size_place.width + more, ..size_place };
        let place = if is_wide { middle(place, LINE) } else { Rect { height: LINE, ..place } };
        ui::text(frame, place, &size, SIZE, p.text);
    }
    if project.worktrees > 0 {
        let place = if is_wide { line.right(trees_width, GAP) } else { side.left(trees_width, BETWEEN) };
        if trees.in_row(frame, look, id("trees"), middle(place, CONTROL)) {
            actions.push(Action::Open(at));
        }
    }
    if !project.folders.is_empty() {
        let place = if is_wide { clean_place } else { side.left(clean_width, 0.) };
        if clean.in_row(frame, look, id("clean"), middle(place, CONTROL)) {
            actions.push(Action::Clean(at));
        }
    }
    let place = line.top(LINE, 0.);
    let name = ui::shortened_in_the_middle(frame, project.name(), place.width, MEDIUM);
    ui::text(frame, place, &name, MEDIUM, p.text);
    let place = line.top(LINE, 0.);
    let path = ui::shortened_in_the_middle(frame, &text::path(&project.path), place.width, TEXT);
    ui::text(frame, place, &path, TEXT, p.quiet);
    let note = if is_wide { line.0 } else { Rect { width: under.0.width - MARK - GAP, ..line.0 } };
    ui::text(frame, note, &words::note(project), TEXT, p.quiet);
}

const REMOVE: Button<'_> = Button {
    label: words::REMOVE,
    icon: None,
    is_icon_only: false,
    is_link: false,
    is_primary: false,
    is_destructive: false,
    chosen: None,
    is_disabled: false,
    hint: "",
};

/// What a worktree has for its words, in a list this wide.
fn tree_width(width: f32) -> f32 {
    width - INSET * 2. - MARK - GAP
}

/// For what's said about one: beside its size and its button, or under the
/// one and over the other.
fn tree_words(frame: &Frame<'_>, width: f32) -> f32 {
    let side = if width < WIDE { 0. } else { size_width(frame) + REMOVE.width(frame) + GAP * 2. };
    tree_width(width) - MARK - GAP - side
}

fn tree_height(frame: &Frame<'_>, width: f32, tree: &Tree) -> f32 {
    let words_width = tree_words(frame, width);
    let lines = |text: &str| frame.paragraph_lines(text, words_width, TEXT).max(1);
    let lines = 2 + lines(words::verdict(tree)) + tree.unpushed.as_deref().map_or(0, lines);
    let under = if width < WIDE { BETWEEN + CONTROL } else { 0. };
    AIR * 2. + LINE * lines as f32 + under
}

/// Returns whether its button was clicked.
fn tree_row(frame: &mut Frame<'_>, look: &Look, bounds: Rect, tree: &Tree, can_go: bool) -> bool {
    let p = &look.palette;
    let mut space = Space(bounds).inset(INSET, AIR);
    space.left(MARK, GAP);
    let (icon, color) = if tree.blocked.is_some() { ("lock", p.blocked) } else { ("circle-check", p.safe) };
    let place = Rect { height: LINE, ..space.left(MARK, GAP) };
    ui::icon(frame, icon, place, 16., color);
    let button = Button { is_disabled: !can_go, ..REMOVE };
    let width = button.width(frame);
    let is_wide = bounds.width >= WIDE;
    let place = if is_wide {
        // In line with its size and its name.
        middle(Rect { height: LINE, ..space.right(width, GAP) }, CONTROL)
    } else {
        Rect { width, ..space.bottom(CONTROL, BETWEEN) }
    };
    let is_clicked = button.in_row(frame, look, ui::id_of("remove", &tree.tree.path), place);
    let mut names = Space(Rect { height: LINE * 2., ..space.0 });
    let place = Rect { height: LINE, ..names.right(size_width(frame), GAP) };
    if let Some(bytes) = tree.bytes {
        ui::text(frame, place, &format::bytes(bytes), SIZE, p.text);
    }
    let line = names.top(LINE, 0.);
    let name = ui::shortened_in_the_middle(frame, tree.tree.label(), line.width, MEDIUM);
    ui::text(frame, line, &name, MEDIUM, p.text);
    let line = names.0;
    let path = ui::shortened_in_the_middle(frame, &text::path(&tree.tree.path), line.width, TEXT);
    ui::text(frame, line, &path, TEXT, p.quiet);
    space.top(LINE * 2., 0.);
    space.0.width = tree_words(frame, bounds.width);
    space.paragraph(frame, words::verdict(tree), TEXT, p.quiet, 0.);
    if let Some(unpushed) = &tree.unpushed {
        space.paragraph(frame, unpushed, TEXT, p.quiet, 0.);
    }
    is_clicked
}

fn middle(place: Rect, height: f32) -> Rect {
    Rect { y: place.y + (place.height - height) / 2., height, ..place }
}

#[cfg(test)]
pub mod tests {
    use ballast_core::artifacts::ArtifactKind;
    use ballast_core::catalog::{Category, CleanAction, Found, Target};
    use ballast_core::reclaim::Reclaim;
    use ballast_core::worktrees::Worktree;

    use super::*;

    fn project(path: &str, bytes: i64, worktrees: usize, changed: Option<i64>) -> Project {
        let build = format!("{path}/node_modules");
        let target = Target::new(&build, &build, Category::Artifacts, Some(CleanAction::Remove));
        let mut found = Found::new(target, bytes);
        (found.kind, found.measured) = (Some(ArtifactKind::NodeModules), Some(Reclaim::exactly(bytes)));
        let folders = if bytes > 0 { vec![found] } else { Vec::new() };
        Project { path: path.into(), is_repository: true, folders, worktrees, changed }
    }

    pub fn tree(name: &str, blocked: Option<&str>, unpushed: Option<&str>) -> Tree {
        let tree = Worktree {
            path: format!("/h/trees/{name}"),
            head: "1".into(),
            branch: Some(format!("refs/heads/{name}")),
            is_main: false,
            is_locked: false,
            is_prunable: false,
        };
        Tree {
            tree,
            bytes: Some(40_000_000),
            blocked: blocked.map(str::to_owned),
            unpushed: unpushed.map(str::to_owned),
        }
    }

    /// Projects nobody has, and as many more as asked for: nothing is read.
    pub fn of(more: usize) -> Projects {
        let long = "a-name-that-is-longer-than-any-window-is-wide-and-then-some-more-of-it-to-be-sure";
        let mut all = vec![
            project("/h/work/shop", 900_000_000, 2, Some(1_700_000_000)),
            project(&format!("/h/work/{long}"), 500_000_000, 0, None),
            project("/h/work/notes", 0, 0, Some(1_600_000_000)),
        ];
        all.extend(
            (0..more).map(|i| project(&format!("/h/old/p{i:03}"), 1_000_000 - i as i64, 0, Some(1_500_000_000))),
        );
        let mut projects = Projects { all: Some(all), read_from: Some(0), ..Projects::default() };
        projects.arrange();
        projects
    }

    pub fn still() -> Projects {
        of(40)
    }

    /// As if Git had answered.
    pub fn answer(projects: &mut Projects, trees: Result<Vec<Tree>>) {
        let trees = trees.map_or_else(|error| Trees::Problem(error.to_string()), Trees::Known);
        projects.trees.insert("/h/work/shop".into(), trees);
        projects.width = None;
    }

    pub fn is_asking_git(projects: &Projects) -> bool {
        projects.trees.values().any(|trees| matches!(trees, Trees::Reading(_)))
    }

    /// As if the index had been read and there was nothing in it.
    pub fn none() -> Projects {
        Projects { all: Some(Vec::new()), read_from: Some(0), ..Projects::default() }
    }

    /// What was read is from this index.
    pub fn is_from(projects: &mut Projects, index: u64) {
        (projects.read_from, projects.reading) = (Some(index), None);
    }
}
