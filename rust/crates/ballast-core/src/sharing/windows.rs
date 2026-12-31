//! NTFS files share storage only as hard links. ReFS can share blocks too,
//! but doesn't say which.

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    GetFileInformationByHandle, GetVolumeInformationByHandleW,
};
use windows_sys::Win32::System::SystemServices::FILE_SUPPORTS_BLOCK_REFCOUNTING;

use super::{Identity, Sharing};

pub(super) struct Volume {
    is_separate: bool,
}

/// The item itself, without reading it or fetching it from the cloud.
fn open(path: &Path) -> Option<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()
}

impl Volume {
    pub fn holding(path: &Path) -> Self {
        let flags = open(path).and_then(|file| {
            let mut flags = 0;
            // SAFETY: an open handle; everything not asked for may be null.
            let ok = unsafe {
                GetVolumeInformationByHandleW(
                    file.as_raw_handle(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut flags,
                    std::ptr::null_mut(),
                    0,
                )
            };
            (ok != 0).then_some(flags)
        });
        Self { is_separate: flags.is_some_and(|f| f & FILE_SUPPORTS_BLOCK_REFCOUNTING == 0) }
    }

    pub fn sharing(&self, _: &Path, bytes: i64) -> Option<Sharing> {
        self.is_separate.then(|| Sharing::separate(bytes))
    }
}

pub(super) fn identity(file: &File) -> Option<Identity> {
    // SAFETY: an open handle; all zeros is a valid value, and the call fills
    // it in.
    let info = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0 {
            return None;
        }
        info
    };
    Some(Identity {
        device: info.dwVolumeSerialNumber.into(),
        inode: u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
        links: info.nNumberOfLinks,
    })
}

pub(super) fn identity_at(path: &Path) -> Option<Identity> {
    identity(&open(path)?)
}
