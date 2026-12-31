//! Phones on Linux and Windows: what's the same on both. `gio` and `wpd`
//! each say how to ask a phone; which folders are looked in, what counts as
//! a photo, where a copy lands and when it's whole are decided here.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use super::{Device, Item, Reading, file_name};
use crate::sync::CancelFlag;
use crate::system::System;
use crate::{Error, Result, files, paths, platform};

/// What kind of thing is on the cable. It decides where photos are, what to
/// tap when it's locked, and whether originals may be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// An iPhone, iPad or iPod.
    Apple,
    /// Everything on it is there because of photos: a camera, or an Android
    /// phone set to PTP. Windows doesn't tell it from the next.
    #[cfg_attr(windows, allow(dead_code))]
    Camera,
    /// An Android phone set to file transfer, which shows all its files.
    Android,
}

/// A file or folder as the phone lists it.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Entry {
    pub id: String,
    pub name: String,
    pub is_folder: bool,
    pub bytes: i64,
    pub date: Option<i64>,
    /// The phone allows it to be deleted.
    pub can_delete: bool,
    /// What tells this very file from a later one of the same name, where
    /// the phone gives such a thing.
    pub mark: Option<String>,
}

/// Why a phone couldn't be opened.
#[derive(Debug)]
pub(super) enum Closed {
    /// What the system said. Mostly that's a locked phone, in other words.
    Because(String),
    /// Something else, said in full already.
    Known(Error),
}

/// One way to ask a phone. Everything is asked once, when it's needed.
pub(super) trait Source {
    /// Opens the phone and returns what's at its top: its memory and cards,
    /// or its folders. Nothing at all means it's locked.
    fn open(&mut self, cancel: &CancelFlag) -> std::result::Result<Vec<Entry>, Closed>;
    fn list(&mut self, folder: &str, cancel: &CancelFlag) -> Result<Vec<Entry>>;
    /// Writes the whole file to `to`, which doesn't exist yet.
    fn fetch(&mut self, entry: &Entry, to: &str, cancel: &CancelFlag) -> Result<()>;
    /// The file as it is now.
    fn look(&mut self, entry: &Entry) -> Result<Entry>;
    /// Deletes it for good. Ok only when the phone itself said it's gone.
    fn remove(&mut self, entry: &Entry) -> Result<()>;
}

/// A phone on a cable. Use it on the thread it was found on.
pub struct CablePhone {
    name: String,
    kind: Kind,
    source: Box<dyn Source>,
    /// By id. None where a folder has two files of one name: asking for one
    /// could give the other.
    files: HashMap<String, Option<Entry>>,
    names: Option<Names>,
    /// Why some stayed, when others were deleted.
    problem: Option<String>,
    cancel: CancelFlag,
}

impl CablePhone {
    pub(super) fn new(name: String, kind: Kind, source: Box<dyn Source>) -> Self {
        let name = if name.trim().is_empty() { "Phone".into() } else { name.trim().to_owned() };
        Self { name, kind, source, files: HashMap::new(), names: None, problem: None, cancel: CancelFlag::new() }
    }

    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// Known once the phone has been read.
    pub fn can_delete(&self) -> bool {
        self.why_not_delete().is_none()
    }

    /// Why nothing can be deleted from it, for a person to read.
    pub fn why_not_delete(&self) -> Option<String> {
        if self.kind == Kind::Apple {
            return Some(format!(
                "{} can hand over a converted copy in place of a photo, and {} can't tell. \
                 Photos are only copied from it here: delete them on the device itself.",
                self.name,
                System::CURRENT.name()
            ));
        }
        let allows = |f: &Option<Entry>| f.as_ref().is_some_and(|f| f.can_delete);
        let refuses = !self.files.is_empty() && !self.files.values().any(allows);
        refuses.then(|| super::ONLY_COPIES.to_owned())
    }

    /// None: only macOS can tell.
    pub fn uses_icloud_photos(&self) -> Option<bool> {
        None
    }

    /// Stops the next copy or deletion in place of the flag `read` got. That
    /// one stays set once it was used, and what was read is still good.
    pub fn stop_with(&mut self, cancel: &CancelFlag) {
        self.cancel = cancel.clone();
    }

