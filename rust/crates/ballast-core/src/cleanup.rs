//! One cleanup from start to finish, the same for the app and the command
//! line: nothing beside another run, every item logged as soon as it's done,
//! and what changed measured again.

use crate::cleaner::{Cleaner, Outcome, PlanItem};
use crate::history::{CleanupRecord, Origin, TrashLog};
use crate::locks::FileLock;
use crate::preferences::Preferences;
use crate::scan::{self, Job};
use crate::sync::CancelFlag;
use crate::volumes::MountedVolume;
use crate::{Error, Result, paths, platform, trash};

pub struct Cleanup<'a> {
    pub permanently: bool,
    pub origin: Origin,
    pub preferences: &'a Preferences,
    /// Drives whose indexes are kept current too.
    pub volumes: &'a [MountedVolume],
    pub cancel: CancelFlag,
}

pub struct Report {
    pub outcomes: Vec<Outcome>,
    pub record: CleanupRecord,
    /// Why it stopped early: something went, but couldn't be logged.
    pub problem: Option<String>,
}

impl<'a> Cleanup<'a> {
    pub fn new(origin: Origin, preferences: &'a Preferences) -> Self {
        Self { permanently: false, origin, preferences, volumes: &[], cancel: CancelFlag::new() }
    }

    /// Cleans what's ready in `items`. `each` is called like `Cleaner::clean`'s.
    pub fn run(&self, items: &[PlanItem], each: impl FnMut(&PlanItem, Option<&Outcome>)) -> Result<Report> {
        let Some(_lock) = FileLock::try_acquire(&paths::join(paths::support_dir(), "autoclean-run"))? else {
            return Err(Error::other("Ballast is already cleaning in the background. Try again in a moment."));
        };
        let mut cleaner = Cleaner::current(self.preferences);
        cleaner.permanently = self.permanently;
        cleaner.cancel = self.cancel.clone();
        let report = logged(&mut cleaner, items, self.origin, &TrashLog::default(), each);
        // The index catches up later when this fails; the cleanup still stands.
        scan::remeasure(&touched(&report.outcomes), self.volumes, self.preferences, &Job::default());
        Ok(report)
    }
}

/// Logged after every item, so a run stopped halfway can be undone. What
/// can't be logged couldn't be undone from here: it stops there.
fn logged(
    cleaner: &mut Cleaner,
    items: &[PlanItem],
    origin: Origin,
    log: &TrashLog,
    mut each: impl FnMut(&PlanItem, Option<&Outcome>),
) -> Report {
    let cancel = cleaner.cancel.clone();
    let mut record = CleanupRecord::new(cleaner.permanently, origin);
    let mut problem = None;
    let outcomes = cleaner.clean(items, |item, outcome| {
        if outcome.is_some_and(|o| record.add(o))
            && let Err(error) = log.save(&record)
        {
            let what = if outcome.is_some_and(|o| o.moves.is_empty()) { "cleaned" } else { "moved to the Trash" };
            problem = Some(format!(
                "{} was {what}, but that couldn't be logged ({error}), so Ballast can't put it back. Stopped there; put it back from the Trash if you need it.",
                item.path
            ));
            cancel.set();
        }
        each(item, outcome);
    });
    Report { outcomes, record, problem }
}

/// What to measure again: what went, and the Trash it went to.
fn touched(outcomes: &[Outcome]) -> Vec<String> {
    // What macOS hid in a partly emptied folder would be indexed as gone.
    let full = platform::has_full_disk_access();
    let mut touched: Vec<String> = outcomes
        .iter()
        .filter(|o| (o.succeeded() || !o.moves.is_empty()) && (full || o.note.is_none()))
        .map(|o| o.item.path.clone())
        .collect();
    if full && !touched.is_empty() {
        touched.push(trash::home());
    }
    touched
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Inventory;
    use crate::catalog::CleanAction;
    use crate::reclaim::Reclaim;
    use crate::safety::{Rules, Safety};
    use crate::system::System;

    #[test]
    fn what_cannot_be_logged_is_the_last_thing_cleaned() {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
        let items: Vec<PlanItem> = ["a", "b"]
            .map(|name| {
                let path = paths::join(&root, &format!("work/cache/{name}"));
                std::fs::create_dir_all(paths::native(&path)).unwrap();
                std::fs::write(paths::native(&paths::join(&path, "x")), "x").unwrap();
                PlanItem {
                    name: name.into(),
                    path,
                    bytes: 1,
                    action: CleanAction::Contents,
                    is_directory: true,
                    safety: Safety::safe("cache"),
                    included: true,
                    reclaim: Reclaim::exactly(1),
                }
            })
            .into();
        let cleaner = || {
            let mut cleaner = Cleaner::new(Rules::new(System::CURRENT, &root, Inventory::default(), &[]));
            cleaner.permanently = true;
            cleaner.staging = paths::join(&root, "staging");
            cleaner
        };
        // A folder where the log should be: every save fails.
        let bad = paths::join(&root, "log.json");
        std::fs::create_dir_all(paths::native(&paths::join(&bad, "in the way"))).unwrap();
        let stopped = logged(&mut cleaner(), &items, Origin::Person, &TrashLog::at(&bad), |_, _| {});
        assert!(stopped.problem.unwrap().contains("couldn't be logged"));
        assert_eq!(stopped.outcomes.len(), 1);
        assert!(paths::exists(&paths::join(&items[1].path, "x")));

        let log = TrashLog::at(&paths::join(&root, "good.json"));
        let mut seen = Vec::new();
        let report = logged(&mut cleaner(), &items, Origin::Person, &log, |_, outcome| {
            if outcome.is_some() {
                seen.push(log.load()[0].items.len());
            }
        });
        assert_eq!((report.problem, report.outcomes.len()), (None, 2));
        assert_eq!(seen, [1, 2], "each item is in the log before the next one starts");
        assert_eq!(touched(&report.outcomes)[..2], [items[0].path.clone(), items[1].path.clone()]);
    }
}
