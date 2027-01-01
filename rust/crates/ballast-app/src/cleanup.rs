//! The Clean Up page: which rows it shows, what may be ticked, and what
//! would really be cleaned.

use std::collections::{HashMap, HashSet};

use ballast_core::artifacts::ArtifactKind;
use ballast_core::catalog::{Catalog, Category, CleanAction};
use ballast_core::cleaner::PlanItem;
use ballast_core::paths;
use ballast_core::reclaim::Reclaim;
use ballast_core::safety::Level;
use ballast_core::suggestions::{self, Suggestion};

use super::text::TRASH;

/// The verdicts as people read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Filter {
    All,
    Ready,
    QuitFirst,
    YourCall,
}

impl Filter {
    pub const ALL: [Self; 4] = [Self::All, Self::Ready, Self::QuitFirst, Self::YourCall];

    pub fn title(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Ready => "Ready",
            Self::QuitFirst => "Quit an app first",
            Self::YourCall => "Your call",
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            Self::All => "Everything Ballast found, by kind. Nothing goes until you confirm.",
            Self::Ready => "Apps and tools make these again when they need them.",
            Self::QuitFirst => "In use right now. Close the app, then check again.",
            Self::YourCall => "Look at these first. Nothing here is ticked for you.",
        }
    }

    fn of(item: &PlanItem) -> Self {
        // Emptying the Trash can't be undone: never among what comes back.
        match item.safety.level {
            _ if item.action == CleanAction::EmptyTrash => Self::YourCall,
            Level::Safe => Self::Ready,
            Level::QuitFirst => Self::QuitFirst,
            Level::Caution | Level::Blocked => Self::YourCall,
        }
    }
}

/// A verdict in the words people see.
pub fn verdict(level: Level) -> &'static str {
    match level {
        Level::Safe => "Safe to clean",
        Level::QuitFirst => "Quit the app first",
        Level::Caution => "Check first",
        Level::Blocked => "Protected",
    }
}

/// The verdict an item is drawn with. Emptying the Trash breaks nothing, but
/// a check mark would say it can be undone.
pub fn shown_level(item: &PlanItem) -> Level {
    if item.action == CleanAction::EmptyTrash { Level::Caution.max(item.safety.level) } else { item.safety.level }
}

/// Blocked and quit-first items have no tick box at all.
pub fn can_tick(item: &PlanItem) -> bool {
    !item.safety.stops()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Section {
        category: Category,
        count: usize,
        reclaim: Reclaim,
    },
    /// Build folders of one kind, which can be opened.
    Fold {
        kind: ArtifactKind,
        items: Vec<usize>,
        is_open: bool,
    },
    Item {
        index: usize,
        is_inside: bool,
    },
}

/// What the page is showing.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub filter: Filter,
    pub query: String,
    pub open: HashSet<ArtifactKind>,
}

impl Default for View {
    fn default() -> Self {
        Self { filter: Filter::All, query: String::new(), open: HashSet::new() }
    }
}

/// The page's rows: sections by category, what can be ticked first and the
/// biggest on top, build folders folded by kind.
pub fn lines(list: &[Suggestion], view: &View) -> Vec<Line> {
    let query = view.query.trim().to_lowercase();
    let matches = |s: &Suggestion| {
        let kind = s.found.kind.map_or("", ArtifactKind::title);
        (view.filter == Filter::All || Filter::of(&s.item) == view.filter)
            && [&s.item.name, &s.item.path, kind].iter().any(|text| text.to_lowercase().contains(&query))
    };
    let mut lines = Vec::new();
    for category in Category::ALL {
        let mut found: Vec<usize> =
            (0..list.len()).filter(|i| list[*i].found.target.category == category && matches(&list[*i])).collect();
        if found.is_empty() {
            continue;
        }
        let order = |i: &usize| {
            let item = &list[*i].item;
            (!can_tick(item), -item.reclaim.most().max(item.bytes))
        };
        found.sort_by_key(order);
        lines.push(Line::Section { category, count: found.len(), reclaim: total(list, &found) });

        let mut entries: Vec<(ArtifactKind, Vec<usize>)> = Vec::new();
        let mut rows: Vec<(i64, Line)> = Vec::new();
        for index in found {
            // Only what can be ticked folds: the rest needs its reason read.
            match list[index].found.kind.filter(|_| can_tick(&list[index].item)) {
                Some(kind) => match entries.iter_mut().find(|e| e.0 == kind) {
                    Some(entry) => entry.1.push(index),
                    None => entries.push((kind, vec![index])),
                },
                None => {
                    let item = &list[index].item;
                    let rank = if can_tick(item) { item.bytes } else { i64::MIN + item.bytes };
                    rows.push((rank, Line::Item { index, is_inside: false }));
                }
            }
        }
        for (kind, items) in entries {
            let bytes = items.iter().map(|i| list[*i].item.bytes).sum();
            // A search shows what it found.
            let is_open = view.open.contains(&kind) || !query.is_empty();
            rows.push((bytes, Line::Fold { kind, items, is_open }));
        }
        rows.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
        for (_, line) in rows {
            let inside = match &line {
                Line::Fold { items, is_open: true, .. } => items.clone(),
                _ => Vec::new(),
            };
            lines.push(line);
            lines.extend(inside.into_iter().map(|index| Line::Item { index, is_inside: true }));
        }
    }
    lines
}

