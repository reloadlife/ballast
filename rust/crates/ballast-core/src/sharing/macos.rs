//! APFS says how much of a file is its own, and how many clones it has.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::Sharing;
pub(super) use super::unix::{identity, identity_at};

pub(super) struct Volume;

const CLONE_REFCNT: u32 = 0x1000;
const SHARES_ALL_BLOCKS: u64 = 0x40;

impl Volume {
    pub fn holding(_: &Path) -> Self {
        Self
    }

    /// None on a volume that isn't APFS.
    pub fn sharing(&self, path: &Path, bytes: i64) -> Option<Sharing> {
        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut request = libc::attrlist {
            bitmapcount: 5,
            reserved: 0,
            commonattr: libc::ATTR_CMN_RETURNED_ATTRS,
            volattr: 0,
            dirattr: 0,
            fileattr: 0,
            forkattr: libc::ATTR_CMNEXT_PRIVATESIZE
                | libc::ATTR_CMNEXT_CLONEID
                | libc::ATTR_CMNEXT_EXT_FLAGS
                | CLONE_REFCNT,
        };
        let mut answer = [0u8; 128];
        // SAFETY: the path is NUL-terminated, and the size is the buffer's.
        let ok = unsafe {
            libc::getattrlist(
                path.as_ptr(),
                (&raw mut request).cast(),
                answer.as_mut_ptr().cast(),
                answer.len(),
                libc::FSOPT_ATTR_CMN_EXTENDED | libc::FSOPT_NOFOLLOW,
            )
        };
        if ok != 0 {
            return None;
        }
        // Length, then which attributes came back (five words, the last one
        // for these), then each in the order of its bit.
        let returned = u32::from_ne_bytes(answer[20..24].try_into().ok()?);
        let mut at = 24;
        let mut next = |bit: u32, size: usize| {
            if returned & bit == 0 {
                return None;
            }
            let mut value = [0u8; 8];
            value[..size].copy_from_slice(answer.get(at..at + size)?);
            at += size;
            Some(u64::from_ne_bytes(value))
        };
        let private = next(libc::ATTR_CMNEXT_PRIVATESIZE, 8)? as i64;
        let clone_id = next(libc::ATTR_CMNEXT_CLONEID, 8);
        let flags = next(libc::ATTR_CMNEXT_EXT_FLAGS, 8).unwrap_or(0);
        let count = next(CLONE_REFCNT, 4).unwrap_or(1) as u32;
        Some(Sharing {
            private_bytes: private.min(bytes),
            clone_id,
            clone_count: Some(count),
            shares_all: flags & SHARES_ALL_BLOCKS != 0,
        })
    }
}
