//! Small files Ballast keeps: written whole or not at all.

use std::io::Write;

use crate::{Error, Result, paths};

/// Writes beside `path` and renames over it, so a reader sees the old file
/// or the new one, and a crash leaves one of the two.
pub fn write_atomic(path: &str, bytes: &[u8]) -> Result<()> {
    let folder = paths::parent(path).ok_or_else(|| Error::other(format!("not a file path: {path}")))?;
    std::fs::create_dir_all(paths::native(folder))?;
    let temporary = format!("{path}.{}.tmp", std::process::id());
    let written = (|| {
        let mut file = std::fs::File::create(paths::native(&temporary))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(paths::native(&temporary), paths::native(path))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(paths::native(&temporary));
    }
    Ok(written?)
}

/// Saves only when something changed.
pub fn write_if_changed(path: &str, bytes: &[u8]) -> Result<()> {
    if std::fs::read(paths::native(path)).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    write_atomic(path, bytes)
}
