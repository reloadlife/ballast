//! Questions about an index: what fills the disk, a folder, or everything
//! of a certain size.

use std::cell::OnceCell;

use rustc_hash::FxHashMap;

use crate::artifacts::{self, Artifact};
use crate::files::LARGE_FILE_THRESHOLD;
use crate::index::{Ancestors, DirRow, FileRow, IndexDb, LARGE_FILES_KEY};
use crate::scan::IndexTarget;
use crate::{Result, index, paths};

/// Suggestions list folders from this size; the list is shared with
/// everything that asks for bigger ones.
pub const BIG_FOLDER: i64 = 10 << 20;

/// A folder with its display path.
#[derive(Debug, Clone)]
pub struct Folder {
    pub row: DirRow,
    pub path: String,
}

/// A big file with its display path.
#[derive(Debug, Clone)]
pub struct BigFile {
    pub row: FileRow,
    pub path: String,
}

pub struct Overview {
    pub root: DirRow,
    pub top: Vec<DirRow>,
    pub home: Option<DirRow>,
    pub home_children: Vec<DirRow>,
    /// Folders an administrator scan can read.
    pub locked_by_permissions: usize,
    /// Folders that need Full Disk Access.
    pub locked_by_privacy: usize,
    pub scanned_at: Option<i64>,
}

/// Reads one index. What's expensive is read once and kept, so make one per
/// run and drop it after.
pub struct Reader {
    pub db: IndexDb,
    is_startup: bool,
    artifacts: OnceCell<Vec<Artifact>>,
    big: OnceCell<Vec<Folder>>,
}

impl Reader {
    /// The startup disk's index.
    pub fn startup() -> Result<Self> {
        Ok(Self::new(index::open_existing(&paths::index())?, true))
    }

    pub fn of(target: &IndexTarget) -> Result<Self> {
        Ok(Self::new(index::open_existing(&target.index)?, target.is_startup()))
    }

    pub fn new(db: IndexDb, is_startup: bool) -> Self {
        Self { db, is_startup, artifacts: OnceCell::new(), big: OnceCell::new() }
    }

    pub fn is_startup(&self) -> bool {
        self.is_startup
    }

    fn on_volume(&self, display: &str) -> String {
        if self.is_startup { paths::on_volume(display) } else { display.to_owned() }
    }

    pub(crate) fn display(&self, path: &str) -> String {
        if self.is_startup { paths::display(path) } else { path.to_owned() }
    }

    /// The folder at exactly this display path.
    pub fn folder(&self, path: &str) -> Result<Option<DirRow>> {
        self.db.find(&self.on_volume(path))
    }

    /// Bytes under a display path; None when the index can't say, which
    /// includes folders it couldn't read all of.
    pub fn size(&self, path: &str) -> Option<i64> {
        self.folder(path).ok().flatten().filter(|r| r.err == 0).map(|r| r.total)
    }

    /// The folder at `path`, when the index holds all of it.
    pub fn readable(&self, path: &str) -> Option<DirRow> {
        self.folder(path).ok().flatten().filter(|r| r.err == 0)
    }

    /// Its subfolders that could be read, biggest first.
    pub fn subfolders(&self, path: &str) -> Vec<DirRow> {
        let mut rows = self.readable(path).and_then(|r| self.db.children(r.id).ok()).unwrap_or_default();
        rows.retain(|r| r.err == 0);
        rows
    }

    /// Big files directly in a folder; empty until a full scan listed them.
    pub fn large_files_in(&self, path: &str) -> Vec<FileRow> {
        let row = if self.has_large_files() { self.readable(path) } else { None };
        row.and_then(|r| self.db.large_files_in(r.id).ok()).unwrap_or_default()
    }

    /// The display path of a row.
    pub fn path_of(&self, row: &DirRow) -> Result<String> {
        Ok(self.display(&self.db.path(row.id)?))
    }

    /// Subfolders by name; None when the folder isn't indexed or readable.
    pub fn child_names(&self, path: &str) -> Option<Vec<String>> {
        let row = self.folder(path).ok()?.filter(|r| r.err == 0)?;
        Some(self.db.children(row.id).ok()?.into_iter().map(|r| r.name).collect())
    }

    pub fn scanned_at(&self) -> Option<i64> {
        self.db.meta("scannedAt").ok()?.and_then(|t| t.parse::<f64>().ok()).map(|t| t as i64)
    }

    /// Whether a full scan has listed every big file.
    pub fn has_large_files(&self) -> bool {
        self.db.meta(LARGE_FILES_KEY).is_ok_and(|v| v == Some(LARGE_FILE_THRESHOLD.to_string()))
    }

