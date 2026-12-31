use ballast_core::autoclean::Settings;
use ballast_core::preferences::Preferences;
use ballast_core::schedule::{self, Task};
use ballast_core::sync::unix_now;
use ballast_core::{Error, Result, dates, format, low_space, platform, status};
use serde::Serialize;

use super::{person, settings::mention_open_app};
use crate::output::Output;

/// Without a subcommand: look now, and notify when free space is low.
#[derive(clap::Args)]
pub struct Options {
    #[command(subcommand)]
    action: Option<Action>,
    /// Started by the system's scheduler: quiet unless something happened
    #[arg(long, hide = true)]
    scheduled: bool,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Look every hour, and warn when free space is low
    On,
    /// Stop looking
    Off,
}

#[derive(Serialize)]
struct Answer {
    free_bytes: i64,
    free: String,
    warn_below_bytes: i64,
    warn_below: String,
    is_low: bool,
    /// A notification was shown just now.
    notified: bool,
    alert: bool,
    /// The system's scheduler looks every hour.
    scheduled: bool,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    platform::check_account()?;
    match options.action {
        Some(Action::On) => turn(true),
        Some(Action::Off) => turn(false),
        None if options.scheduled => {
            platform::run_in_background();
            let preferences = Preferences::load()?;
            if let Some(free) = low_space::check(&preferences)? {
                println!(
                    "{} check-space: {} free, below {} GB; notified",
                    dates::to_iso(unix_now()),
                    format::bytes(free),
                    preferences.low_space_threshold_gb
                );
            }
            Ok(())
        }
        None => look(output),
    }
}

fn look(output: &Output) -> Result<()> {
    let preferences = Preferences::load()?;
    let notified = low_space::check(&preferences)?.is_some();
    let free =
        status::capacity().map(|c| c.free).ok_or_else(|| Error::other("Couldn't read the disk's free space."))?;
    let threshold = preferences.low_space_threshold();
    let answer = Answer {
        free_bytes: free,
        free: format::bytes(free),
        warn_below_bytes: threshold,
        warn_below: format::bytes(threshold),
        is_low: free < threshold,
        notified,
        alert: preferences.low_space_alert,
        scheduled: schedule::is_installed(Task::SpaceCheck),
    };
    output.show(&answer, |a| {
        println!("{} free, {} {}.", a.free, if a.is_low { "below" } else { "above" }, a.warn_below);
        println!(
            "{}",
            match (a.alert, a.scheduled) {
                (true, true) => "Checked every hour.",
                (true, false) => "Not checked on its own. `ballast check-space on` looks every hour.",
                (false, _) => "Warnings are off. `ballast check-space on` turns them on.",
            }
        );
    })
}

fn turn(on: bool) -> Result<()> {
    person::required()?;
    let preferences = Preferences::change(|p| {
        p.low_space_alert = on;
        Ok(())
    })?;
    schedule::sync(&Settings::default(), &preferences, &[Task::SpaceCheck])?;
    if !on {
        println!("Free space isn't checked any more.");
    } else if schedule::is_installed(Task::SpaceCheck) {
        println!(
            "Free space is checked every hour, with a warning below {} GB, at most once a day unless it keeps dropping.",
            preferences.low_space_threshold_gb
        );
    } else {
        println!("Saved, but not scheduled: BALLAST_DATA_DIR is set, so this is a trial.");
    }
    mention_open_app();
    Ok(())
}
