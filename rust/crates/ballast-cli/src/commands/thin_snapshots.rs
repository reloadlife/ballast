use ballast_core::{Result, readings, snapshots, status, system_data};

use super::person;

/// Older versions of files only these hold are gone for good after it.
pub fn run() -> Result<()> {
    snapshots::supported()?;
    person::required()?;
    let found = system_data::volumes().snapshots;
    if !found.iter().any(|s| system_data::is_time_machine(s)) {
        println!("Time Machine keeps no local snapshots right now.");
        return Ok(());
    }
    found.iter().for_each(|name| println!("{name}"));
    println!("Copies of your files Time Machine made between backups. Backups on your backup disk stay.");
    if !person::types("snapshots")? {
        println!("Nothing was changed.");
        return Ok(());
    }
    let done = snapshots::thin()?;
    println!("{}", done.message());
    if let Some(capacity) = status::capacity().filter(|_| done.freed > 0) {
        readings::record(capacity.free, Some(done.freed))?;
    }
    Ok(())
}
