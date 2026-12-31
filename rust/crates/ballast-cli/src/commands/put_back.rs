use ballast_core::history::{CleanupRecord, TrashLog, TrashMove};
use ballast_core::scan::{self, Job};
use ballast_core::{Error, Result, autoclean, dates, format, platform, trash, volumes};

use super::clean::trash_folders;
use super::history::{short, title};
use super::{Session, person, scan::refresh_status};

#[derive(clap::Args)]
pub struct Options {
    /// The cleanup's id, or its start, as `history` shows it; the last one if left out
    id: Option<String>,
}

/// The cleanup meant: `id` may be the start of one, but of only one.
fn find<'a>(records: &'a [CleanupRecord], id: Option<&str>) -> Result<&'a CleanupRecord> {
    let Some(id) = id else {
        let last = records.iter().rev().find(|r| r.can_put_back());
        return last.ok_or_else(|| Error::other("No cleanup is left in the Trash to put back."));
    };
    let id = id.to_uppercase();
    let found: Vec<_> = records.iter().filter(|r| !id.is_empty() && r.id.to_uppercase().starts_with(&id)).collect();
    match found[..] {
        [record] => Ok(record),
        [] => Err(Error::other(format!("There's no cleanup {id}. `ballast history` lists them."))),
        _ => Err(Error::other(format!("More than one cleanup starts with {id}. Type more of it."))),
    }
}

/// Any cleanup, a person's own too, so a person says so.
pub fn run(options: &Options) -> Result<()> {
    person::required()?;
    platform::check_account()?;
    let log = TrashLog::default();
    let records = log.load();
    let record = find(&records, options.id.as_deref())?;
    if !record.can_put_back() {
        return Err(Error::other("Nothing from that cleanup is in the Trash any more."));
    }
    println!(
        "{}  {}, {}: {}",
        short(record),
        dates::ago(record.unix_date()),
        format::bytes(record.bytes()),
        title(record)
    );
    if !person::agrees("Put it back where it was?")? {
        println!("Nothing was changed.");
        return Ok(());
    }
    let Some(_lock) = autoclean::run_lock()? else {
        return Err(Error::other("Ballast is cleaning in the background. Try again in a moment."));
    };
    // Read again: an auto-clean may have added to it meanwhile.
    let record = find(&log.load(), Some(&record.id))?.clone();
    let (restored, problems) = restore(&log, record)?;
    for item in restored {
        println!("put back  {}", item.from);
    }
    for problem in problems {
        println!("{problem}");
    }
    Ok(())
}

/// Puts one cleanup back, for a caller holding the run lock, and brings the log, index and figures up to date.
pub fn restore(log: &TrashLog, mut record: CleanupRecord) -> Result<(Vec<TrashMove>, Vec<String>)> {
    let (restored, problems) = record.put_back();
    log.mark_restored(&record.id, &restored)?;
    if !restored.is_empty() {
        let session = Session::new()?;
        // The items themselves, not the folders around them: those may hold
        // things this process can't read.
        let mut touched: Vec<String> = restored.iter().map(|m| m.from.clone()).collect();
        if platform::has_full_disk_access() {
            touched.push(trash::home());
            touched.extend(trash_folders(restored.iter()));
        }
        scan::remeasure(&touched, &volumes::holding(&touched), &session.preferences, &Job::default());
        // Without an index there are no figures to refresh.
        let _ = refresh_status(&session);
    }
    Ok((restored, problems))
}

#[cfg(test)]
mod tests {
    use ballast_core::history::Origin;

    use super::*;

    #[test]
    fn a_cleanup_is_found_by_the_start_of_its_id() {
        let mut records: Vec<CleanupRecord> = (0..3).map(|_| CleanupRecord::new(false, Origin::Person)).collect();
        for (record, id) in records.iter_mut().zip(["AB12", "AB34", "CD56"]) {
            record.id = id.into();
        }
        assert_eq!(find(&records, Some("cd")).unwrap().id, "CD56");
        assert_eq!(find(&records, Some("ab3")).unwrap().id, "AB34");
        for bad in ["ab", "x", ""] {
            assert!(find(&records, Some(bad)).is_err(), "{bad}");
        }
        assert!(find(&records, None).is_err(), "nothing in the Trash");
    }
}
