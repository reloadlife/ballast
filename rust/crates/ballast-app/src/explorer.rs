//! The Explorer: one folder at a time, as a list and as a map.

use ballast_core::files::WalkFile;
use ballast_core::index::DirRow;
use ballast_core::{format, paths};

use super::text::{self, plural};

/// A folder, or one of the big files the index lists by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The folder's row; None for a file.
    pub id: Option<i64>,
    pub name: String,
    /// Display path.
    pub path: String,
    pub bytes: i64,
    pub files: i64,
    pub changed: i64,
    /// Couldn't be read, so its size isn't known.
    pub is_locked: bool,
}

impl Entry {
    pub fn folder(row: DirRow, parent: &str) -> Self {
        Self {
            id: Some(row.id),
            path: paths::join(parent, &row.name),
            name: row.name,
            bytes: row.total,
            files: row.files,
            changed: row.newest,
            is_locked: row.err != 0,
        }
    }
    pub fn file(file: WalkFile, parent: &str) -> Self {
        Self {
            id: None,
            path: paths::join(parent, &file.name),
            name: file.name,
            bytes: file.bytes,
            files: 1,
            changed: file.modified,
            is_locked: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BigFile {
    pub name: String,
    pub path: String,
    pub bytes: i64,
    pub changed: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Size,
    Name,
    Changed,
}

/// An open folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPage {
    pub id: i64,
    pub path: String,
    pub bytes: i64,
    pub files: i64,
    pub is_locked: bool,
    pub trail: Vec<Crumb>,
    pub entries: Vec<Entry>,
    /// Files in this folder too small to be listed by name.
    pub small_files: i64,
    pub small_bytes: i64,
}

/// A rectangle of the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub name: String,
    pub bytes: i64,
    /// The row it stands for; None for "12 smaller folders".
    pub entry: Option<usize>,
}

/// More would be specks nobody can click.
const TILES: usize = 48;

impl FolderPage {
    pub fn new(row: DirRow, path: String, trail: Vec<DirRow>, entries: Vec<Entry>) -> Self {
        let named = entries.iter().filter(|e| e.id.is_none());
        let (count, bytes) = named.fold((0, 0), |(n, b), e| (n + 1, b + e.bytes));
        let mut page = Self {
            id: row.id,
            path,
            bytes: row.total,
            files: row.files,
            is_locked: row.err != 0,
            trail: trail.into_iter().map(|r| Crumb { id: r.id, name: r.name }).collect(),
            small_files: (row.own_files - count).max(0),
            small_bytes: (row.own - bytes).max(0),
            entries,
        };
        page.sort(Sort::Size);
        page
    }

    pub fn sort(&mut self, by: Sort) {
        match by {
            Sort::Size => self.entries.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name))),
            Sort::Name => self.entries.sort_by_cached_key(|e| (e.name.to_lowercase(), e.name.clone())),
            Sort::Changed => self.entries.sort_by_key(|e| (std::cmp::Reverse(e.changed), std::cmp::Reverse(e.bytes))),
        }
    }

    pub fn parent(&self) -> Option<i64> {
        self.trail.iter().rev().nth(1).map(|c| c.id)
    }

    pub fn largest(&self) -> i64 {
        self.entries.iter().map(|e| e.bytes).max().unwrap_or(0).max(1)
    }

    /// The map: the biggest entries, then what's left as one tile each for
    /// folders and files.
    pub fn tiles(&self) -> Vec<Tile> {
        let mut order: Vec<usize> = (0..self.entries.len()).filter(|i| self.entries[*i].bytes > 0).collect();
        order.sort_by_key(|i| std::cmp::Reverse(self.entries[*i].bytes));
        let rest = order.split_off(order.len().min(TILES));
        let tile = |i: usize| Tile { name: self.entries[i].name.clone(), bytes: self.entries[i].bytes, entry: Some(i) };
        let mut tiles: Vec<Tile> = order.into_iter().map(tile).collect();
        if !rest.is_empty() {
            let bytes = rest.iter().map(|i| self.entries[*i].bytes).sum();
            tiles.push(Tile { name: plural(rest.len(), "smaller item"), bytes, entry: None });
        }
        if self.small_bytes > 0 {
            let name = plural(self.small_files.max(1) as usize, "file");
            tiles.push(Tile { name: format!("{name} here"), bytes: self.small_bytes, entry: None });
        }
        tiles.sort_by_key(|t| std::cmp::Reverse(t.bytes));
        tiles
    }
}

