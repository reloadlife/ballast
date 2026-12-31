//! Photos and videos on a phone connected by cable: what there is, copying
//! it here, and deleting the originals once their copies are complete.
//!
//! | System | How it asks | Deleting |
//! |---|---|---|
//! | macOS | ImageCaptureCore, as Image Capture does | unless iCloud Photos is on |
//! | Linux | GVfs, as file managers do: PTP and MTP | Android and cameras |
//! | Windows | Its portable devices API: PTP and MTP | Android and cameras |
//!
//! An iPhone's photos are only copied on Linux and Windows. It may convert
//! them on the way, and there nothing says whether it did, so no copy can be
//! known to stand for its original.
//!
//! # For an app
//!
//! The same calls on all three systems. A phone stays on the thread it was
//! found on; on macOS that has to be the main one.
//!
//! 1. [`connected`] finds the phones. It asks them nothing, and with none on
//!    a cable it starts nothing. Call it when a person opens the page or
//!    asks again, not on a timer.
//! 2. [`CablePhone::read`] lists every photo and video. It takes as long as
//!    the phone does and reports [`Reading`]; a locked phone is an error on
//!    Linux and Windows whose text says what to tap. Show it as it is.
//! 3. [`Groups::new`] sorts them for the page.
//! 4. [`check_room`], then [`transfer`] copies, one `progress` for each item.
//!    The flag given to `read` stops a copy half-way too, or the one from
//!    `CablePhone::stop_with` on Linux and Windows.
//! 5. Offer to delete only while [`CablePhone::can_delete`]; otherwise show
//!    [`CablePhone::why_not_delete`]. Deleting is for good, so a person types
//!    it out first, for `transfer` with `then_delete` as for [`delete`].
//!    On Linux and Windows the phone is opened anew for it, and has to be
//!    read again after: `CablePhone::is_outdated`.

#[cfg(not(target_os = "macos"))]
mod cable;
#[cfg(target_os = "linux")]
mod gio;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod wpd;

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::sync::CancelFlag;
use crate::{Error, Result, format, paths, platform};

#[cfg(not(target_os = "macos"))]
pub use cable::CablePhone;
#[cfg(target_os = "linux")]
pub use gio::connected;
#[cfg(target_os = "macos")]
pub use macos::{CablePhone, connected};
#[cfg(windows)]
pub use wpd::connected;

/// Where reading a phone is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// Locked, or its owner hasn't said to trust this Mac. Only macOS waits
    /// for that.
    Locked,
    Percent(usize),
}

const ONLY_COPIES: &str = "This phone only lets photos be copied, not deleted.";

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
    /// Known from its name or folder on a phone that isn't Apple's. None
    /// goes by the kind of file.
    pub is_screenshot: Option<bool>,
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
            let is_png = item.name.to_lowercase().ends_with(".png");
            let group = if item.is_video && item.bytes >= LARGE_VIDEO {
                &mut groups.videos
            } else if !item.is_video && item.burst.is_none() && item.is_screenshot.unwrap_or(is_png) {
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
    /// Deletes for good. An error means that nothing was.
    fn delete(&mut self, ids: &[String]) -> Result<Deletion>;
}

/// What a phone answered when it was told to delete. The rest stayed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deletion {
    /// The ones it says are gone.
    pub gone: HashSet<String>,
    /// The ones it was told to delete and gave no answer about.
    pub unknown: HashSet<String>,
    /// Why some aren't gone, and first of all why that isn't known.
    pub problem: Option<String>,
}

/// How a copy, move or delete went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub copied: usize,
    pub deleted: usize,
    /// On the phone.
    pub freed: i64,
    /// Items that weren't copied, or stayed when they were to go. When it was
    /// stopped, what it hadn't got to counts too.
    pub kept: usize,
    /// Items that may be gone from the phone or not: it didn't say.
    pub unknown: usize,
    /// None when it was only stopped.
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
                }
                return Err(Error::other(format!("{} landed on a file that was already there", item.name)));
            }
            let is_whole = is_inside(&copy, folder) && is_complete(&copy, item, then_delete);
            if is_whole { Ok(copy) } else { Err(Error::other(format!("The copy of {} isn't complete", item.name))) }
        });
        match copied {
            Ok(copy) => safe.push((index, copy)),
            Err(Error::Cancelled) => break,
            Err(error) => _ = outcome.problem.get_or_insert(error.to_string()),
        }
    }
    if then_delete && !cancel.is_set() {
        // Once more, now that everything has been written.
        safe.retain(|(index, copy)| {
            let item = &items[*index];
            let is_there = is_complete(copy, item, false);
            if !is_there {
                outcome.problem.get_or_insert(format!("The copy of {} isn't there any more", item.name));
            }
            is_there
        });
    }
    outcome.copied = safe.len();
    outcome.kept = items.len() - if then_delete { 0 } else { safe.len() };
    if then_delete && !safe.is_empty() && !cancel.is_set() && !keeps_names(folder) {
        let name = paths::name(folder);
        outcome
            .problem
            .get_or_insert(format!("{name} doesn't say when copies are on the disk itself, so nothing was deleted"));
        safe.clear();
    }
    if then_delete && !safe.is_empty() && !cancel.is_set() {
        let safe: Vec<Item> = safe.iter().map(|(index, _)| items[*index].clone()).collect();
        let deletion = delete(&safe, device);
        (outcome.deleted, outcome.freed) = (deletion.deleted, deletion.freed);
        outcome.unknown = deletion.unknown;
        outcome.kept -= deletion.deleted + deletion.unknown;
        outcome.problem = if deletion.unknown > 0 { deletion.problem } else { outcome.problem.or(deletion.problem) };
    }
    outcome
}

/// Whether the names of what was just written are on the disk too, not only
/// the contents. On Linux that's asked apart; elsewhere it comes with them.
fn keeps_names(folder: &str) -> bool {
    !cfg!(target_os = "linux") || std::fs::File::open(paths::native(folder)).and_then(|f| f.sync_all()).is_ok()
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

/// Deletes from the phone for good. Items are looked for again first: one that
/// changed since they were listed stays. Whoever calls this has asked a person.
pub fn delete(items: &[Item], device: &mut dyn Device) -> Outcome {
    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    let deletion = device.delete(&ids).unwrap_or_else(|error| Deletion {
        problem: (!matches!(error, Error::Cancelled)).then(|| error.to_string()),
        ..Deletion::default()
    });
    let deleted: Vec<&Item> = items.iter().filter(|i| deletion.gone.contains(&i.id)).collect();
    let unknown = items.iter().filter(|i| deletion.unknown.contains(&i.id)).count();
    Outcome {
        copied: 0,
        deleted: deleted.len(),
        freed: deleted.iter().map(|i| i.bytes).sum(),
        kept: items.len() - deleted.len() - unknown,
        unknown,
        problem: deletion.problem,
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
