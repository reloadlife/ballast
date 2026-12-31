//! The system's own Trash, so what Ballast removes is where people look for
//! it and their file manager can put it back too.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

use std::io;

use crate::{paths, platform};

#[cfg(windows)]
pub(crate) use windows::user_folder;

/// Moves a file or folder to the Trash of the disk it's on, and says where it
/// went. Always a rename: nothing is copied, and nothing is ever deleted
/// because it wouldn't fit.
pub fn put(path: &str) -> io::Result<String> {
    // The last check before something moves: a name that isn't exactly the
    // file's could be another file's.
    if !paths::is_exact(path) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "its name isn't valid text"));
    }
    std::fs::symlink_metadata(paths::native(path))?;
    system::put(path)
}

/// Moves `trashed` back to `original`. Fails when something is there now.
pub fn restore(trashed: &str, original: &str) -> io::Result<()> {
    if let Some(parent) = paths::parent(original) {
        std::fs::create_dir_all(paths::native(parent))?;
    }
    platform::rename_without_replacing(trashed, original)?;
    system::forget(trashed);
    Ok(())
}

/// Permanently deletes everything in the Trash, on every connected drive.
/// Returns how many items couldn't be removed.
pub fn empty(trashes: &[String]) -> io::Result<usize> {
    system::empty(trashes)
}

/// This account's Trash on the startup disk.
pub fn home() -> String {
    system::home()
}

/// Deletes what's in `folder`, but not `folder`. Links are removed, never
/// followed.
#[cfg_attr(windows, allow(dead_code))]
fn delete_inside(folder: &str) -> io::Result<usize> {
    let mut failed = 0;
    for entry in std::fs::read_dir(paths::native(folder))? {
        let Ok(entry) = entry else {
            failed += 1;
            continue;
        };
        failed += usize::from(remove(&entry.path()).is_err());
    }
    Ok(failed)
}

/// Permanently removes a file, a link or a whole folder.
pub(crate) fn remove(path: &std::path::Path) -> io::Result<()> {
    if std::fs::symlink_metadata(path)?.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }
}
