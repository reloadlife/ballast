//! Reading files to compare them, past the system's file cache where it lets
//! us: gigabytes read once shouldn't push out what other programs use.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use crate::sharing::Identity;
use crate::sync::CancelFlag;
use crate::{Error, Result, paths, platform};

const SAMPLE: u64 = 64 << 10;
pub(super) const PIECE: usize = 1 << 20;
/// On a spinning disk, whose head moves between files once per piece.
const BIGGEST_PIECE: usize = 8 << 20;
const SMALLEST_PIECE: usize = 64 << 10;
/// What comparing may take, even if every file turns out different.
const MEMORY: usize = 64 << 20;
/// How often reading reports, in bytes.
const REPORT: i64 = 32 << 20;

/// What a file was at one moment. Unless all of it is the same later, it may
/// have other contents, or be another file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub identity: Identity,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// When the system last saw anything about it change. Programs can set
    /// `modified` back, but not this.
    pub changed: Option<i128>,
}

impl Stamp {
    /// None when it isn't a file, can't be opened, or would have to be
    /// downloaded.
    pub fn of(path: &str) -> Option<Self> {
        open(path).map(|(_, stamp)| stamp)
    }

    fn of_open(file: &File) -> Option<Self> {
        let info = file.metadata().ok().filter(|i| i.is_file() && !platform::is_in_the_cloud(i))?;
        Some(Self {
            identity: Identity::of(file)?,
            size: info.len(),
            modified: info.modified().ok(),
            changed: changed(file),
        })
    }

    /// Whether the file at `path` is still that one, untouched.
    pub fn still_describes(&self, path: &str) -> bool {
        Self::of(path).is_some_and(|now| self.matches(&now))
    }

    fn matches(&self, other: &Self) -> bool {
        self.identity.is_same_file(&other.identity)
            && self.size == other.size
            && self.modified.is_some()
            && self.modified == other.modified
            && self.changed == other.changed
    }
}

#[cfg(unix)]
fn changed(file: &File) -> Option<i128> {
    use std::os::unix::fs::MetadataExt;
    let info = file.metadata().ok()?;
    Some(i128::from(info.ctime()) * 1_000_000_000 + i128::from(info.ctime_nsec()))
}

#[cfg(windows)]
fn changed(file: &File) -> Option<i128> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandleEx};
    // SAFETY: an open handle; the size passed is the struct's, which is plain
    // data.
    unsafe {
        let mut info: FILE_BASIC_INFO = std::mem::zeroed();
        let size = size_of::<FILE_BASIC_INFO>() as u32;
        (GetFileInformationByHandleEx(file.as_raw_handle(), FileBasicInfo, (&raw mut info).cast(), size) != 0)
            .then_some(info.ChangeTime.into())
    }
}

fn open(path: &str) -> Option<(File, Stamp)> {
    if !paths::is_exact(path) {
        return None;
    }
    let native = paths::native(path);
    // Looked at before it's opened: opening alone can start a download.
    let info = std::fs::symlink_metadata(&native).ok()?;
    if !info.is_file() || platform::is_in_the_cloud(&info) {
        return None;
    }
    let file = open_to_read(&native).ok()?;
    let stamp = Stamp::of_open(&file)?;
    Some((file, stamp))
}

/// `path` as long as it's still the file `stamp` describes.
fn reopen(path: &str, stamp: &Stamp) -> Option<File> {
    open(path).filter(|(_, now)| stamp.matches(now)).map(|(file, _)| file)
}

#[cfg(unix)]
fn open_to_read(path: &std::path::Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let open =
        |flags| OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | flags).open(path);
    #[cfg(target_os = "linux")]
    {
        // Reading shouldn't write access times. Only a file's owner may ask.
        match open(libc::O_NOATIME) {
            Err(e) if e.raw_os_error() == Some(libc::EPERM) => open(0),
            result => result,
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let file = open(0)?;
        // SAFETY: an open descriptor; failing only leaves the cache on.
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1) };
        Ok(file)
    }
}

#[cfg(windows)]
fn open_to_read(path: &std::path::Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_SEQUENTIAL_SCAN};
    // Read in order, Windows drops the pages behind it from its cache.
    OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN).open(path)
}

