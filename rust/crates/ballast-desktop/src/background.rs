//! What the system's scheduler and the administrator scan start this program
//! for: work without a window.

use ballast_core::autoclean::{self, Allowed, Settings};
use ballast_core::preferences::Preferences;
use ballast_core::scan::Job;
use ballast_core::schedule::Task;
use ballast_core::{Error, Result, admin_scan, format, low_space, notify, paths, platform};

use crate::logic::engine;
use crate::logic::text::{TRASH, plural};

/// The exit code, when there was such work; None to open the window.
pub fn run() -> Option<u8> {
    let given: Vec<String> = std::env::args_os().skip(1).map_while(|a| a.into_string().ok()).collect();
    let result = match given.first()?.as_str() {
        admin_scan::FLAG => return Some(admin_scan::serve(&given[1..])),
        flag if flag == Task::AutoClean.argument() => auto_clean(),
        flag if flag == Task::SpaceCheck.argument() => check_space(),
        _ => return None,
    };
    Some(match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("ballast: {error}");
            1
        }
    })
}

fn check_space() -> Result<()> {
    platform::check_account()?;
    platform::run_in_background();
    low_space::check(&Preferences::load()?)?;
    Ok(())
}

fn auto_clean() -> Result<()> {
    platform::check_account()?;
    platform::run_in_background();
    // Only by the rules this account's person wrote: anyone can put others
    // somewhere else and point this at them.
    if !Settings::load()?.background || !paths::uses_account_settings() {
        return Err(Error::other("Auto-clean isn't turned on in this account's settings."));
    }
    let run = autoclean::run(Allowed::Rules, &Preferences::load()?, &Job::default())?;
    engine::reload()?;
    let count = run.cleaned().count();
    if count == 0 {
        return Ok(());
    }
    let body = match run.freed {
        0 => format!("Moved to the {TRASH}."),
        freed => format!("{} freed.", format::bytes(freed)),
    };
    notify::post(&format!("Ballast cleaned {}", plural(count, "build folder")), &body)
}
