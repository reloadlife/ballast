use ballast_core::history::TrashLog;
use ballast_core::locks::FileLock;
use ballast_core::scan::{self, Job};
use ballast_core::{Error, Result, paths, platform, trash};
use serde::Serialize;

use super::{Session, scan::refresh_status};
use crate::output::Output;

#[derive(Serialize)]
struct Answer {
    restored: Vec<String>,
    problems: Vec<String>,
}

pub fn run(output: &Output) -> Result<()> {
    platform::check_account()?;
    // Never while something is being cleaned and logged.
    let Some(_lock) = FileLock::try_acquire(&paths::join(paths::support_dir(), "autoclean-run"))? else {
        return Err(Error::other("Ballast is cleaning right now. Try again in a moment."));
    };
    let log = TrashLog::default();
    // Only what was cleaned here: a person's own cleanups are theirs to undo.
    let record = log.load().into_iter().rev().find(|r| r.agent && r.can_put_back());
    let Some(mut record) = record else {
        return Err(Error::other("No cleanup made from the command line or by an agent is left in the Trash."));
    };
    let (restored, problems) = record.put_back();
    log.mark_restored(&record.id, &restored)?;
    let restored: Vec<String> = restored.into_iter().map(|m| m.from).collect();
    if !restored.is_empty() {
        let session = Session::new()?;
        // The items themselves, not the folders around them: those may hold
        // things this process can't read.
        let mut touched = restored.clone();
        if platform::has_full_disk_access() {
            touched.push(trash::home());
        }
        scan::remeasure(&touched, &[], &session.preferences, &Job::default());
        // Without an index there are no figures to refresh.
        let _ = refresh_status(&session);
    }
    output.show(&Answer { restored, problems }, |a| {
        for path in &a.restored {
            println!("put back  {path}");
        }
        for problem in &a.problems {
            println!("{problem}");
        }
    })
}
