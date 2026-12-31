use ballast_core::history::TrashLog;
use ballast_core::{Error, Result, autoclean, platform};
use serde::Serialize;

use super::put_back::restore;
use crate::output::Output;

#[derive(Serialize)]
struct Answer {
    restored: Vec<String>,
    problems: Vec<String>,
}

pub fn run(output: &Output) -> Result<()> {
    platform::check_account()?;
    // Never while something is being cleaned and logged.
    let Some(_lock) = autoclean::run_lock()? else {
        return Err(Error::other("Ballast is cleaning right now. Try again in a moment."));
    };
    let log = TrashLog::default();
    // Only what was cleaned here: a person's own cleanups are theirs to undo.
    let record = log.load().into_iter().rev().find(|r| r.agent && r.can_put_back());
    let Some(record) = record else {
        return Err(Error::other("No cleanup made from the command line or by an agent is left in the Trash."));
    };
    let (restored, problems) = restore(&log, record)?;
    let restored = restored.into_iter().map(|m| m.from).collect();
    output.show(&Answer { restored, problems }, |a| {
        for path in &a.restored {
            println!("put back  {path}");
        }
        for problem in &a.problems {
            println!("{problem}");
        }
    })
}
