//! `ballast`: the engine on the command line, for people and agents.
//!
//! What it may clean is narrower than what an app may: only what Ballast
//! lists itself and calls safe, only to the Trash, and only once told to
//! (`--yes`). Everything else is listed with the reason and left to a person.
//!
//! A library, so the Mac app can be the command too: see `ballast-ffi`.

mod commands;
mod interrupt;
mod output;

use std::ffi::OsString;

use ballast_core::admin_scan;
use clap::Parser;

use commands::Command;
use output::Output;

#[derive(Parser)]
#[command(
    name = "ballast",
    version,
    about = "See what fills your disk, and clean what is safe to remove.",
    max_term_width = 100
)]
struct Arguments {
    /// Print JSON a program can read
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

/// The app's older command lines, which schedulers were given, as today's.
fn current(mut given: Vec<OsString>) -> Vec<OsString> {
    let words: Vec<&str> = given.iter().skip(1).filter_map(|a| a.to_str()).collect();
    let now: &[&str] = match words[..] {
        ["--auto-clean"] => &["auto-clean", "run", "--scheduled"],
        ["--auto-clean", "--dry-run"] => &["auto-clean", "run", "--scheduled", "--dry-run"],
        ["--check-space"] => &["check-space", "--scheduled"],
        ["--index", "full"] => &["scan", "--background", "--full"],
        ["--index", "update"] => &["scan", "--background"],
        _ => return given,
    };
    given.truncate(1);
    given.extend(now.iter().map(OsString::from));
    given
}

/// Runs one command line, the program's own name first, and returns the code
/// to exit with. Help and mistakes in the line exit by themselves.
///
/// It takes the process over: call it first, from the main thread.
pub fn run(given: Vec<OsString>) -> u8 {
    #[cfg(unix)]
    // SAFETY: before any other thread. `ballast list | head` should end
    // quietly, not with an error about a closed pipe.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    // This program again, started as administrator by `admin-scan`.
    if given.get(1).is_some_and(|a| a == admin_scan::FLAG) {
        let rest: Option<Vec<String>> = given.into_iter().skip(2).map(|a| a.into_string().ok()).collect();
        return rest.map_or(1, |rest| admin_scan::serve(&rest));
    }
    let arguments = Arguments::parse_from(current(given));
    let output = Output { json: arguments.json };
    match commands::run(arguments.command, &output) {
        Ok(()) => 0,
        Err(error) => {
            output.fail(&error.to_string());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    #[test]
    fn the_command_line_is_consistent() {
        super::Arguments::command().debug_assert();
    }

    #[test]
    fn the_apps_older_command_lines_still_work() {
        use clap::Parser;
        for line in [
            &["--auto-clean"][..],
            &["--auto-clean", "--dry-run"],
            &["--check-space"],
            &["--index", "full"],
            &["--index", "update"],
        ] {
            let given = ["ballast"].iter().chain(line).map(Into::into).collect();
            let now = super::current(given);
            assert!(!now[1].to_str().unwrap().starts_with("--"), "{now:?}");
            assert!(super::Arguments::try_parse_from(now).is_ok(), "{line:?}");
        }
        let modern: Vec<std::ffi::OsString> = ["ballast", "clean", "--safe"].map(Into::into).into();
        assert_eq!(super::current(modern.clone()), modern);
    }
}
