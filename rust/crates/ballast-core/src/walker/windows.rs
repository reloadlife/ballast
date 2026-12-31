//! Folder listings on Windows: allocated sizes and file numbers for many
//! entries in one call, without opening any file.

use std::cell::RefCell;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND, GetLastError,
    HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::*;

use super::{Entry, EntryKind, Outcome, Root, Walk};
use crate::platform;

pub(super) struct Buffer(Vec<u64>);

/// 64 KB, the most a network redirector accepts too.
const WORDS: usize = 8 * 1024;

pub(super) fn with_buffer<T>(body: impl FnOnce(&mut Buffer) -> T) -> T {
    thread_local!(static BUFFER: RefCell<Buffer> = RefCell::new(Buffer(vec![0; WORDS])));
    BUFFER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut buffer) => body(&mut buffer),
        Err(_) => body(&mut Buffer(vec![0; WORDS])),
    })
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// The index stores errno values on every system.
fn errno() -> i32 {
    // SAFETY: reads this thread's last error.
    match unsafe { GetLastError() } {
        ERROR_ACCESS_DENIED => platform::EACCES,
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => platform::ENOENT,
        _ => platform::EIO,
    }
}

/// Opens the item itself, never what a link points at. `BACKUP_SEMANTICS`
/// is what lets a folder be opened at all.
fn open(path: &Path, access: u32) -> Result<Handle, i32> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE { Err(errno()) } else { Ok(Handle(handle)) }
}

fn information(handle: &Handle) -> Result<BY_HANDLE_FILE_INFORMATION, i32> {
    // SAFETY: all zeros is a valid value, and the call fills it in.
    unsafe {
        let mut info = std::mem::zeroed();
        if GetFileInformationByHandle(handle.0, &mut info) == 0 { Err(errno()) } else { Ok(info) }
    }
}

/// 100 ns steps since 1601 → seconds since 1970.
fn unix(time: i64) -> i64 {
    time / 10_000_000 - 11_644_473_600
}

fn is_folder(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_DIRECTORY != 0
}

fn modified(info: &BY_HANDLE_FILE_INFORMATION) -> i64 {
    let time = info.ftLastWriteTime;
    unix(((time.dwHighDateTime as i64) << 32) | time.dwLowDateTime as i64)
}

pub(super) fn root(path: &Path) -> Result<Option<Root>, i32> {
    let info = information(&open(path, FILE_READ_ATTRIBUTES)?)?;
    let folder = is_folder(info.dwFileAttributes) && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0;
    Ok(folder.then(|| Root { device: info.dwVolumeSerialNumber as u64, meta: (0, modified(&info)) }))
}

pub(super) fn device(path: &Path) -> Option<u64> {
    let info = information(&open(path, FILE_READ_ATTRIBUTES).ok()?).ok()?;
    Some(info.dwVolumeSerialNumber as u64)
}

pub(super) fn file_bytes(path: &Path) -> Option<i64> {
    let handle = open(path, FILE_READ_ATTRIBUTES).ok()?;
    if is_folder(information(&handle).ok()?.dwFileAttributes) {
        return None;
    }
    // SAFETY: as in `information`; the size passed is the struct's.
    unsafe {
        let mut info: FILE_STANDARD_INFO = std::mem::zeroed();
        let size = size_of::<FILE_STANDARD_INFO>() as u32;
        (GetFileInformationByHandleEx(handle.0, FileStandardInfo, (&raw mut info).cast(), size) != 0)
            .then_some(info.AllocationSize)
    }
}

pub(super) fn list(
    path: &Path,
    meta: Option<(i64, i64)>,
    entries: Option<u32>,
    walk: &Walk,
    buffer: &mut Buffer,
    each: &mut dyn FnMut(Entry),
) -> Outcome {
    let meta = meta.unwrap_or((0, 0));
    let folder = match open(path, FILE_LIST_DIRECTORY) {
        Ok(folder) => folder,
        Err(err) => return Outcome { meta, err },
    };
    let mut first = true;
    loop {
        let size = buffer.0.len() * 8;
        // SAFETY: the buffer is `size` bytes, aligned for the records in it.
        let ok = unsafe {
            GetFileInformationByHandleEx(folder.0, FileIdBothDirectoryInfo, buffer.0.as_mut_ptr().cast(), size as u32)
        };
        if ok == 0 {
            // SAFETY: reads this thread's last error.
            let done = unsafe { GetLastError() } == ERROR_NO_MORE_FILES;
            return Outcome { meta, err: if done || !first { 0 } else { errno() } };
        }
        first = false;
        let mut at = 0usize;
        loop {
            // SAFETY: the system wrote a record here, its name right behind it.
            let (record, name) = unsafe {
                let record = buffer.0.as_ptr().cast::<u8>().add(at).cast::<FILE_ID_BOTH_DIR_INFO>();
                let length = (*record).FileNameLength as usize / 2;
                (&*record, std::slice::from_raw_parts((&raw const (*record).FileName).cast::<u16>(), length))
            };
            if name != [b'.' as u16] && name != [b'.' as u16; 2] {
                entry(record, name, walk, each);
            }
            if record.NextEntryOffset == 0 {
                break;
            }
            at += record.NextEntryOffset as usize;
        }
    }
}

/// OneDrive and similar mark their folders as reparse points too, but those
/// are real folders to go into: every tag of the form 0x9000_x01A.
fn is_cloud_tag(tag: u32) -> bool {
    tag & 0xFFFF_0FFF == 0x9000_001A
}

fn entry(record: &FILE_ID_BOTH_DIR_INFO, name: &[u16], walk: &Walk, each: &mut dyn FnMut(Entry)) {
    let native = OsString::from_wide(name);
    let text = native.to_string_lossy();
    let attributes = record.FileAttributes;
    let modified = unix(record.LastWriteTime);
    // For a reparse point, this field holds its tag.
    let is_link = attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !is_cloud_tag(record.EaSize);
    if is_folder(attributes) && !is_link {
        // Not on this disk, and opening it would download its listing.
        if attributes & FILE_ATTRIBUTE_RECALL_ON_OPEN != 0 {
            return;
        }
        each(Entry {
            name: &text,
            kind: EntryKind::Folder { native: &native, meta: Some((0, modified)), entries: None },
        });
        return;
    }
    // Junctions and mounted volumes land here: they take no space themselves.
    let regular = !is_link && !is_folder(attributes);
    let bytes = if regular { record.AllocationSize } else { 0 };
    let inode = record.FileId as u64;
    each(Entry {
        name: &text,
        kind: EntryKind::File {
            bytes,
            size: record.EndOfFile,
            modified,
            link: (regular && bytes > 0 && inode != 0).then_some((walk.device, inode)),
            inode,
            regular,
        },
    });
}
