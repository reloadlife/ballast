use std::io;

use objc2::rc::Retained;
use objc2_foundation::{NSFileManager, NSString, NSURL};

use super::delete_inside;
use crate::paths::{self, join};
use crate::platform;

pub(super) fn home() -> String {
    join(paths::home(), ".Trash")
}

/// Finder's own Trash, which picks the right one for the disk and renames on
/// clashes.
pub(super) fn put(path: &str) -> io::Result<String> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    let mut trashed: Option<Retained<NSURL>> = None;
    let moved = NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, Some(&mut trashed));
    if let Err(error) = moved {
        let denied = matches!(error.code(), 513 | 257 | 642);
        let kind = if denied { io::ErrorKind::PermissionDenied } else { io::ErrorKind::Other };
        return Err(io::Error::new(kind, error.localizedDescription().to_string()));
    }
    let to = trashed.and_then(|t| t.path()).map(|p| p.to_string());
    to.ok_or_else(|| io::Error::other("it went to the Trash, but macOS didn't say where"))
}

pub(super) fn forget(_: &str) {}

/// The Trash doesn't say; `mark` tells.
pub(super) fn is_from(_: &str, _: &str) -> bool {
    true
}

pub(super) fn empty(drives: &[String]) -> io::Result<usize> {
    // Without Full Disk Access macOS hides what's in the Trash.
    let mut failed = delete_inside(&home()).map_err(|e| match e.raw_os_error() {
        Some(platform::EPERM | platform::EACCES) => io::Error::from(io::ErrorKind::PermissionDenied),
        _ => e,
    })?;
    for drive in drives {
        failed += delete_inside(drive).unwrap_or(1);
    }
    Ok(failed)
}
