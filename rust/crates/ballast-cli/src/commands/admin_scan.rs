use ballast_core::admin_scan;
use ballast_core::reader::Reader;
use ballast_core::scan::{IndexTarget, Job};
use ballast_core::{Result, format, platform};

use super::{Session, person, scan::refresh_status};
use crate::output::Output;

/// Asks for an administrator's password, so only for a person.
pub fn run(output: &Output) -> Result<()> {
    person::required()?;
    platform::check_account()?;
    let session = Session::new()?;
    let target = IndexTarget::startup(&session.preferences)?;
    let locked =
        |reader: Reader| Ok::<_, ballast_core::Error>((reader.locked(true)?.len(), reader.overview()?.root.total));
    let (count, before) = locked(Reader::of(&target)?)?;
    if count == 0 && !cfg!(windows) {
        println!("No folder is locked by permissions.");
        return Ok(());
    }
    let report = |status| output.progress(&status);
    let result = admin_scan::measure_locked(&target, true, &Job { report: &report, ..Job::default() });
    output.end_progress();
    let measured = result?;
    refresh_status(&session)?;
    let (left, after) = locked(Reader::of(&target)?)?;
    println!(
        "Measured {measured} locked folders as administrator: {} more found.",
        format::bytes((after - before).max(0))
    );
    if left > 0 {
        println!("{left} still can't be read.");
    }
    Ok(())
}