/// What the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Showing {
    #[default]
    Folder,
    Search,
    LargeFiles,
    Hotspots,
}

/// One row, whatever it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub path: String,
    pub bytes: i64,
    /// Beside the name: how many files are in it, or where it is.
    pub note: String,
    /// 0 when it isn't known.
    pub changed: i64,
    pub folder: Option<i64>,
    pub is_locked: bool,
}

impl Row {
    fn found(hit: &Hit) -> Self {
        Self {
            name: hit.name.clone(),
            path: hit.path.clone(),
            bytes: hit.bytes,
            note: folder_of(&hit.path),
            changed: 0,
            folder: Some(hit.id),
            is_locked: false,
        }
    }

    pub fn icon(&self) -> &'static str {
        match self.folder {
            _ if self.is_locked => "lock",
            Some(_) => "folder",
            None => "file",
        }
    }

    pub fn size(&self) -> String {
        if self.is_locked { "Locked".into() } else { format::bytes(self.bytes) }
    }

    pub fn when(&self) -> String {
        if self.changed == 0 { String::new() } else { text::changed(self.changed) }
    }
}

fn folder_of(path: &str) -> String {
    text::path(paths::parent(path).unwrap_or(""))
}

/// Everything the page has read, and which of it the list shows.
#[derive(Debug, Default)]
pub struct View {
    pub showing: Showing,
    pub page: Option<FolderPage>,
    pub tiles: Vec<Tile>,
    pub hits: Vec<Hit>,
    pub files: Option<Vec<BigFile>>,
    pub hotspots: Option<Vec<Hit>>,
    pub sort: Sort,
}

impl View {
    /// Shows this folder from now on, in the order that was chosen.
    pub fn open(&mut self, mut page: FolderPage) {
        page.sort(self.sort);
        self.tiles = page.tiles();
        self.page = Some(page);
    }

    pub fn sort_by(&mut self, sort: Sort) {
        self.sort = sort;
        if let Some(page) = &mut self.page {
            page.sort(sort);
            self.tiles = page.tiles();
        }
    }

    pub fn count(&self) -> usize {
        match self.showing {
            Showing::Folder => self.page.as_ref().map_or(0, |p| p.entries.len()),
            Showing::Search => self.hits.len(),
            Showing::LargeFiles => self.files.as_ref().map_or(0, Vec::len),
            Showing::Hotspots => self.hotspots.as_ref().map_or(0, Vec::len),
        }
    }

    pub fn row(&self, index: usize) -> Option<Row> {
        Some(match self.showing {
            Showing::Folder => {
                let entry = self.page.as_ref()?.entries.get(index)?;
                Row {
                    name: entry.name.clone(),
                    path: entry.path.clone(),
                    bytes: entry.bytes,
                    note: entry.id.map_or_else(String::new, |_| plural(entry.files.max(0) as usize, "file")),
                    changed: entry.changed,
                    folder: entry.id,
                    is_locked: entry.is_locked,
                }
            }
            Showing::Search => Row::found(self.hits.get(index)?),
            Showing::Hotspots => Row::found(self.hotspots.as_ref()?.get(index)?),
            Showing::LargeFiles => {
                let file = self.files.as_ref()?.get(index)?;
                Row {
                    name: file.name.clone(),
                    path: file.path.clone(),
                    bytes: file.bytes,
                    note: folder_of(&file.path),
                    changed: file.changed,
                    folder: None,
                    is_locked: false,
                }
            }
        })
    }

    /// What a whole bar beside a size stands for. Never 0.
    pub fn largest(&self) -> i64 {
        match self.showing {
            Showing::Folder => self.page.as_ref().map_or(1, FolderPage::largest),
            Showing::Search => self.hits.first().map_or(1, |h| h.bytes),
            Showing::LargeFiles => self.files.iter().flatten().next().map_or(1, |f| f.bytes),
            Showing::Hotspots => self.hotspots.iter().flatten().next().map_or(1, |h| h.bytes),
        }
        .max(1)
    }

    /// The row of a folder that was open, to stay on it when going up.
    pub fn row_of(&self, folder: Option<i64>) -> Option<usize> {
        self.page.as_ref()?.entries.iter().position(|e| e.id.is_some() && e.id == folder)
    }

