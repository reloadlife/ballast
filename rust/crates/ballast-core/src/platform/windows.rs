use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, MoveFileExW, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_PROPERTY_QUERY,
    StorageDeviceSeekPenaltyProperty,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, PROCESS_MODE_BACKGROUND_BEGIN, SetPriorityClass, SetThreadPriority,
    THREAD_MODE_BACKGROUND_BEGIN,
};

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// Asks the drive whether reading in random order costs it a seek.
pub(super) fn is_rotational(path: &str) -> Option<bool> {
    let drive = path.get(..2).filter(|d| d.ends_with(':'))?;
    let name = wide(format!(r"\\.\{drive}").as_ref());
    // SAFETY: `name` is NUL-terminated; asking for no access needs no
    // administrator; both structs are plain data of the sizes passed.
    unsafe {
        let handle = CreateFileW(
            name.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut query: STORAGE_PROPERTY_QUERY = std::mem::zeroed();
        query.PropertyId = StorageDeviceSeekPenaltyProperty;
        query.QueryType = PropertyStandardQuery;
        let mut answer: DEVICE_SEEK_PENALTY_DESCRIPTOR = std::mem::zeroed();
        let mut returned = 0;
        let ok = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of_val(&query) as u32,
            (&raw mut answer).cast(),
            size_of_val(&answer) as u32,
            &mut returned,
            std::ptr::null_mut(),
        );
        CloseHandle(handle);
        (ok != 0).then_some(answer.IncursSeekPenalty)
    }
}

/// Lowers the priority of the processor, the disk and memory together.
pub(super) fn run_in_background() {
    // SAFETY: the current process's own handle needs no closing.
    unsafe { SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_BEGIN) };
}

pub(super) fn run_thread_in_background() {
    // SAFETY: as above.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

pub(super) fn rename_without_replacing(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let (from, to) = (wide(from.as_ref()), wide(to.as_ref()));
    // SAFETY: both are NUL-terminated. No flags: not over a file, and not by
    // copying to another disk.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

pub(super) fn capacity(path: &str) -> Option<super::Capacity> {
    let path = wide(path.as_ref());
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: `path` is NUL-terminated and the numbers outlive the call.
    let ok = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (ok != 0).then_some(super::Capacity { free: free as i64, total: total as i64 })
}

/// The serial number `vol` shows.
pub(super) fn volume_id(path: &str) -> Option<String> {
    let serial = crate::walker::device(path)?;
    Some(format!("{:04X}-{:04X}", serial >> 16 & 0xFFFF, serial & 0xFFFF))
}
