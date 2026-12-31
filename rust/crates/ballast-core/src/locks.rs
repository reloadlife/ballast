//! Advisory locks between Ballast's processes, on a file beside the one they
//! guard. The app takes the same ones.

use std::fs::{File, OpenOptions, TryLockError};

use crate::{Result, paths};

/// Held until dropped, or until the process exits, however it exits.
#[derive(Debug)]
pub struct FileLock(#[allow(dead_code)] File);

impl FileLock {
    fn open(path: &str) -> Result<File> {
        let path = format!("{path}.lock");
        if let Some(folder) = paths::parent(&path) {
            std::fs::create_dir_all(paths::native(folder))?;
        }
        Ok(OpenOptions::new().read(true).write(true).create(true).truncate(false).open(paths::native(&path))?)
    }

    /// Waits for `<path>.lock`.
    pub fn acquire(path: &str) -> Result<Self> {
        let file = Self::open(path)?;
        file.lock()?;
        Ok(Self(file))
    }

    /// None when someone else has it.
    pub fn try_acquire(path: &str) -> Result<Option<Self>> {
        let file = Self::open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }
}