    /// What the page is called, with a note, while it isn't a folder.
    pub fn title(&self, query: &str) -> Option<(String, String)> {
        Some(match self.showing {
            Showing::Folder => return None,
            Showing::Search => (format!("Folders matching “{}”", query.trim()), String::new()),
            Showing::LargeFiles => {
                let sum: i64 = self.files.iter().flatten().map(|f| f.bytes).sum();
                ("The biggest files on this disk".into(), format::bytes(sum))
            }
            Showing::Hotspots => {
                let note = "The space is in these folders themselves, not in one further down.";
                ("Where space concentrates".into(), note.into())
            }
        })
    }

    /// Why the list is empty: a title and a line.
    pub fn nothing(&self, is_reading: bool) -> (&'static str, String) {
        match self.showing {
            _ if is_reading => ("Reading", "One moment.".into()),
            Showing::Search => ("No folder has that in its name", "Files aren't searched, only folders.".into()),
            Showing::LargeFiles => ("No big files", "Nothing on this disk is over 50 MB.".into()),
            Showing::Hotspots => {
                ("Spread out", "No single folder holds much by itself: the space is in many small ones.".into())
            }
            Showing::Folder => match &self.page {
                Some(page) if page.is_locked => (
                    "This folder can't be read",
                    "It belongs to the system or another account, so its size isn't known.".into(),
                ),
                Some(page) if page.small_files > 0 => {
                    ("No folders in here", format!("Only {}.", plural(page.small_files as usize, "file")))
                }
                _ => ("Nothing in here", "This folder is empty.".into()),
            },
        }
    }

    /// A tile in words, or what to do with one.
    pub fn about_tile(&self, tile: Option<usize>) -> String {
        let whole = self.page.as_ref().map_or(0, |p| p.bytes);
        match tile.and_then(|i| self.tiles.get(i)) {
            Some(tile) => {
                format!("{} · {} · {}", tile.name, format::bytes(tile.bytes), text::percent(tile.bytes, whole))
            }
            None => "Click to select, double-click to open".into(),
        }
    }
}

/// How many folders after the first a trail leaves out. Deep ones keep their
/// ends; the middle is one step back.
pub fn hidden_crumbs(count: usize) -> usize {
    count.saturating_sub(5)
}

/// How much of a tile's height its darker front takes. Heavier tiles stand
/// taller, so more of it shows.
pub fn front(bytes: i64, largest: i64) -> f32 {
    3.0 + 6.0 * (bytes as f32 / largest.max(1) as f32).clamp(0.0, 1.0).sqrt()
}

/// The selected row after an arrow key. Nothing selected starts at an end.
pub fn step(selected: Option<usize>, by: isize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match selected {
        None if by > 0 => 0,
        None => last,
        Some(at) => at.saturating_add_signed(by).min(last),
    })
}

/// How strong a tile is drawn, 0 to 4: heavier is stronger.
pub fn band(bytes: i64, largest: i64) -> usize {
    let share = (bytes.max(0) as f64 / largest.max(1) as f64).clamp(0.0, 1.0);
    (share.sqrt() * 4.0).round() as usize
}

