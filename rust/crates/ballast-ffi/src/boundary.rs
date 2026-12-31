//! What every call shares: text in and out, codes, and no panics.

use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};

use ballast_core::Error;
use serde::de::DeserializeOwned;

/// `BALLAST_…` in the header.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Ok = 0,
    Cancelled = 1,
    NeedsFullScan = 2,
    VolumeGone = 3,
    Busy = 4,
    IndexFailed = 5,
    Failed = 6,
    BadArgument = 7,
    Panicked = 8,
}

pub(crate) struct Failure(pub Code, pub String);

pub(crate) type Answer<T> = Result<T, Failure>;

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Cancelled => Self(Code::Cancelled, error.to_string()),
            Error::NeedsFullScan(reason) => Self(Code::NeedsFullScan, reason.to_string()),
            Error::VolumeGone(name) => Self(Code::VolumeGone, name),
            Error::Busy => Self(Code::Busy, error.to_string()),
            Error::Sqlite(error) => Self(Code::IndexFailed, error.to_string()),
            error => Self(Code::Failed, error.to_string()),
        }
    }
}

pub(crate) fn bad_argument(what: impl Into<String>) -> Failure {
    Failure(Code::BadArgument, what.into())
}

/// Text for the caller to keep. A NUL inside would cut it short, and no
/// path or message has one.
pub(crate) fn give(text: String) -> *mut c_char {
    CString::new(text.replace('\0', "\u{FFFD}")).expect("just replaced").into_raw()
}

/// # Safety
/// `text` is NULL or came from this library, and isn't used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_string_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: made by `CString::into_raw` in `give`.
        drop(unsafe { CString::from_raw(text) });
    }
}

/// # Safety
/// `text` is NULL or NUL-terminated for as long as the result is used.
pub(crate) unsafe fn text<'a>(text: *const c_char, what: &str) -> Answer<&'a str> {
    if text.is_null() {
        return Err(bad_argument(format!("{what} is missing")));
    }
    // SAFETY: as the caller promises.
    unsafe { CStr::from_ptr(text) }.to_str().map_err(|_| bad_argument(format!("{what} isn't valid text")))
}

/// # Safety
/// As for [`text`].
pub(crate) unsafe fn json<T: DeserializeOwned>(input: *const c_char, what: &str) -> Answer<T> {
    // SAFETY: as the caller promises.
    let input = unsafe { text(input, what) }?;
    serde_json::from_str(input).map_err(|e| bad_argument(format!("{what} can't be read: {e}")))
}

/// Runs one call: its code goes back, its message into `error`.
///
/// # Safety
/// `error` is NULL or writable.
pub(crate) unsafe fn call(error: *mut *mut c_char, body: impl FnOnce() -> Answer<()>) -> i32 {
    let result = catch_unwind(AssertUnwindSafe(body)).unwrap_or_else(|panic| {
        let text = panic.downcast_ref::<String>().map(String::as_str).or(panic.downcast_ref::<&str>().copied());
        let text = format!("Ballast's engine stopped unexpectedly: {}", text.unwrap_or("no reason given"));
        // Dropping it could panic again, outside the net.
        std::mem::forget(panic);
        Err(Failure(Code::Panicked, text))
    });
    let (code, message) = match result {
        Ok(()) => (Code::Ok, std::ptr::null_mut()),
        Err(Failure(code, message)) => (code, give(message)),
    };
    if error.is_null() {
        // SAFETY: just made, or NULL.
        unsafe { ballast_string_free(message) };
    } else {
        // SAFETY: writable, as the caller promises.
        unsafe { error.write(message) };
    }
    code as i32
}

/// # Safety
/// `out` is NULL or writable.
pub(crate) unsafe fn put<T>(out: *mut T, value: T) {
    if !out.is_null() {
        // SAFETY: as the caller promises.
        unsafe { out.write(value) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(body: impl FnOnce() -> Answer<()>) -> (i32, Option<String>) {
        let mut error = std::ptr::null_mut();
        // SAFETY: `error` is a local, and its text is freed once.
        unsafe {
            let code = call(&mut error, body);
            let message = (!error.is_null()).then(|| CStr::from_ptr(error).to_str().unwrap().to_owned());
            ballast_string_free(error);
            (code, message)
        }
    }

    #[test]
    fn a_panic_is_a_code_and_a_message() {
        let (code, message) = run(|| panic!("row {} is missing", 7));
        assert_eq!(code, Code::Panicked as i32);
        assert!(message.unwrap().ends_with("row 7 is missing"));
        assert_eq!(run(|| Ok(())), (0, None));
    }

    #[test]
    fn missing_and_broken_arguments_are_refused() {
        // SAFETY: NULL and constants.
        unsafe {
            assert_eq!(run(|| text(std::ptr::null(), "x").map(drop)).0, Code::BadArgument as i32);
            assert_eq!(run(|| text(c"\xff".as_ptr(), "x").map(drop)).0, Code::BadArgument as i32);
            assert_eq!(run(|| json::<Vec<i32>>(c"[1,".as_ptr(), "x").map(drop)).0, Code::BadArgument as i32);
            assert_eq!(call(std::ptr::null_mut(), || Err(bad_argument("nobody listens"))), 7);
            ballast_string_free(std::ptr::null_mut());
        }
    }
}
