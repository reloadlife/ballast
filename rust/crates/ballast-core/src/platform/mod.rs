//! The few things that need the operating system's own calls.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

use std::collections::HashMap;
use std::sync::Mutex;

/// errno values as the index stores them, on every system.
pub const EPERM: i32 = 1;
pub const ENOENT: i32 = 2;
pub const EIO: i32 = 5;
pub const EACCES: i32 = 13;
pub const ENOTDIR: i32 = 20;

/// The home folder from the user database, for when the environment has none.
pub fn home_from_user_database() -> Option<String> {
    #[cfg(unix)]
    {
        unix::home_from_user_database()
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Whether the disk holding `path` spins. None when the system won't say.
pub fn is_rotational(path: &str) -> Option<bool> {
    static KNOWN: Mutex<Option<HashMap<u64, Option<bool>>>> = Mutex::new(None);
    let device = crate::walker::device(path)?;
    let mut known = KNOWN.lock().unwrap();
    *known.get_or_insert_default().entry(device).or_insert_with(|| system::is_rotational(path))
}

/// Puts the whole process behind everything else that wants the processor or
/// the disk. For runs nobody is waiting for.
pub fn run_in_background() {
    system::run_in_background();
}

/// Tells this thread not to download files that are only in the cloud, and
/// not to write access times.
pub(crate) fn leave_cloud_files_in_the_cloud() {
    #[cfg(target_os = "macos")]
    macos::set_scan_policy();
}

/// The same for as long as the value lives; then back to what it was.
pub(crate) struct CloudFilesStay {
    #[cfg(target_os = "macos")]
    previous: (i32, i32),
}

impl CloudFilesStay {
    pub fn on_this_thread() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            previous: macos::set_scan_policy(),
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for CloudFilesStay {
    fn drop(&mut self) {
        macos::restore_scan_policy(self.previous);
    }
}

/// Free and total bytes of the volume holding `path`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capacity {
    pub free: i64,
    pub total: i64,
}

pub fn capacity(path: &str) -> Option<Capacity> {
    system::capacity(path)
}

/// The volume's own identifier, as the system spells it.
pub(crate) fn volume_id(path: &str) -> Option<String> {
    system::volume_id(path)
}
