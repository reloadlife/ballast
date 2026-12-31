use std::fs::{File, OpenOptions, TryLockError};
use std::time::{Duration, Instant};

use super::{Job, ScanStatus};
use crate::{Error, Result, paths};

/// An exclusive lock on `index.lock` beside an index, held by whichever
/// process is writing it, the Swift app included. Released when the process
/// exits, however it exits.
#[derive(Debug)]
pub struct IndexLock(#[allow(dead_code)] File);

/// About as long as a full scan takes.
const LONG_WAIT: Duration = Duration::from_secs(30 * 60);

impl IndexLock {
    pub fn path(index: &str) -> String {
        paths::join(paths::parent(index).unwrap_or("."), "index.lock")
    }

    pub fn acquire(index: &str, job: &Job) -> Result<Self> {
        Self::acquire_within(index, job, LONG_WAIT)
    }

    /// `limit` is for a job that doesn't say how long it waits.
    pub fn acquire_within(index: &str, job: &Job, limit: Duration) -> Result<Self> {
        let limit = if job.wait { job.patience.unwrap_or(limit) } else { Duration::ZERO };
        let path = Self::path(index);
        if let Some(folder) = paths::parent(&path) {
            std::fs::create_dir_all(paths::native(folder))?;
        }
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(paths::native(&path))?;
        let start = Instant::now();
        let mut announced = false;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self(file)),
                Err(TryLockError::Error(e)) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(TryLockError::Error(e)) => return Err(e.into()),
                Err(TryLockError::WouldBlock) => {}
            }
            if job.cancel.is_set() {
                return Err(Error::Cancelled);
            }
            if start.elapsed() >= limit {
                return Err(Error::Busy);
            }
            if !std::mem::replace(&mut announced, true) {
                (job.report)(ScanStatus::titled("Waiting for another Ballast scan to finish"));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}