    /// Every photo and video on it. `_patience` is for macOS, which says
    /// when a phone is unlocked. Here only asking over and over would, so a
    /// locked phone is an error that says what to tap. Setting `cancel`
    /// stops this, and copying too, in the middle of a file.
    pub fn read(
        &mut self,
        _patience: Duration,
        cancel: &CancelFlag,
        mut progress: impl FnMut(Reading),
    ) -> Result<Vec<Item>> {
        self.cancel = cancel.clone();
        self.files.clear();
        progress(Reading::Percent(0));
        let top = match self.source.open(cancel) {
            Ok(top) if top.is_empty() => return Err(self.locked(None)),
            Ok(top) => top,
            Err(Closed::Because(reason)) => return Err(self.locked(Some(&reason))),
            Err(Closed::Known(error)) => return Err(error),
        };
        let mut found = Vec::new();
        // Folders still to look in, with how deep they are.
        let mut waiting = Vec::new();
        self.sort(top, 0, "", &mut found, &mut waiting);
        let (mut done, mut percent) = (0, 0);
        while let Some((folder, depth, path)) = waiting.pop() {
            if cancel.is_set() {
                return Err(Error::Cancelled);
            }
            let entries = self.source.list(&folder, cancel)?;
            self.sort(entries, depth, &path, &mut found, &mut waiting);
            done += 1;
            // More folders turn up on the way; it never goes back.
            percent = percent.max(100 * done / (done + waiting.len()));
            progress(Reading::Percent(percent));
        }
        let mut items = Vec::new();
        for (entry, is_screenshot) in found {
            items.push(Item {
                id: entry.id.clone(),
                name: entry.name.clone(),
                bytes: entry.bytes,
                date: entry.date,
                is_video: is_video(&entry.name),
                is_screenshot: (self.kind != Kind::Apple).then_some(is_screenshot),
                ..Item::default()
            });
            self.files.entry(entry.id.clone()).and_modify(|e| *e = None).or_insert(Some(entry));
        }
        Ok(items)
    }

    /// Keeps the photos of one listing, and the folders to look in next.
    fn sort(
        &self,
        entries: Vec<Entry>,
        depth: usize,
        path: &str,
        found: &mut Vec<(Entry, bool)>,
        waiting: &mut Vec<(String, usize, String)>,
    ) {
        /// No phone's own folders go this deep; a loop would.
        const DEEPEST: usize = 12;
        // Thumbnails, and what's in Android's own trash.
        for entry in entries.into_iter().filter(|e| !e.name.starts_with('.')) {
            let path = format!("{path}/{}", entry.name);
            if !entry.is_folder {
                if is_photo(&entry.name) || is_video(&entry.name) {
                    let is_screenshot = path.to_lowercase().contains("screenshot");
                    found.push((entry, is_screenshot));
                }
            } else if depth < DEEPEST && (self.kind != Kind::Android || depth != 1 || holds_photos(&entry.name)) {
                waiting.push((entry.id, depth + 1, path));
            }
        }
    }

    /// What to do when a phone shows nothing, or can't be opened at all.
    fn locked(&self, reason: Option<&str>) -> Error {
        let name = &self.name;
        let (state, tap) = match self.kind {
            Kind::Apple => ("is locked", "Unlock it, tap Trust or Allow if it asks"),
            Kind::Android => {
                ("is locked, or only charging", "Unlock it, tap the notification about USB, choose “File transfer”")
            }
            Kind::Camera => ("shows no memory", "Turn it on, unlock it if it's a phone"),
        };
        Error::other(match reason {
            None => format!("{name} {state}. {tap}, and try again."),
            Some(reason) => {
                format!("{name} couldn't be opened. {tap}, plug it in again and try once more. ({reason})")
            }
        })
    }

    fn file(&self, id: &str) -> Result<Entry> {
        match self.files.get(id) {
            Some(Some(entry)) => Ok(entry.clone()),
            Some(None) => Err(Error::other(format!(
                "Two files in one folder on {} have the same name, so neither can be asked for",
                self.name
            ))),
            None => Err(Error::other(format!("It's no longer on {}", self.name))),
        }
    }

    /// Whole, and what the phone listed: a phone set to convert photos sends
    /// something else under the same name.
    fn check(&self, entry: &Entry, copy: &str) -> Result<()> {
        let bytes = std::fs::symlink_metadata(paths::native(copy)).map_or(0, |i| i.len());
        let is_whole = entry.bytes > 0 && bytes == entry.bytes as u64;
        if is_whole && !(is_heif(&entry.name) && !starts_like_heif(copy)) {
            return Ok(());
        }
        let hint = if self.kind == Kind::Apple {
            ". On the device, open Settings, Apps, Photos, and choose Keep Originals under Transfer to Mac or PC"
        } else {
            ""
        };
        Err(Error::other(format!("The copy of {} isn't complete, or was converted{hint}", entry.name)))
    }
}

impl Device for CablePhone {
    fn copy(&mut self, id: &str, folder: &str) -> Result<String> {
        let entry = self.file(id)?;
        if self.names.as_ref().is_none_or(|n| n.folder != folder) {
            self.names = Some(Names::new(folder));
        }
        let arriving = Arriving::new(folder);
        self.source.fetch(&entry, &arriving.0, &self.cancel)?;
        self.check(&entry, &arriving.0)?;
        if let Some(date) = entry.date.filter(|d| *d > 0) {
            let date = std::time::UNIX_EPOCH + Duration::from_secs(date as u64);
            let file = std::fs::File::options().write(true).open(paths::native(&arriving.0));
            // A copy with today's date is still a copy.
            let _ = file.and_then(|f| f.set_modified(date));
        }
        let names = self.names.get_or_insert_with(|| Names::new(folder));
        names.place(&arriving, &entry.name)
    }

