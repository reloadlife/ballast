//! Photos and videos on a phone connected by cable: what there is, copying
//! it here, and deleting the originals once their copies are complete.
//!
//! macOS reads phones itself, through what Image Capture uses. Nothing else
//! on a phone can be seen, on any system.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::sync::CancelFlag;
use crate::{Error, Result, format, paths, platform};

#[cfg(target_os = "macos")]
pub use macos::{CablePhone, Reading, connected};

/// A photo or video on a connected phone.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Item {
    /// Good for as long as the phone stays connected.
    pub id: String,
    /// As the phone says it: not to be trusted as a path, or on a terminal.
    pub name: String,
    pub bytes: i64,
    /// Unix seconds.
    pub date: Option<i64>,
    pub is_video: bool,
    /// Frames of one burst share this.
    pub burst: Option<String>,
    /// The frame Photos shows for its burst, or one its owner picked.
    pub is_burst_pick: bool,
}

/// Every item in exactly one group.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Groups {
    /// Big enough to be worth a look one by one, biggest first.
    pub videos: Vec<Item>,
    /// iPhones save screenshots as PNG and photos as HEIC or JPEG.
    pub screenshots: Vec<Item>,
    /// Burst frames besides the ones Photos shows. A burst with no pick
    /// known keeps all of its frames.
    pub burst_extras: Vec<Item>,
    pub others: Vec<Item>,
}

const LARGE_VIDEO: i64 = 100_000_000;

impl Groups {
    pub fn new(items: Vec<Item>) -> Self {
        let mut groups = Self::default();
        let mut bursts: BTreeMap<String, bool> = BTreeMap::new();
        for item in &items {
            if let Some(burst) = &item.burst {
                *bursts.entry(burst.clone()).or_default() |= item.is_burst_pick;
            }
        }
        for item in items {
            let has_pick = item.burst.as_ref().is_some_and(|b| bursts[b]);
            let group = if item.is_video && item.bytes >= LARGE_VIDEO {
                &mut groups.videos
            } else if !item.is_video && item.burst.is_none() && item.name.to_lowercase().ends_with(".png") {
                &mut groups.screenshots
            } else if has_pick && !item.is_burst_pick {
                &mut groups.burst_extras
            } else {
                &mut groups.others
            };
            group.push(item);
        }
        for by_size in [&mut groups.videos, &mut groups.others] {
            by_size.sort_by_key(|i| std::cmp::Reverse(i.bytes));
        }
        for by_date in [&mut groups.screenshots, &mut groups.burst_extras] {
            by_date.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.name.cmp(&b.name)));
        }
        groups
    }
}

/// A connected phone. The real one is `CablePhone`; tests make their own.
pub trait Device {
    /// Copies one item into a folder, never over an existing file, and says
    /// where it landed.
    fn copy(&mut self, id: &str, folder: &str) -> Result<String>;
    /// Deletes for good. Returns the ones the phone says are gone.
    fn delete(&mut self, ids: &[String]) -> Result<HashSet<String>>;
}

/// How a copy, move or delete went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub copied: usize,
    pub deleted: usize,
    /// On the phone.
    pub freed: i64,
    /// Items left on the phone because something went wrong with them.
    pub kept: usize,
    pub problem: Option<String>,
}

/// Copies items, then with `then_delete` deletes from the phone only those
/// whose copy is here at its full size. Cancelling stops between items; what
/// was copied by then stays on both.
pub fn transfer(
    items: &[Item],
    device: &mut dyn Device,
    folder: &str,
    then_delete: bool,
    cancel: &CancelFlag,
    mut progress: impl FnMut(usize),
) -> Outcome {
    let mut outcome = Outcome::default();
    // Whose copy each file in the folder is; what was there before is no
    // one's.
    let mut taken = Taken::before(folder);
    let mut safe: Vec<(usize, String)> = Vec::new();
    let fail = |outcome: &mut Outcome, problem: String| {
        outcome.kept += 1;
        outcome.problem.get_or_insert(problem);
    };
    for (index, item) in items.iter().enumerate() {
        if cancel.is_set() {
            break;
        }
        progress(index);
        let copied = device.copy(&item.id, folder).and_then(|copy| {
            if let Some(owner) = taken.take(&copy, index) {
                // One file can't be two copies: neither original may go.
                if let Some(at) = safe.iter().position(|(earlier, _)| owner == Some(*earlier)) {
                    safe.remove(at);
                    outcome.copied -= 1;
                    outcome.kept += 1;
                }
                return Err(Error::other(format!("{} landed on a file that was already there", item.name)));
            }
            let is_whole = is_inside(&copy, folder) && is_complete(&copy, item, then_delete);
            if is_whole { Ok(copy) } else { Err(Error::other(format!("The copy of {} isn't complete", item.name))) }
        });
        match copied {
            Ok(copy) => {
                outcome.copied += 1;
                safe.push((index, copy));
            }
            Err(error) => fail(&mut outcome, error.to_string()),
        }
    }
    if then_delete && !cancel.is_set() {
        // Once more, now that everything has been written.
        safe.retain(|(index, copy)| {
            let item = &items[*index];
            let is_there = is_complete(copy, item, false);
            if !is_there {
                outcome.copied -= 1;
                fail(&mut outcome, format!("The copy of {} isn't there any more", item.name));
            }
            is_there
        });
    }
    if then_delete && !safe.is_empty() && !cancel.is_set() {
        let safe: Vec<Item> = safe.iter().map(|(index, _)| items[*index].clone()).collect();
        let deletion = delete(&safe, device);
        (outcome.deleted, outcome.freed) = (deletion.deleted, deletion.freed);
        outcome.kept += deletion.kept;
        outcome.problem = outcome.problem.or(deletion.problem);
    }
    outcome
}

