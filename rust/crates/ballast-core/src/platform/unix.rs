use std::ffi::{CStr, CString};
use std::mem::MaybeUninit;

pub(super) fn home_from_user_database() -> Option<String> {
    // SAFETY: called while finding the home folder once, before anything
    // else asks the user database; the strings are copied out right away.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_dir.is_null() {
            return None;
        }
        CStr::from_ptr((*entry).pw_dir).to_str().ok().map(str::to_owned)
    }
}

/// What `df` shows as available and as the size.
#[allow(clippy::unnecessary_cast)] // field types differ between systems
pub(super) fn capacity(path: &str) -> Option<super::Capacity> {
    let path = CString::new(path).ok()?;
    let mut fs = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is NUL-terminated; `fs` is read only once filled in.
    let fs = unsafe {
        if libc::statvfs(path.as_ptr(), fs.as_mut_ptr()) != 0 {
            return None;
        }
        fs.assume_init()
    };
    let unit = fs.f_frsize as i64;
    Some(super::Capacity { free: fs.f_bavail as i64 * unit, total: fs.f_blocks as i64 * unit })
}