/// What a list of this folder, or of the hotspots, is saved as at first.
pub fn export_name(folder: Option<&str>) -> String {
    let name = folder.map_or("hotspots", ballast_core::paths::name);
    let name: String = name.trim_start_matches('.').chars().filter(|c| !r#"\/:*?"<>|"#.contains(*c)).collect();
    format!("{}.csv", if name.is_empty() { "disk" } else { &name })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, name: &str, own: i64, total: i64) -> DirRow {
        let parent = (id > 1).then_some(1);
        DirRow { id, parent, name: name.into(), own, own_files: 3, total, files: 9, err: 0, newest: 100 - id }
    }

    fn page(children: usize) -> FolderPage {
        let root = row(1, "/", 60, 60 + (1..=children as i64).sum::<i64>());
        let mut entries: Vec<Entry> =
            (1..=children as i64).map(|n| Entry::folder(row(n + 1, &format!("d{n}"), 0, n), "/")).collect();
        entries.push(Entry { id: None, bytes: 50, files: 1, ..Entry::folder(row(0, "big.iso", 0, 0), "/") });
        FolderPage::new(root.clone(), "/".into(), vec![root], entries)
    }

    #[test]
    fn an_exported_list_is_called_after_its_folder() {
        let names = [Some("/home/me/.cache"), Some("/"), Some("C:/"), None].map(export_name);
        assert_eq!(names, ["cache.csv", "disk.csv", "C.csv", "hotspots.csv"]);
    }

    #[test]
    fn files_that_are_named_are_not_counted_again() {
        let page = page(3);
        assert_eq!((page.small_files, page.small_bytes), (2, 10));
        assert_eq!(page.entries[0].path, "/big.iso");
        let tiles = page.tiles();
        assert_eq!(tiles.iter().map(|t| t.bytes).sum::<i64>(), page.bytes);
        assert_eq!(tiles[1].name, "2 files here");
        assert_eq!((page.parent(), page.largest()), (None, 50));
    }

    #[test]
    fn the_map_stays_readable_with_thousands_of_folders() {
        let page = page(500);
        let tiles = page.tiles();
        assert_eq!(tiles.len(), TILES + 2);
        assert_eq!(tiles.iter().map(|t| t.bytes).sum::<i64>(), page.bytes);
        assert!(tiles.iter().any(|t| t.name == "453 smaller items" && t.entry.is_none()));
    }

    #[test]
    fn sorts_by_what_was_asked_for() {
        let mut page = page(3);
        let names = |p: &FolderPage| p.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        page.sort(Sort::Name);
        assert_eq!(names(&page), ["big.iso", "d1", "d2", "d3"]);
        page.sort(Sort::Changed);
        assert_eq!(names(&page), ["big.iso", "d1", "d2", "d3"]);
        page.sort(Sort::Size);
        assert_eq!(names(&page), ["big.iso", "d3", "d2", "d1"]);
        let by_tile: Vec<&str> =
            page.tiles().iter().filter_map(|t| t.entry).map(|i| page.entries[i].name.as_str()).collect::<Vec<_>>();
        assert_eq!(by_tile, ["big.iso", "d3", "d2", "d1"]);
    }

    #[test]
    fn every_list_has_rows_and_says_why_it_has_none() {
        let hit = |id: i64| Hit { id, name: format!("h{id}"), path: format!("/opt/h{id}"), bytes: 10 * id };
        let file = BigFile { name: "a.iso".into(), path: "/opt/a.iso".into(), bytes: 7, changed: 0 };
        let mut view = View { hits: vec![hit(3), hit(2)], files: Some(vec![file]), ..View::default() };
        assert_eq!((view.count(), view.largest(), view.row(0)), (0, 1, None));
        assert_eq!(view.nothing(false).0, "Nothing in here");
        assert_eq!(view.nothing(true).0, "Reading");
        view.open(page(3));
        assert_eq!((view.count(), view.largest(), view.title("")), (4, 50, None));
        let row = view.row(1).unwrap();
        assert_eq!((row.icon(), row.note.as_str(), row.folder), ("folder", "9 files", Some(4)));
        assert_eq!(view.row_of(Some(3)), Some(2));
        assert_eq!((view.row_of(Some(99)), view.row_of(None)), (None, None));
        assert!(view.about_tile(Some(0)).starts_with("big.iso · ") && view.about_tile(None).contains("double-click"));
        view.showing = Showing::Search;
        // Windows shows it with a backslash.
        assert_eq!((view.count(), view.largest(), view.row(1).unwrap().note), (2, 30, text::path("/opt")));
        assert_eq!(view.title(" h ").unwrap().0, "Folders matching “h”");
        view.showing = Showing::LargeFiles;
        assert_eq!((view.count(), view.row(0).unwrap().icon(), view.row(0).unwrap().when().as_str()), (1, "file", ""));
        view.showing = Showing::Hotspots;
        assert_eq!((view.count(), view.nothing(false).0), (0, "Spread out"));
    }

    #[test]
    fn what_cannot_be_read_says_so() {
        let mut page = page(1);
        page.entries[0].is_locked = true;
        let mut view = View::default();
        view.open(page);
        assert_eq!((view.row(0).unwrap().size().as_str(), view.row(0).unwrap().icon()), ("Locked", "lock"));
    }

    #[test]
    fn arrows_stop_at_the_ends() {
        assert_eq!([step(None, 1, 3), step(None, -1, 3), step(Some(2), 1, 3)], [Some(0), Some(2), Some(2)]);
        assert_eq!([step(Some(0), -1, 3), step(Some(1), 10, 3), step(None, 1, 0)], [Some(0), Some(2), None]);
    }

    #[test]
    fn heavier_tiles_are_stronger() {
        assert_eq!([band(0, 100), band(25, 100), band(100, 100), band(5, 0)], [0, 2, 4, 4]);
    }
}
