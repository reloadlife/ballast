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

/// What tells a trashed item from another that takes its place in the Trash
/// later, for systems whose Trash doesn't record where things came from.
pub(crate) fn mark(trashed: &str) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(trashed).ok().map(|m| m.ino())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = trashed;
        None
    }
}

/// Whether what's at `trashed` now is what was taken from `original`. The
/// Trash reuses names once it's emptied.
pub(crate) fn is_from(trashed: &str, original: &str, marked: Option<u64>) -> bool {
    marked.is_none_or(|m| mark(trashed).is_none_or(|now| now == m)) && system::is_from(trashed, original)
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

/// A folder itself, not a link to one: a drive from someone else could have
/// its Trash point anywhere.
#[cfg(unix)]
pub(crate) fn is_real_folder(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Deletes what's in `folder`, but not `folder`. Links are removed, never
/// followed, `folder` included.
#[cfg(unix)]
fn delete_inside(folder: &str) -> io::Result<usize> {
    if !std::fs::symlink_metadata(folder)?.is_dir() {
        return Err(io::Error::other(format!("{folder} is a link to another folder, so nothing in it was deleted")));
    }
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

/// Permanently removes a file, a link or a whole folder, but never what's on
/// another disk mounted in there.
pub(crate) fn remove(path: &std::path::Path) -> io::Result<()> {
    if !std::fs::symlink_metadata(path)?.is_dir() {
        return std::fs::remove_file(path);
    }
    // Windows doesn't follow mounted folders when it deletes.
    #[cfg(unix)]
    if let Some(path) = path.to_str()
        && let Some(mount) = crate::volumes::MountTable::read().inside(&paths::canonical(path))
    {
        return Err(io::Error::other(format!("another disk is mounted at {}", mount.path)));
    }
    std::fs::remove_dir_all(path)
}
