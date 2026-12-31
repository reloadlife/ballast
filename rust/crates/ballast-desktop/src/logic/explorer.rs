//! The Explorer: one folder at a time, as a list and as a map.

use ballast_core::files::WalkFile;
use ballast_core::index::DirRow;
use ballast_core::paths;

use super::text::plural;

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
    fn arrows_stop_at_the_ends() {
        assert_eq!([step(None, 1, 3), step(None, -1, 3), step(Some(2), 1, 3)], [Some(0), Some(2), Some(2)]);
        assert_eq!([step(Some(0), -1, 3), step(Some(1), 10, 3), step(None, 1, 0)], [Some(0), Some(2), None]);
    }

    #[test]
    fn heavier_tiles_are_stronger() {
        assert_eq!([band(0, 100), band(25, 100), band(100, 100), band(5, 0)], [0, 2, 4, 4]);
    }
}
