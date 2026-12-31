//! Progress and cancellation.

use std::ffi::{CString, c_char, c_void};
use std::ptr::null;
use std::time::Duration;

use ballast_core::scan::{Job, ScanStatus};
use ballast_core::sync::CancelFlag;

pub struct BallastCancel(pub(crate) CancelFlag);

#[unsafe(no_mangle)]
pub extern "C" fn ballast_cancel_new() -> *mut BallastCancel {
    Box::into_raw(Box::new(BallastCancel(CancelFlag::new())))
}

/// # Safety
/// `cancel` is NULL or from `ballast_cancel_new` and not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_cancel_set(cancel: *const BallastCancel) {
    // SAFETY: as the caller promises.
    if let Some(cancel) = unsafe { cancel.as_ref() } {
        cancel.0.set();
    }
}

/// # Safety
/// As for `ballast_cancel_set`, and it isn't used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_cancel_free(cancel: *mut BallastCancel) {
    if !cancel.is_null() {
        // SAFETY: made by `Box::into_raw`.
        drop(unsafe { Box::from_raw(cancel) });
    }
}

#[repr(C)]
pub struct BallastProgress {
    pub title: *const c_char,
    pub is_walking: bool,
    pub path: *const c_char,
    pub folders: u64,
    pub files: u64,
    pub bytes: i64,
}

type Report = unsafe extern "C" fn(*mut c_void, *const BallastProgress);

#[repr(C)]
pub struct BallastJob {
    pub context: *mut c_void,
    pub report: Option<Report>,
    pub cancel: *const BallastCancel,
    pub wait_seconds: f64,
}

/// The caller's context, which the header says may be used from any thread.
struct Listener {
    context: *mut c_void,
    report: Report,
}
// SAFETY: the header makes the caller promise it.
unsafe impl Send for Listener {}
// SAFETY: as above.
unsafe impl Sync for Listener {}

impl Listener {
    fn send(&self, status: ScanStatus) {
        let text = |text: String| CString::new(text.replace('\0', "\u{FFFD}")).expect("just replaced");
        let title = text(status.title);
        let walk = status.walk.map(|w| (text(w.path), w.dirs, w.files, w.bytes));
        let progress = BallastProgress {
            title: title.as_ptr(),
            is_walking: walk.is_some(),
            path: walk.as_ref().map_or(null(), |w| w.0.as_ptr()),
            folders: walk.as_ref().map_or(0, |w| w.1),
            files: walk.as_ref().map_or(0, |w| w.2),
            bytes: walk.as_ref().map_or(0, |w| w.3),
        };
        // SAFETY: the strings live until the callback returns.
        unsafe { (self.report)(self.context, &progress) };
    }
}

/// Runs `body` with the caller's job, or a quiet one for NULL.
///
/// # Safety
/// `job` is NULL or valid, with everything it points to, during the call.
pub(crate) unsafe fn with_job<T>(job: *const BallastJob, body: impl FnOnce(&Job) -> T) -> T {
    // SAFETY: as the caller promises.
    let Some(job) = (unsafe { job.as_ref() }) else { return body(&Job::default()) };
    let listener = job.report.map(|report| Listener { context: job.context, report });
    let report = |status| {
        if let Some(listener) = &listener {
            listener.send(status);
        }
    };
    // SAFETY: as the caller promises.
    let cancel = unsafe { job.cancel.as_ref() }.map(|c| c.0.clone()).unwrap_or_default();
    // NaN and negative numbers don't wait.
    let patience = Duration::try_from_secs_f64(job.wait_seconds).unwrap_or(Duration::ZERO);
    body(&Job { report: &report, cancel, wait: !patience.is_zero(), patience: Some(patience), ..Default::default() })
}