pub fn total(list: &[Suggestion], of: &[usize]) -> Reclaim {
    Reclaim::total(of.iter().map(|i| list[*i].item.reclaim))
}

/// How many suggestions each filter shows.
pub fn count(list: &[Suggestion], filter: Filter) -> usize {
    list.iter().filter(|s| filter == Filter::All || Filter::of(&s.item) == filter).count()
}

/// Why a list is empty: a title, a sentence, and whether showing everything
/// would help. `has_list` says that the last scan could be read.
pub fn nothing(view: &View, has_list: bool, is_loading: bool, are_settings_broken: bool) -> (String, String, bool) {
    let (title, note, is_narrowed) = match view.query.trim() {
        _ if !has_list && is_loading => ("Looking for what can go".into(), "One moment.", false),
        _ if !has_list && are_settings_broken => {
            ("Nothing can be listed".into(), "The settings have to be readable first. Then check again.", false)
        }
        _ if !has_list => ("The last scan couldn't be read".into(), "Scan again to list what can go.", false),
        "" if view.filter == Filter::All => {
            ("Nothing to clean".into(), "Caches and build files show up here as apps and tools make them.", false)
        }
        "" => (format!("Nothing under “{}”", view.filter.title()), "Ballast looks again after every scan.", true),
        query => {
            (format!("Nothing matches “{query}”"), "Try part of an app's name, a folder's name or its path.", true)
        }
    };
    (title, note.into(), is_narrowed)
}

/// Paths a person ticked. What's shown as ticked is what's cleaned: a path
/// that can't be ticked any more simply isn't.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ticks(HashSet<String>);

/// A tick box standing for several rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    Off,
    Some,
    On,
}

impl Ticks {
    pub fn has(&self, item: &PlanItem) -> bool {
        can_tick(item) && self.0.contains(&item.path)
    }

    pub fn set(&mut self, item: &PlanItem, on: bool) {
        if on && can_tick(item) {
            self.0.insert(item.path.clone());
        } else {
            self.0.remove(&item.path);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Everything that's safe and comes back on its own, like
    /// `ballast clean --safe`.
    pub fn tick_safe(&mut self, list: &[Suggestion], catalog: &Catalog) {
        self.0.extend(suggestions::safe(list, catalog).into_iter().map(|s| s.item.path.clone()));
    }

    pub fn state<'a>(&self, items: impl IntoIterator<Item = &'a PlanItem>) -> Tick {
        let (mut on, mut all) = (0, 0);
        for item in items {
            all += 1;
            on += usize::from(self.has(item));
        }
        match on {
            0 => Tick::Off,
            _ if on == all => Tick::On,
            _ => Tick::Some,
        }
    }

    /// Forgets what's gone or can't be cleaned any more, so a tick never
    /// comes back to life later.
    pub fn keep(&mut self, items: &[&PlanItem]) {
        let there: HashSet<&str> = items.iter().filter(|i| can_tick(i)).map(|i| i.path.as_str()).collect();
        self.0.retain(|p| there.contains(p.as_str()));
    }

    /// What's ticked, ready to clean: outermost only, so nothing is cleaned
    /// or counted twice. Emptying the Trash comes first, before other items
    /// go into it.
    pub fn chosen<'a>(&self, items: impl IntoIterator<Item = &'a PlanItem>, catalog: &Catalog) -> Vec<PlanItem> {
        let mut ticked: Vec<&PlanItem> = items.into_iter().filter(|i| self.has(i)).collect();
        ticked.sort_by(|a, b| a.path.cmp(&b.path));
        ticked.dedup_by(|a, b| a.path == b.path);
        let mut kept: Vec<PlanItem> = Vec::new();
        // Looked up by the folders around it: there can be thousands.
        let mut at: HashMap<&str, usize> = HashMap::new();
        for item in ticked {
            let mut around = std::iter::successors(paths::parent(&item.path), |p| paths::parent(p));
            let is_covered = around
                .any(|folder| at.get(folder).is_some_and(|i| catalog.covers(folder, &kept[*i].action, &item.path)));
            if !is_covered {
                at.insert(&item.path, kept.len());
                kept.push(PlanItem { included: true, ..item.clone() });
            }
        }
        kept.sort_by_key(|i| (i.action != CleanAction::EmptyTrash, std::cmp::Reverse(i.bytes)));
        kept
    }
}

