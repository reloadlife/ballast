//! The engine behind a small C interface, for the Mac app. The contract is
//! in `include/ballast.h`.

mod boundary;
mod job;
mod scan;

pub use boundary::{Code, ballast_string_free};
pub use job::{
    BallastCancel, BallastJob, BallastProgress, ballast_cancel_free, ballast_cancel_new, ballast_cancel_set,
};
pub use scan::{ballast_full_scan, ballast_graft, ballast_rescan, ballast_update};

use std::ffi::c_char;

#[unsafe(no_mangle)]
pub extern "C" fn ballast_sqlite_version() -> *const c_char {
    // SAFETY: takes nothing, and returns a constant.
    unsafe { rusqlite::ffi::sqlite3_libversion() }
}
