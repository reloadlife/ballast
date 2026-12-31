//! The few things that need the operating system's own calls.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
mod macos;
pub(crate) mod mountinfo;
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
    #[cfg(windows)]
    {
        windows::home_from_user_database()
    }
}

/// Hands memory that was freed back to the system. Allocators keep it for
/// later, and SQLite has a heap of its own on a Mac: what a big scan needed
/// would stay taken while the index is saved, and after it.
pub(crate) fn release_freed_memory() {
    #[cfg(target_os = "macos")]
    macos::release_freed_memory();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: only looks at the allocator's own free lists, under its locks.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// This account's number; 0 on Windows, which has none.
pub fn user_id() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: takes no arguments and can't fail.
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// Whether this process may do what an administrator may.
pub fn is_administrator() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: takes no arguments and can't fail.
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(windows)]
    {
        // SAFETY: as above.
        unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
    }
}

/// Whether there's a process with this number, anyone's. True where that
/// can't be asked.
pub(crate) fn is_running(id: i32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: signal 0 only asks.
        id <= 0
            || unsafe { libc::kill(id, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = id;
        true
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

/// Whether a file's contents are (partly) only in the cloud: reading it would
/// download it.
pub(crate) fn is_in_the_cloud(info: &std::fs::Metadata) -> bool {
    #[cfg(target_os = "macos")]
    {
        const DATALESS: u32 = 0x4000_0000;
        std::os::macos::fs::MetadataExt::st_flags(info) & DATALESS != 0
    }
    #[cfg(windows)]
    {
        const OFFLINE: u32 = 0x1000;
        const RECALL_ON_OPEN: u32 = 0x4_0000;
        const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
        std::os::windows::fs::MetadataExt::file_attributes(info) & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS)
            != 0
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = info;
        false
    }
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
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Capacity {
    pub free: i64,
    pub total: i64,
}

/// What the startup disk is called.
pub fn volume_name() -> String {
    if cfg!(target_os = "macos") {
        // /Volumes has a link to "/" under the startup disk's name.
        let is_root =
            |name: &String| std::fs::read_link(format!("/Volumes/{name}")).is_ok_and(|to| to.as_os_str() == "/");
        crate::paths::names_in("/Volumes").into_iter().find(is_root).unwrap_or_else(|| "Macintosh HD".into())
    } else if cfg!(windows) {
        crate::paths::volume_root().trim_end_matches('/').to_owned()
    } else {
        "This computer".into()
    }
}

/// Space macOS frees by itself when something important needs it.
#[cfg(target_os = "macos")]
pub(crate) fn purgeable() -> i64 {
    macos::purgeable()
}

pub fn capacity(path: &str) -> Option<Capacity> {
    system::capacity(path)
}

/// The volume's own identifier, as the system spells it.
pub(crate) fn volume_id(path: &str) -> Option<String> {
    system::volume_id(path)
}

/// The same for this thread alone.
pub(crate) fn run_thread_in_background() {
    system::run_thread_in_background();
}

/// Moves `from` to `to`, on one disk. Fails with `AlreadyExists` when
/// something is there: an ordinary rename would replace it.
pub fn rename_without_replacing(from: &str, to: &str) -> std::io::Result<()> {
    system::rename_without_replacing(&crate::paths::native(from), &crate::paths::native(to))
}

/// Seconds local time is ahead of UTC at `time`, summer time included.
pub(crate) fn local_offset(time: i64) -> i64 {
    system::local_offset(time)
}

/// Whether macOS lets this process read everything it protects. True on
/// systems without such protection.
pub fn has_full_disk_access() -> bool {
    // Readable only by processes with Full Disk Access.
    !cfg!(target_os = "macos") || std::fs::File::open("/Library/Application Support/com.apple.TCC/TCC.db").is_ok()
}

/// Fails for `sudo ballast` with someone's own home folder: what it wrote
/// there, their Trash included, would belong to root and lock them out.
#[cfg(unix)]
pub fn check_account() -> crate::Result<()> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: takes no arguments and can't fail.
    let user = unsafe { libc::geteuid() };
    let owner = std::fs::metadata(crate::paths::home()).map_or(user, |m| m.uid());
    if owner == user {
        return Ok(());
    }
    Err(crate::Error::other(
        "This home folder belongs to another account. Run Ballast as yourself, without sudo, so its files and the Trash stay yours.",
    ))
}
#[cfg(not(unix))]
pub fn check_account() -> crate::Result<()> {
    Ok(())
}