    fn delete(&mut self, ids: &[String]) -> Result<HashSet<String>> {
        if let Some(reason) = self.why_not_delete() {
            return Err(Error::Other(reason));
        }
        self.problem = None;
        let mut gone = HashSet::new();
        let mut problem = None;
        // One by one, so what the phone answers is about one file.
        for id in ids {
            if self.cancel.is_set() {
                problem.get_or_insert(Error::Cancelled);
                break;
            }
            let removed = self.file(id).and_then(|entry| {
                if !entry.can_delete {
                    return Err(Error::other(format!("{} is protected on {}", entry.name, self.name)));
                }
                let now = self.source.look(&entry)?;
                if (now.bytes, now.date, &now.mark) != (entry.bytes, entry.date, &entry.mark) {
                    return Err(Error::other(format!("{} changed on {} since it was read", entry.name, self.name)));
                }
                self.source.remove(&entry).map_err(|error| match self.source.look(&entry) {
                    Ok(_) => error,
                    Err(_) => Error::other(format!(
                        "{} didn't say whether {} is gone. Look for it on the phone.",
                        self.name, entry.name
                    )),
                })
            });
            match removed {
                Ok(()) => {
                    self.files.remove(id);
                    gone.insert(id.clone());
                }
                Err(error) => {
                    problem.get_or_insert(error);
                }
            }
        }
        match problem {
            Some(error) if gone.is_empty() => Err(error),
            problem => {
                self.problem = problem.map(|e| e.to_string());
                Ok(gone)
            }
        }
    }

    fn problem(&self) -> Option<String> {
        self.problem.clone()
    }
}

/// The names taken in a folder, read once and kept up to date.
struct Names {
    folder: String,
    /// Without capitals, which most disks ignore.
    taken: HashSet<String>,
}

impl Names {
    fn new(folder: &str) -> Self {
        let taken = paths::names_in(folder).iter().map(|n| n.to_lowercase()).collect();
        Self { folder: folder.to_owned(), taken }
    }

    /// Gives what arrived its name, or the next free one like it.
    fn place(&mut self, arrived: &Arriving, claimed: &str) -> Result<String> {
        let name = portable(&file_name(Some(claimed), "Photo"));
        let (stem, ending) = match name.rfind('.') {
            Some(at) if at > 0 => name.split_at(at),
            _ => (name.as_str(), ""),
        };
        for number in 1..100_000 {
            let name = if number == 1 { name.clone() } else { format!("{stem} ({number}){ending}") };
            if !self.taken.insert(name.to_lowercase()) {
                continue;
            }
            let path = paths::join(&self.folder, &name);
            match platform::rename_without_replacing(&arrived.0, &path) {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(Error::other(format!("There's no free name left for {claimed}")))
    }
}

/// A copy on its way, under a name of its own in the chosen folder, so a
/// file with a photo's name is always whole. One that fails goes again.
struct Arriving(String);

impl Arriving {
    fn new(folder: &str) -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_nanos());
        Self(paths::join(folder, &format!(".ballast-copying-{}-{now}", std::process::id())))
    }
}

impl Drop for Arriving {
    fn drop(&mut self) {
        // Nothing is there any more once it has its real name.
        let _ = std::fs::remove_file(paths::native(&self.0));
    }
}

/// A name every disk takes. Copies often go to a drive that Windows reads
/// too, so the rules are the same everywhere.
fn portable(name: &str) -> String {
    let name: String =
        name.chars().map(|c| if matches!(c, '<' | '>' | '"' | '|' | '?' | '*') { '-' } else { c }).collect();
    let name = name.trim_end_matches(['.', ' ']);
    let stem = name.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let is_device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if is_device || name.is_empty() { format!("Photo {name}") } else { name.to_owned() }
}

fn is_video(name: &str) -> bool {
    files::FileKind::of(name) == files::FileKind::Video
}

fn is_photo(name: &str) -> bool {
    const PHOTOS: [&str; 26] = [
        "jpg", "jpeg", "jpe", "heic", "heif", "hif", "avif", "png", "gif", "webp", "bmp", "tif", "tiff", "jxl", "dng",
        "cr2", "cr3", "crw", "nef", "nrw", "arw", "raf", "orf", "rw2", "pef", "srw",
    ];
    PHOTOS.contains(&paths::extension(name).as_str())
}

/// The folders Android's camera, screenshots and apps save pictures in.
/// Nothing else on the phone is looked at.
fn holds_photos(name: &str) -> bool {
    ["dcim", "pictures", "movies"].contains(&name.to_lowercase().as_str())
}

fn is_heif(name: &str) -> bool {
    matches!(paths::extension(name).as_str(), "heic" | "heif" | "hif" | "avif")
}

fn starts_like_heif(path: &str) -> bool {
    let mut start = [0; 12];
    let read = std::fs::File::open(paths::native(path)).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut start));
    read.is_ok() && &start[4..8] == b"ftyp"
}

#[cfg(test)]
#[path = "cable_tests.rs"]
mod tests;
