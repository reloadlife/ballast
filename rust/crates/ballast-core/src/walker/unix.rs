//! Folder listings on macOS and Linux.

use std::cell::RefCell;
use std::ffi::{CStr, CString, OsStr};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::{Entry, EntryKind, Outcome, Root, Walk};

/// Scratch space for a thread's listings, so they allocate nothing.
#[derive(Default)]
pub(super) struct Buffer {
    #[cfg(target_os = "macos")]
    pub bulk: Vec<u64>,
}

pub(super) fn with_buffer<T>(body: impl FnOnce(&mut Buffer) -> T) -> T {
    thread_local!(static BUFFER: RefCell<Buffer> = RefCell::default());
    BUFFER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut buffer) => body(&mut buffer),
        // A callback started another walk.
        Err(_) => body(&mut Buffer::default()),
    })
}

pub(super) fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO)
}

#[allow(clippy::unnecessary_cast)] // field types differ between systems
fn allocated(st: &libc::stat) -> i64 {
    st.st_blocks as i64 * 512
}

#[allow(clippy::unnecessary_cast)]
pub(super) fn dev(st: &libc::stat) -> u64 {
    st.st_dev as u64
}

fn lstat(path: &Path) -> Result<libc::stat, i32> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| libc::EINVAL)?;
    stat_at(libc::AT_FDCWD, &path)
}

/// Doesn't follow links, and doesn't make an automounter mount anything.
fn stat_at(dir: i32, name: &CStr) -> Result<libc::stat, i32> {
    #[cfg(target_os = "linux")]
    let flags = libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT;
    #[cfg(not(target_os = "linux"))]
    let flags = libc::AT_SYMLINK_NOFOLLOW;
    let mut st = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is NUL-terminated and `st` is written before it's read.
    match unsafe { libc::fstatat(dir, name.as_ptr(), st.as_mut_ptr(), flags) } {
        0 => Ok(unsafe { st.assume_init() }),
        _ => Err(errno()),
    }
}

fn is_folder(st: &libc::stat) -> bool {
    st.st_mode & libc::S_IFMT == libc::S_IFDIR
}

pub(super) fn root(path: &Path) -> Result<Option<Root>, i32> {
    let st = lstat(path)?;
    Ok(is_folder(&st).then(|| Root { device: dev(&st), meta: (allocated(&st), st.st_mtime) }))
}

pub(super) fn device(path: &Path) -> Option<u64> {
    lstat(path).ok().map(|st| dev(&st))
}

pub(super) fn file_bytes(path: &Path) -> Option<i64> {
    lstat(path).ok().filter(|st| !is_folder(st)).map(|st| allocated(&st))
}

pub(super) struct Folder(pub i32);

impl Drop for Folder {
    fn drop(&mut self) {
        // SAFETY: the descriptor is ours and closed once.
        unsafe { libc::close(self.0) };
    }
}

fn open(path: &Path) -> Result<Folder, i32> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| libc::EINVAL)?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // Reading a folder would otherwise write its access time: one write to
    // the disk for every folder there is. Only its owner may ask for this.
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `path` is NUL-terminated.
        let fd = unsafe { libc::open(path.as_ptr(), flags | libc::O_NOATIME) };
        if fd >= 0 {
            return Ok(Folder(fd));
        }
        if errno() != libc::EPERM {
            return Err(errno());
        }
    }
    // SAFETY: as above.
    let fd = unsafe { libc::open(path.as_ptr(), flags) };
    if fd >= 0 { Ok(Folder(fd)) } else { Err(errno()) }
}

/// A dataless folder (iCloud Drive, Dropbox) isn't listed without
/// downloading it; nothing of it is on this disk, so it counts as empty.
fn in_the_cloud(err: i32) -> bool {
    cfg!(target_os = "macos") && err == libc::EDEADLK
}