/// The files in a folder, by name and by which file it is: two spellings can
/// be one file, and one name a new file.
struct Taken {
    names: HashMap<String, Option<usize>>,
    files: HashMap<(u64, u64), Option<usize>>,
}

impl Taken {
    fn before(folder: &str) -> Self {
        let mut taken = Self { names: HashMap::new(), files: HashMap::new() };
        for name in paths::names_in(folder) {
            taken.add(&paths::join(folder, &name), None);
        }
        taken
    }

    /// Whose the file was already: Some(None) when it was there before, None
    /// when it's new. It's `index`'s from now on.
    fn take(&mut self, copy: &str, index: usize) -> Option<Option<usize>> {
        let by_name = self.names.get(&Self::name(copy)).copied();
        let owner = by_name.or_else(|| self.files.get(&Self::file(copy)?).copied());
        self.add(copy, Some(index));
        owner
    }

    fn add(&mut self, path: &str, owner: Option<usize>) {
        self.names.insert(Self::name(path), owner);
        if let Some(file) = Self::file(path) {
            self.files.insert(file, owner);
        }
    }

    /// Without capitals, which most disks ignore.
    fn name(path: &str) -> String {
        paths::name(path).to_lowercase()
    }

    #[cfg(unix)]
    fn file(path: &str) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(paths::native(path)).ok().map(|i| (i.dev(), i.ino()))
    }
    #[cfg(not(unix))]
    fn file(_path: &str) -> Option<(u64, u64)> {
        None
    }
}

/// Deletes from the phone for good. Whoever calls this has asked a person.
pub fn delete(items: &[Item], device: &mut dyn Device) -> Outcome {
    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    let (gone, problem) = match device.delete(&ids) {
        Ok(gone) => (gone, None),
        Err(error) => (HashSet::new(), Some(error.to_string())),
    };
    let deleted: Vec<&Item> = items.iter().filter(|i| gone.contains(&i.id)).collect();
    Outcome {
        copied: 0,
        deleted: deleted.len(),
        freed: deleted.iter().map(|i| i.bytes).sum(),
        kept: items.len() - deleted.len(),
        problem,
    }
}

/// Fails unless `folder` has room to spare, so copying never fills a disk.
pub fn check_room(items: &[Item], folder: &str) -> Result<()> {
    const SPARE: i64 = 2_000_000_000;
    let bytes: i64 = items.iter().map(|i| i.bytes).sum();
    let free = platform::capacity(folder).map_or(0, |c| c.free);
    if free > bytes + SPARE {
        return Ok(());
    }
    let [size, free] = [bytes, free].map(format::bytes);
    Err(Error::other(format!("{size} won't fit in {}: {free} is free there", paths::name(folder))))
}

/// A phone's file name as one plain name. It's whatever the phone says, so
/// it can't be trusted as a path.
pub fn file_name(claimed: Option<&str>, fallback: &str) -> String {
    let is_unsafe = |c: char| matches!(c, '/' | ':' | '\\' | '\u{2028}' | '\u{2029}') || c.is_control();
    let name: String = claimed.unwrap_or("").chars().map(|c| if is_unsafe(c) { '-' } else { c }).collect();
    let name = name.trim();
    if name.is_empty() || name.starts_with('.') || name.len() > 200 { fallback.to_owned() } else { name.to_owned() }
}

/// Whether a finished copy really is directly inside the chosen folder.
fn is_inside(copy: &str, folder: &str) -> bool {
    paths::parent(&paths::canonical(copy)) == Some(&paths::canonical(folder))
}

/// All of it is here, and on the disk itself when the original is to go.
fn is_complete(copy: &str, item: &Item, for_good: bool) -> bool {
    let is_whole = |info: std::fs::Metadata| info.is_file() && item.bytes > 0 && info.len() == item.bytes as u64;
    let path = paths::native(copy);
    std::fs::symlink_metadata(&path).is_ok_and(is_whole)
        && (!for_good
            // Windows flushes only a file it may write to.
            || std::fs::File::options().read(true).write(cfg!(windows)).open(&path).and_then(|f| f.sync_all()).is_ok())
}
