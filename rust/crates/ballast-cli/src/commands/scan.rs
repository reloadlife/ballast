use std::time::Instant;

use ballast_core::error::FullScanReason;
use ballast_core::reader::Reader;
use ballast_core::scan::{self, IndexTarget, Job};
use ballast_core::{Error, Result, format, growth, platform, readings, status};
use serde::Serialize;

use super::{Session, drive::Which};
use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    #[command(flatten)]
    which: Which,
    /// Read the whole disk again
    #[arg(long)]
    full: bool,
    /// Leave the computer to whoever is using it: slower, at idle priority
    #[arg(long)]
    background: bool,
}

#[derive(Serialize)]
struct Answer {
    free_bytes: i64,
    free: String,
    seconds: u64,
    /// The whole disk was read, not just what changed.
    full: bool,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    platform::check_account()?;
    // Run from a terminal, macOS checks the terminal's access, not Ballast's:
    // every protected folder would read as empty and replace good sizes.
    if !platform::has_full_disk_access() {
        return Err(Error::other(
            "Ballast needs Full Disk Access here, or protected folders would be indexed as empty. Give it to the terminal or \
             agent that runs this in System Settings › Privacy & Security, or leave scanning to the Ballast app.",
        ));
    }
    if options.background {
        platform::run_in_background();
    }
    let session = Session::new()?;
    let start = Instant::now();
    let target = match options.which.disk()? {
        Some(disk) => {
            let volume = disk.mounted.ok_or_else(|| Error::other(format!("{} isn't connected.", disk.name)))?;
            IndexTarget::volume(volume, &session.preferences)
                .ok_or_else(|| Error::other("Ballast can't keep an index for this drive."))?
        }
        None => IndexTarget::startup(&session.preferences)?,
    };
    let report = |status| output.progress(&status);
    let job = Job { report: &report, ..Job::default() };
    let mut full = options.full;
    let result = if full { scan::full_scan(&target, &job) } else { scan::update(&target, &job) };
    let result = match result {
        // Without a change log a full scan is the only kind there is.
        Err(Error::NeedsFullScan(FullScanReason::NotJournaled | FullScanReason::NoIndex)) => {
            full = true;
            scan::full_scan(&target, &job)
        }
        // Nobody is waiting for a run in the background.
        Err(Error::NeedsFullScan(_)) if options.background => {
            full = true;
            scan::full_scan(&target, &job)
        }
        // Someone waiting for seconds shouldn't be left hanging for minutes.
        Err(Error::NeedsFullScan(reason)) => Err(Error::other(format!(
            "The whole disk has to be read again because {reason}. That can take minutes: run the same command with --full."
        ))),
        result => result,
    };
    output.end_progress();
    result?;
    let free = if target.is_startup() {
        let reader = refresh_status(&session)?;
        // For "what grew" and the free-space chart; the scan stands without.
        let _ = growth::record(&reader);
        let free = status::capacity().map_or(0, |c| c.free);
        let _ = readings::record(free, None);
        free
    } else {
        platform::capacity(&target.root).map_or(0, |c| c.free)
    };
    let answer = Answer { free_bytes: free, free: format::bytes(free), seconds: start.elapsed().as_secs(), full };
    output.show(&answer, |a| println!("Done in {}s. {} free.", a.seconds, a.free))
}

/// After the index changed: the figures other surfaces show.
pub fn refresh_status(session: &Session) -> Result<Reader> {
    let reader = Reader::startup()?;
    let list = session.suggestions(&reader, false)?;
    status::rebuild(&reader, &list)?;
    Ok(reader)
}