/// What a row's size column says.
pub fn figure(item: &PlanItem) -> String {
    match item.reclaim.phrase() {
        Some(_) => ballast_core::format::bytes(item.reclaim.most()),
        // Only the tool knows how much of it goes.
        None => format!("in {}", ballast_core::format::bytes(item.bytes)),
    }
}

/// The second line of a row: why.
pub fn reason(item: &PlanItem) -> String {
    match &item.action {
        CleanAction::EmptyTrash if item.safety.level == Level::Safe => {
            format!("Permanently deletes what's in the {TRASH}, including on connected drives.")
        }
        // Written for a terminal, where commands stand in backticks.
        _ => item.safety.reason.replace('`', ""),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use ballast_core::catalog::{Found, Target};
    use ballast_core::safety::Safety;
    use ballast_core::system::System;

    pub fn item(path: &str, action: CleanAction, safety: Safety) -> PlanItem {
        PlanItem {
            name: ballast_core::paths::name(path).into(),
            path: path.into(),
            bytes: 1000,
            reclaim: Reclaim::unmeasured(1000, &action),
            action,
            is_directory: true,
            safety,
            included: false,
        }
    }

    pub fn suggestion(path: &str, category: Category, bytes: i64, safety: Safety) -> Suggestion {
        let mut item = item(path, CleanAction::Remove, safety);
        (item.bytes, item.reclaim) = (bytes, Reclaim::exactly(bytes));
        let mut found = Found::new(Target::new(path, path, category, Some(CleanAction::Remove)), bytes);
        if path.ends_with("node_modules") {
            found.kind = Some(ArtifactKind::NodeModules);
        }
        Suggestion { found, item }
    }

    fn list() -> Vec<Suggestion> {
        use Category::*;
        let safe = || Safety::safe("Comes back");
        vec![
            suggestion("/h/.cache/a", Caches, 10, safe()),
            suggestion("/h/.cache/chrome", Caches, 90, Safety { level: Level::QuitFirst, ..safe() }),
            suggestion("/h/p/node_modules", Artifacts, 5, safe()),
            suggestion("/h/q/node_modules", Artifacts, 50, safe()),
            suggestion("/h/r/node_modules", Artifacts, 70, Safety::blocked("Protected")),
            suggestion("/h/old", Stale, 500, Safety::caution("Look first")),
        ]
    }

    #[test]
    fn an_empty_list_says_why() {
        let all = View::default();
        let title = |view: &View, has_list, is_loading, broken| nothing(view, has_list, is_loading, broken).0;
        assert_eq!(title(&all, false, true, false), "Looking for what can go");
        assert_eq!(title(&all, false, false, true), "Nothing can be listed");
        assert_eq!(title(&all, false, false, false), "The last scan couldn't be read");
        assert_eq!(title(&all, true, false, false), "Nothing to clean");
        let ready = View { filter: Filter::Ready, ..View::default() };
        assert!(nothing(&ready, true, false, false).2);
        let query = View { query: " zzz ".into(), ..View::default() };
        assert_eq!(title(&query, true, false, false), "Nothing matches “zzz”");
    }

    fn shown(list: &[Suggestion], view: &View) -> Vec<String> {
        lines(list, view)
            .iter()
            .map(|line| match line {
                Line::Section { category, count, .. } => format!("# {category:?} {count}"),
                Line::Fold { items, is_open, .. } => format!("> {} {is_open}", items.len()),
                Line::Item { index, .. } => list[*index].item.path.clone(),
            })
            .collect()
    }

    #[test]
    fn sections_by_category_with_what_can_go_first() {
        let list = list();
        let mut view = View::default();
        assert_eq!(
            shown(&list, &view),
            [
                "# Caches 2",
                "/h/.cache/a",
                "/h/.cache/chrome",
                "# Artifacts 3",
                "> 2 false",
                "/h/r/node_modules",
                "# Stale 1",
                "/h/old"
            ]
        );
        view.open.insert(ArtifactKind::NodeModules);
        view.filter = Filter::Ready;
        assert_eq!(
            shown(&list, &view),
            ["# Caches 1", "/h/.cache/a", "# Artifacts 2", "> 2 true", "/h/q/node_modules", "/h/p/node_modules"]
        );
        view = View { query: " H/Q ".into(), ..View::default() };
        assert_eq!(shown(&list, &view), ["# Artifacts 1", "> 1 true", "/h/q/node_modules"]);
        assert_eq!(Filter::ALL.map(|f| count(&list, f)), [6, 3, 1, 2]);
    }

    #[test]
    fn blocked_and_open_things_cannot_be_ticked_or_cleaned() {
        let list = list();
        let catalog = Catalog::new(System::Linux, "/h");
        let mut ticks = Ticks::default();
        for s in &list {
            ticks.set(&s.item, true);
        }
        let paths = |ticks: &Ticks, list: &[Suggestion]| -> Vec<String> {
            ticks.chosen(list.iter().map(|s| &s.item), &catalog).into_iter().map(|i| i.path).collect()
        };
        assert_eq!(paths(&ticks, &list), ["/h/old", "/h/q/node_modules", "/h/.cache/a", "/h/p/node_modules"]);
        assert!(ticks.chosen(list.iter().map(|s| &s.item), &catalog).iter().all(PlanItem::is_ready));

        // The verdict got stricter since it was ticked.
        let mut later = list.clone();
        later[0].item.safety = Safety::blocked("Protected now");
        assert!(!paths(&ticks, &later).contains(&"/h/.cache/a".to_owned()));
        ticks.keep(&later.iter().map(|s| &s.item).collect::<Vec<_>>());
        assert!(!paths(&ticks, &list).contains(&"/h/.cache/a".to_owned()), "a dropped tick stays dropped");
    }

    #[test]
    fn nested_items_go_with_the_one_around_them_and_the_trash_goes_first() {
        let catalog = Catalog::new(System::Linux, "/h");
        let safe = || Safety::safe("");
        let items = [
            item("/h/p/dist", CleanAction::Remove, safe()),
            item("/h/p", CleanAction::Remove, Safety::caution("")),
            item("/h/.local/share/Trash", CleanAction::EmptyTrash, safe()),
            item("/h/.cache", CleanAction::Contents, safe()),
            item("/h/.cache/yarn", CleanAction::Remove, safe()),
        ];
        let mut ticks = Ticks::default();
        items.iter().for_each(|i| ticks.set(i, true));
        let chosen: Vec<String> = ticks.chosen(&items, &catalog).into_iter().map(|i| i.path).collect();
        // Emptying ~/.cache keeps what's listed on its own, so both stay.
        assert_eq!(chosen, ["/h/.local/share/Trash", "/h/.cache", "/h/.cache/yarn", "/h/p"]);
    }

    #[test]
    fn safe_ticks_only_what_comes_back() {
        let (list, catalog) = (list(), Catalog::new(System::Linux, "/h"));
        let mut ticks = Ticks::default();
        ticks.tick_safe(&list, &catalog);
        let on: Vec<bool> = list.iter().map(|s| ticks.has(&s.item)).collect();
        assert_eq!(on, [true, false, true, true, false, false]);
        assert_eq!(ticks.state([&list[2].item, &list[3].item]), Tick::On);
        ticks.set(&list[2].item, false);
        assert_eq!(ticks.state([&list[2].item, &list[3].item]), Tick::Some);
        assert_eq!(ticks.state([&list[5].item]), Tick::Off);
    }
}
