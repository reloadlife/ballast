//! How a file shares its storage with others: hard links are one file with
//! several names, clones (APFS, Btrfs, XFS) are files with blocks in common.
//! Deleting one of either frees less than its size.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

use std::fs::File;
use std::path::Path;

/// What the file system says about one file's blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sharing {
    /// Bytes no other file uses: what deleting this file alone frees.
    pub private_bytes: i64,
    /// The same for untouched clones of each other.
    pub clone_id: Option<u64>,
    /// How many files use this clone's storage, this one included. Only
    /// macOS says.
    pub clone_count: Option<u32>,
    /// Every block is shared with another file.
    pub shares_all: bool,
}

impl Sharing {
    /// On a file system where files never share blocks.
    #[cfg(not(target_os = "macos"))]
    fn separate(bytes: i64) -> Self {
        Self { private_bytes: bytes, clone_id: None, clone_count: Some(1), shares_all: false }
    }
}

/// How to ask on one volume, worked out once for all its files.
pub struct Volume(system::Volume);

impl Volume {
    pub fn holding(path: &Path) -> Self {
        Self(system::Volume::holding(path))
    }

    /// None when it can't be told. `bytes` is the file's allocated size.
    pub fn sharing(&self, path: &Path, bytes: i64) -> Option<Sharing> {
        self.0.sharing(path, bytes)
    }
}

/// Which file on disk something is, whatever it's called.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Identity {
    pub device: u64,
    pub inode: u64,
    /// How many names it has.
    pub links: u32,
}

impl Identity {
    pub fn of(file: &File) -> Option<Self> {
        system::identity(file)
    }

    /// Doesn't follow links or read the file.
    pub fn at(path: &Path) -> Option<Self> {
        system::identity_at(path)
    }

    pub fn is_same_file(&self, other: &Self) -> bool {
        (self.device, self.inode) == (other.device, other.inode)
    }
}

#[cfg(unix)]
mod unix {
    use std::fs::Metadata;
    use std::os::unix::fs::MetadataExt;

    use super::Identity;

    fn of(info: Metadata) -> Option<Identity> {
        Some(Identity { device: info.dev(), inode: info.ino(), links: info.nlink().try_into().ok()? })
    }

    pub fn identity(file: &std::fs::File) -> Option<Identity> {
        of(file.metadata().ok()?)
    }

    pub fn identity_at(path: &std::path::Path) -> Option<Identity> {
        of(std::fs::symlink_metadata(path).ok()?)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::paths;

    /// Bytes no file system can store smaller.
    pub fn random(count: usize) -> Vec<u8> {
        use std::hash::{BuildHasher, Hasher, RandomState};
        let mut state = RandomState::new().build_hasher().finish() | 1;
        let mut bytes = Vec::with_capacity(count + 8);
        while bytes.len() < count {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            bytes.extend(state.to_ne_bytes());
        }
        bytes.truncate(count);
        bytes
    }

    /// False where files can't be cloned; there's nothing to test there.
    pub fn clone_file(from: &str, to: &str) -> bool {
        let (from, to) = (paths::native(from), paths::native(to));
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::ffi::OsStrExt;
            let path = |p: &std::path::Path| std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
            // SAFETY: both are NUL-terminated.
            unsafe { libc::clonefile(path(&from).as_ptr(), path(&to).as_ptr(), 0) == 0 }
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let (from, new) = (std::fs::File::open(from).unwrap(), std::fs::File::create(&to).unwrap());
            // On disk first: blocks without a place aren't shown as shared.
            from.sync_all().unwrap();
            // SAFETY: two open descriptors.
            let cloned = unsafe { libc::ioctl(new.as_raw_fd(), libc::FICLONE as _, from.as_raw_fd()) } == 0;
            new.sync_all().unwrap();
            if !cloned {
                std::fs::remove_file(to).unwrap();
            }
            cloned
        }
        #[cfg(windows)]
        {
            let _ = (from, to);
            false
        }
    }
}
