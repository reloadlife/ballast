//! `FIEMAP`: where a file's blocks are, and which of them other files use.

use std::ffi::CString;
use std::hash::Hasher;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::Sharing;
pub(super) use super::unix::{identity, identity_at};

pub(super) enum Volume {
    /// Files here never share blocks.
    Separate,
    Extents,
    /// They can, but there's no telling which do (ZFS, bcachefs), or what's
    /// below isn't ours to free (a container's layers).
    Unknown,
}

const BTRFS: i64 = 0x9123_683E;
const XFS: i64 = 0x5846_5342;
/// ext2 to ext4, tmpfs, exFAT, FAT, NTFS, F2FS.
const SEPARATE: [i64; 7] = [0xEF53, 0x0102_1994, 0x2011_BAB0, 0x4D44, 0x7366_746E, 0x5346_544E, 0xF2F5_2010];

impl Volume {
    #[allow(clippy::unnecessary_cast)] // the field's type differs between C libraries
    pub fn holding(path: &Path) -> Self {
        let Ok(path) = CString::new(path.as_os_str().as_bytes()) else { return Self::Unknown };
        let mut fs = MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: `path` is NUL-terminated; `fs` is read only once filled in.
        let kind = unsafe {
            if libc::statfs(path.as_ptr(), fs.as_mut_ptr()) != 0 {
                return Self::Unknown;
            }
            fs.assume_init().f_type as i64
        };
        match kind {
            BTRFS | XFS => Self::Extents,
            _ if SEPARATE.contains(&kind) => Self::Separate,
            _ => Self::Unknown,
        }
    }

    pub fn sharing(&self, path: &Path, bytes: i64) -> Option<Sharing> {
        match self {
            Self::Separate => Some(Sharing::separate(bytes)),
            Self::Extents => extents(path, bytes),
            Self::Unknown => None,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Extent {
    logical: u64,
    physical: u64,
    length: u64,
    reserved: [u64; 2],
    flags: u32,
    reserved2: [u32; 3],
}

const BATCH: usize = 128;

#[repr(C)]
struct Map {
    start: u64,
    length: u64,
    flags: u32,
    mapped: u32,
    count: u32,
    reserved: u32,
    extents: [Extent; BATCH],
}

const FS_IOC_FIEMAP: u32 = 0xC020_660B;
const LAST: u32 = 0x1;
/// Not written to a place yet, so nothing can share it.
const NO_PLACE: u32 = 0x2 | 0x4;
const SHARED: u32 = 0x2000;

fn extents(path: &Path, bytes: i64) -> Option<Sharing> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file = std::fs::OpenOptions::new().read(true).custom_flags(flags).open(path).ok()?;
    let empty = Extent { logical: 0, physical: 0, length: 0, reserved: [0; 2], flags: 0, reserved2: [0; 3] };
    let mut map =
        Map { start: 0, length: 0, flags: 0, mapped: 0, count: BATCH as u32, reserved: 0, extents: [empty; BATCH] };
    let (mut private, mut shared) = (0i64, 0i64);
    let mut places = rustc_hash::FxHasher::default();
    loop {
        map.length = u64::MAX - map.start;
        // SAFETY: an open descriptor, and room for as many extents as `count`
        // says. The request's type differs between C libraries.
        if unsafe { libc::ioctl(file.as_raw_fd(), FS_IOC_FIEMAP as _, &raw mut map) } != 0 {
            return None;
        }
        let found = map.extents.get(..map.mapped as usize)?;
        for extent in found {
            if extent.flags & SHARED != 0 && extent.flags & NO_PLACE == 0 {
                shared += extent.length as i64;
            } else {
                private += extent.length as i64;
            }
            for number in [extent.logical, extent.physical, extent.length] {
                places.write_u64(number);
            }
        }
        match found.last() {
            Some(last) if last.flags & LAST == 0 => map.start = last.logical + last.length,
            _ => break,
        }
    }
    if shared == 0 {
        return Some(Sharing::separate(bytes));
    }
    // Two files in the very same blocks are clones. How many more there are,
    // in snapshots for one, the file system doesn't say.
    let shares_all = private == 0;
    Some(Sharing {
        private_bytes: private.min(bytes),
        clone_id: shares_all.then(|| places.finish()),
        clone_count: None,
        shares_all,
    })
}