/// Lets go of the pages just read. The other systems never kept them.
fn forget(file: &File, from: u64, length: usize) {
    #[cfg(target_os = "linux")]
    // SAFETY: an open descriptor and plain numbers; it's only advice.
    unsafe {
        use std::os::fd::AsRawFd;
        libc::posix_fadvise(file.as_raw_fd(), from as libc::off_t, length as libc::off_t, libc::POSIX_FADV_DONTNEED);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (file, from, length);
}

/// SHA-256 of 64 KB at the start, the middle and the end.
pub(super) fn sample(path: &str, stamp: &Stamp) -> Option<[u8; 32]> {
    let mut file = reopen(path, stamp)?;
    let last = stamp.size.saturating_sub(SAMPLE);
    let mut hash = Sha256::new();
    let mut buffer = Vec::with_capacity(SAMPLE as usize);
    for from in [0, last / 2, last] {
        buffer.clear();
        file.seek(SeekFrom::Start(from)).ok()?;
        (&mut file).take(SAMPLE).read_to_end(&mut buffer).ok()?;
        forget(&file, from, buffer.len());
        hash.update(&buffer);
    }
    Some(hash.finalize().into())
}

/// How much of each file to read at a time.
pub(super) fn piece(path: &str, files: usize) -> usize {
    let most = if platform::is_rotational(path) == Some(true) { BIGGEST_PIECE } else { PIECE };
    (MEMORY / files.max(1)).clamp(SMALLEST_PIECE, most)
}

/// Files that were equal up to here.
struct Part {
    members: Vec<usize>,
    /// Of what they all hold, so it's worked out once.
    hash: Sha256,
}

/// Reads files of one size side by side, splitting them wherever their
/// contents differ. A file that matches no other is closed at once, so two
/// disk images that differ early cost a megabyte each, not their whole size.
/// Returns each set that matched to the end, by the SHA-256 of its contents,
/// as places in `files`. `read` gets bytes read as it goes.
pub(super) fn compare(
    files: &[(&str, &Stamp)],
    piece: usize,
    cancel: &CancelFlag,
    mut read: impl FnMut(i64),
) -> Result<Vec<(String, Vec<usize>)>> {
    // Not all of a big set at once: systems limit how many files are open.
    const OPEN: usize = 64;
    let mut open: Vec<Option<File>> = Vec::new();
    open.resize_with(files.len(), || None);
    let keep_open = files.len() <= OPEN;
    let mut pending = vec![Part { members: (0..files.len()).collect(), hash: Sha256::new() }];
    let mut matched = Vec::new();
    let mut scratch = vec![0; piece];
    let mut spare: Vec<Vec<u8>> = Vec::new();
    let mut unreported = 0;
    let mut at = 0u64;
    while !pending.is_empty() {
        let mut next = Vec::new();
        for part in pending {
            // Usually one: they matched in every sample.
            let mut splits: Vec<(Vec<u8>, usize, Vec<usize>)> = Vec::new();
            for index in part.members {
                if cancel.is_set() {
                    return Err(Error::Cancelled);
                }
                let (path, stamp) = files[index];
                let Some(mut file) = open[index].take().or_else(|| reopen(path, stamp)) else { continue };
                // Shorter only at the end, or when it was cut off meanwhile.
                let Some(length) = fill(&mut file, at, &mut scratch) else { continue };
                forget(&file, at, length);
                unreported += length as i64;
                if keep_open {
                    open[index] = Some(file);
                }
                let same = |(bytes, count, _): &&mut (Vec<u8>, usize, Vec<usize>)| {
                    *count == length && bytes[..length] == scratch[..length]
                };
                match splits.iter_mut().find(same) {
                    Some((_, _, members)) => members.push(index),
                    None => {
                        let bytes = std::mem::replace(&mut scratch, spare.pop().unwrap_or_else(|| vec![0; piece]));
                        splits.push((bytes, length, vec![index]));
                    }
                }
                if unreported >= REPORT {
                    read(std::mem::take(&mut unreported));
                }
            }
            for (bytes, length, members) in splits {
                let mut hash = part.hash.clone();
                if members.len() > 1 {
                    hash.update(&bytes[..length]);
                }
                spare.push(bytes);
                if members.len() < 2 {
                    members.iter().for_each(|i| open[*i] = None);
                    continue;
                }
                if length == piece {
                    next.push(Part { members, hash });
                    continue;
                }
                // The end. What was written to while being read is out: what
                // matched may not be what's there now.
                let unchanged = |i: &usize| {
                    let (path, stamp) = files[*i];
                    at + length as u64 == stamp.size && stamp.still_describes(path)
                };
                let members: Vec<usize> = members.into_iter().filter(unchanged).collect();
                if members.len() > 1 {
                    let hash = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
                    matched.push((hash, members));
                }
            }
        }
        pending = next;
        at += piece as u64;
    }
    if unreported > 0 {
        read(unreported);
    }
    Ok(matched)
}

/// Fills the buffer from `at` as far as the file goes; None when it can't be
/// read.
fn fill(file: &mut File, at: u64, buffer: &mut [u8]) -> Option<usize> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut count = 0;
    while count < buffer.len() {
        match file.read(&mut buffer[count..]) {
            Ok(0) => break,
            Ok(read) => count += read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(count)
}
