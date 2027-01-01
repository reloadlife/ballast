//! Advisory locks between Ballast's processes, on a file beside the one they
//! guard. The app takes the same ones.

use std::fs::{File, OpenOptions, TryLockError};

use crate::{Result, paths};

/// Held until dropped, or until the process exits, however it exits.
#[derive(Debug)]
pub struct FileLock(File);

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

impl Drop for FileLock {
    /// Closing the file isn't enough: a program another thread is starting
    /// has a copy of it for a moment, and would keep the lock.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_being_started_does_not_keep_the_lock() {
        let folder = tempfile::tempdir().unwrap();
        let path = paths::join(folder.path().to_str().unwrap(), "log.json");
        let lock = FileLock::acquire(&path).unwrap();
        // What a child has between its fork and its exec.
        let inherited = lock.0.try_clone().unwrap();
        assert!(FileLock::try_acquire(&path).unwrap().is_none());
        drop(lock);
        assert!(FileLock::try_acquire(&path).unwrap().is_some(), "let go of with its owner");
        drop(inherited);
    }
}
