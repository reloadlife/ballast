//! The engine behind a small C interface, for the Mac app. The contract is
//! in `include/ballast.h`.

mod boundary;
mod clean;
mod command;
mod job;
mod read;
mod rules;
mod scan;

pub use boundary::{Code, ballast_string_free};
pub use clean::{BallastCleaning, BallastVerdict, ballast_clean, ballast_put_back, ballast_verdict_set};
pub use command::{BallastOpinion, ballast_command_line, command_line};
pub use job::{
    BallastCancel, BallastJob, BallastProgress, ballast_cancel_free, ballast_cancel_new, ballast_cancel_set,
};
pub use read::{BallastReader, ballast_reader_ask, ballast_reader_close, ballast_reader_open};
pub use rules::{BallastRules, ballast_assess, ballast_assess_action, ballast_rules_free, ballast_rules_new};
pub use scan::{ballast_full_scan, ballast_graft, ballast_rescan, ballast_update};

use std::ffi::c_char;

#[unsafe(no_mangle)]
pub extern "C" fn ballast_sqlite_version() -> *const c_char {
    // SAFETY: takes nothing, and returns a constant.
    unsafe { rusqlite::ffi::sqlite3_libversion() }
}
