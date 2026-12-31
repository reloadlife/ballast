use ballast_core::history::{CleanupRecord, Origin, TrashLog};
use ballast_core::{Error, Result, autoclean, platform};
use serde::Serialize;

use super::person;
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
    // What a person reviewed is theirs to undo, and at a terminal it's what
    // they mean when it was the last. An agent only undoes agents' cleanups.
    let is_person = person::required().is_ok();
    let may_undo = |r: &CleanupRecord| r.agent || (is_person && r.origin() == Origin::Person);
    let record = log.load().into_iter().rev().find(|r| may_undo(r) && r.can_put_back());
    let Some(record) = record else {
        return Err(Error::other(if is_person {
            "No cleanup that can be undone is left in the Trash."
        } else {
            "No cleanup made from the command line or by an agent is left in the Trash."
        }));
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
