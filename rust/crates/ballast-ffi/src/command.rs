//! The `ballast` command, run by the Mac app's own program: one binary to
//! sign, update and give permissions to, and the app's rules are asked about
//! everything the command may remove.

use std::ffi::{CString, OsString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};

use ballast_core::catalog::CleanAction;
use ballast_core::safety::{self, OtherEngine, Safety};

use crate::clean::BallastVerdict;

/// The app's verdict on removing a path, or, with an action's JSON, on doing
/// that to it.
pub type BallastOpinion = unsafe extern "C" fn(*const c_char, bool, bool, *const c_char, *mut BallastVerdict);

struct App(BallastOpinion);

impl App {
    fn ask(&self, path: &str, is_directory: bool, minds_protection: bool, action: Option<&CleanAction>) -> Safety {
        let action = action.map(|a| CString::new(serde_json::to_string(a).expect("plain values")));
        let (Ok(path), Ok(action)) = (CString::new(path), action.transpose()) else {
            return BallastVerdict::new().answer();
        };
        let action = action.as_ref().map_or(std::ptr::null(), |a| a.as_ptr());
        let mut verdict = BallastVerdict::new();
        // SAFETY: all of them live until the callback returns.
        unsafe { (self.0)(path.as_ptr(), is_directory, minds_protection, action, &mut verdict) };
        verdict.answer()
    }
}

impl OtherEngine for App {
    fn judge(&self, path: &str, is_directory: bool, minds_protection: bool) -> Safety {
        self.ask(path, is_directory, minds_protection, None)
    }
    fn judge_action(&self, path: &str, action: &CleanAction) -> Safety {
        self.ask(path, true, true, Some(action))
    }
}

/// What the command exits with after a bug in it, as any Rust program.
const PANICKED: u8 = 101;

pub fn command_line(arguments: Vec<OsString>, opinion: BallastOpinion) -> i32 {
    safety::ask_too(Box::new(App(opinion)));
    // The panic has already said what went wrong.
    catch_unwind(AssertUnwindSafe(|| ballast_cli::run(arguments))).unwrap_or(PANICKED).into()
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_command_line(opinion: Option<BallastOpinion>) -> i32 {
    // Without the app's rules there is no cleaning.
    let Some(opinion) = opinion else { return PANICKED.into() };
    // As the system gave them: a path needn't be valid text.
    command_line(std::env::args_os().collect(), opinion)
}
