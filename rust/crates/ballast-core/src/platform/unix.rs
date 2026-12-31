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

#[allow(clippy::useless_conversion)] // its width differs between systems
pub(super) fn local_offset(time: i64) -> i64 {
    let time = time as libc::time_t;
    let mut local = MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both outlive the call, and all zeros is a valid `tm`.
    unsafe {
        libc::localtime_r(&time, local.as_mut_ptr());
        local.assume_init().tm_gmtoff.into()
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

/// A rename the kernel itself refuses when `to` exists; where the file system
/// can't do that, a look first.
pub(super) fn rename_without_replacing(
    from: &std::path::Path,
    to: &std::path::Path,
    exclusive: impl Fn(&CStr, &CStr) -> i32,
) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = |p: &std::path::Path| CString::new(p.as_os_str().as_bytes()).map_err(std::io::Error::other);
    if exclusive(&path(from)?, &path(to)?) == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if !matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)) {
        return Err(error);
    }
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
}