    pub fn overview(&self) -> Result<Overview> {
        let root =
            self.db.root()?.ok_or_else(|| crate::Error::other("The index is empty. Run `ballast scan --full`."))?;
        let home = if self.is_startup { self.folder(paths::home())? } else { None };
        // A drive's .Trashes can't be read by design, so it isn't news.
        let mut locked = self.db.unreadable()?;
        locked.retain(|r| self.is_startup || r.name != ".Trashes" || r.parent != Some(root.id));
        let by_permissions = locked.iter().filter(|r| r.err == crate::platform::EACCES).count();
        Ok(Overview {
            top: self.db.children(root.id)?,
            home_children: home.as_ref().map(|h| self.db.children(h.id)).transpose()?.unwrap_or_default(),
            home,
            root,
            locked_by_permissions: by_permissions,
            locked_by_privacy: locked.len() - by_permissions,
            scanned_at: self.scanned_at(),
        })
    }

    /// Display paths of folders that couldn't be read.
    pub fn locked(&self, permissions_only: bool) -> Result<Vec<String>> {
        let mut tree = Ancestors::new(&self.db);
        let rows = self.db.unreadable()?.into_iter();
        rows.filter(|r| !permissions_only || r.err == crate::platform::EACCES)
            .map(|r| tree.path(&r).map(|p| self.display(&p)))
            .collect()
    }

    fn with_paths(&self, rows: Vec<DirRow>) -> Result<Vec<Folder>> {
        let mut tree = Ancestors::new(&self.db);
        rows.into_iter().map(|row| Ok(Folder { path: self.display(&tree.path(&row)?), row })).collect()
    }

    /// Folders anywhere whose name contains `text`, biggest first.
    pub fn search(&self, text: &str, limit: usize) -> Result<Vec<Folder>> {
        self.with_paths(self.db.search(text, limit)?)
    }

    /// Big files anywhere, biggest first; None until a full scan listed them.
    pub fn large_files(&self, limit: usize) -> Result<Option<Vec<BigFile>>> {
        if !self.has_large_files() {
            return Ok(None);
        }
        let mut tree = Ancestors::new(&self.db);
        let mut files = Vec::new();
        for row in self.db.large_files(limit)? {
            let folder = tree.row(row.dir)?;
            let path = self.display(&paths::join(&tree.path(&folder)?, &row.file.name));
            files.push(BigFile { row, path });
        }
        Ok(Some(files))
    }

    /// Every confirmed build folder, any size, biggest first.
    pub fn artifacts(&self) -> Result<&[Artifact]> {
        if self.artifacts.get().is_none() {
            let _ = self.artifacts.set(artifacts::scan(&self.db)?);
        }
        Ok(self.artifacts.get().expect("just set"))
    }

    /// Every folder of at least `BIG_FOLDER`.
    pub fn big_folders(&self) -> Result<&[Folder]> {
        if self.big.get().is_none() {
            let _ = self.big.set(self.with_paths(self.db.rows_at_least(BIG_FOLDER)?)?);
        }
        Ok(self.big.get().expect("just set"))
    }

    /// Every folder of at least `floor`.
    pub fn folders_from(&self, floor: i64) -> Result<Vec<Folder>> {
        if floor < BIG_FOLDER {
            return self.with_paths(self.db.rows_at_least(floor)?);
        }
        Ok(self.big_folders()?.iter().filter(|f| f.row.total >= floor).cloned().collect())
    }

    /// Folders where space concentrates: big, with no subfolder holding more
    /// than a quarter of it, so the space is really here and not further
    /// down.
    pub fn hotspots(&self, limit: usize, floor: i64) -> Result<Vec<Folder>> {
        let small;
        let big = if floor < BIG_FOLDER {
            small = self.folders_from(floor)?;
            &small[..]
        } else {
            self.big_folders()?
        };
        let mut largest: FxHashMap<i64, i64> = FxHashMap::default();
        for folder in big {
            if let Some(parent) = folder.row.parent {
                let child = largest.entry(parent).or_default();
                *child = folder.row.total.max(*child);
            }
        }
        let is_hotspot = |f: &&Folder| {
            let row = &f.row;
            row.total >= floor && row.parent.is_some() && largest.get(&row.id).copied().unwrap_or(0) < row.total / 4
        };
        let mut found: Vec<&Folder> = big.iter().filter(is_hotspot).collect();
        found.sort_by_key(|f| std::cmp::Reverse(f.row.total));
        Ok(found.into_iter().take(limit).cloned().collect())
    }
}