pub(super) fn list(
    path: &Path,
    meta: Option<(i64, i64)>,
    entries: Option<u32>,
    walk: &Walk,
    buffer: &mut Buffer,
    each: &mut dyn FnMut(Entry),
) -> Outcome {
    let known = || meta.or_else(|| lstat(path).ok().map(|st| (allocated(&st), st.st_mtime))).unwrap_or((0, 0));
    let folder = match open(path) {
        Ok(folder) => folder,
        Err(err) => return Outcome { meta: known(), err: if in_the_cloud(err) { 0 } else { err } },
    };
    let meta = meta.unwrap_or_else(|| {
        let mut st = MaybeUninit::<libc::stat>::uninit();
        // SAFETY: an open descriptor, and `st` is read only once written.
        match unsafe { libc::fstat(folder.0, st.as_mut_ptr()) } {
            0 => {
                let st = unsafe { st.assume_init() };
                (allocated(&st), st.st_mtime)
            }
            _ => (0, 0),
        }
    });
    #[cfg(target_os = "macos")]
    match super::macos::list(&folder, entries, walk, buffer, each) {
        super::macos::Bulk::Done => return Outcome { meta, err: 0 },
        super::macos::Bulk::Failed(err) => return Outcome { meta, err: if in_the_cloud(err) { 0 } else { err } },
        super::macos::Bulk::Unsupported => {}
    }
    let _ = buffer;
    let err = read(folder, walk, each);
    Outcome { meta, err: if in_the_cloud(err) { 0 } else { err } }
}

/// One `readdir` pass with an `lstat` for each entry.
fn read(folder: Folder, walk: &Walk, each: &mut dyn FnMut(Entry)) -> i32 {
    let fd = folder.0;
    // SAFETY: `fd` is an open folder; the stream owns it from here on.
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        return errno();
    }
    std::mem::forget(folder);
    let mut any = false;
    let mut err = 0;
    loop {
        clear_errno();
        // SAFETY: `stream` is open, and only this thread uses it.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            // Part of a listing still counts, as it does for `fts`.
            if !any {
                err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            }
            break;
        }
        // SAFETY: the name is NUL-terminated and valid until the next read.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        any = true;
        let Ok(st) = stat_at(fd, name) else { continue };
        let native = OsStr::from_bytes(name.to_bytes());
        let text = native.to_string_lossy();
        if is_folder(&st) {
            if dev(&st) != walk.device && !enters(fd, name, dev(&st), walk) {
                continue; // another volume mounted inside
            }
            each(Entry {
                name: &text,
                kind: EntryKind::Folder { native, meta: Some((allocated(&st), st.st_mtime)), entries: None },
            });
        } else {
            let regular = st.st_mode & libc::S_IFMT == libc::S_IFREG;
            each(Entry {
                name: &text,
                kind: EntryKind::File {
                    bytes: allocated(&st),
                    size: st.st_size,
                    modified: st.st_mtime,
                    link: (regular && st.st_nlink > 1).then(|| (dev(&st), st.st_ino)),
                    inode: st.st_ino,
                    regular,
                },
            });
        }
    }
    // SAFETY: closes the stream and `fd` with it.
    unsafe { libc::closedir(stream) };
    err
}

/// Whether a folder on another device still belongs to the walk: one the
/// caller allowed, or a Btrfs subvolume, which has a device number of its
/// own without being mounted.
#[cfg(target_os = "linux")]
fn enters(dir: i32, name: &CStr, device: u64, walk: &Walk) -> bool {
    if walk.options.also.contains(&device) {
        return true;
    }
    const MOUNT_ROOT: u64 = 0x2000; // STATX_ATTR_MOUNT_ROOT
    let mut stx = MaybeUninit::<libc::statx>::zeroed();
    let flags = libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT;
    // SAFETY: `name` is NUL-terminated; all zeros is a valid `statx`.
    let stx = unsafe {
        if libc::statx(dir, name.as_ptr(), flags, libc::STATX_BASIC_STATS, stx.as_mut_ptr()) != 0 {
            return false;
        }
        stx.assume_init()
    };
    stx.stx_attributes_mask & MOUNT_ROOT != 0 && stx.stx_attributes & MOUNT_ROOT == 0
}

#[cfg(not(target_os = "linux"))]
fn enters(_: i32, _: &CStr, device: u64, walk: &Walk) -> bool {
    walk.options.also.contains(&device)
}

fn clear_errno() {
    // SAFETY: each returns this thread's own errno.
    unsafe {
        #[cfg(target_os = "linux")]
        {
            *libc::__errno_location() = 0;
        }
        #[cfg(target_os = "macos")]
        {
            *libc::__error() = 0;
        }
    }
}
