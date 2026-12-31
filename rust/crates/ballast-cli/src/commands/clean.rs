use std::collections::HashMap;

use ballast_core::catalog::{Catalog, CleanAction};
use ballast_core::cleaner::{Cleaner, Outcome, PlanItem};
use ballast_core::history::{CleanupRecord, Origin, TrashLog};
use ballast_core::locks::FileLock;
use ballast_core::reader::Reader;
use ballast_core::safety::Level;
use ballast_core::scan::{self, Job};
use ballast_core::suggestions::{self, Suggestion};
use ballast_core::{Error, Result, format, paths, platform, readings, status, trash};
use serde::Serialize;

use super::{Session, absolute, person, scan::refresh_status};
use crate::output::{Output, size};

#[derive(clap::Args)]
pub struct Options {
    /// Paths as `list` shows them
    #[arg(required_unless_present = "safe", conflicts_with = "safe")]
    paths: Vec<String>,
    /// Everything on the list that's safe
    #[arg(long)]
    safe: bool,
    /// Do it, rather than show what would happen
    #[arg(long)]
    yes: bool,
    /// Ask about each item that needs a look, at a terminal
    #[arg(long, conflicts_with_all = ["safe", "yes"])]
    review: bool,
    /// Delete instead of moving to the Trash, which can't be undone
    #[arg(long, requires = "review")]
    permanently: bool,
}

#[derive(Debug, Serialize)]
struct Line {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

impl Line {
    fn new(path: &str, bytes: Option<i64>, note: Option<String>) -> Self {
        Self { path: path.to_owned(), bytes, size: bytes.map(format::bytes), note }
    }
}

#[derive(Serialize)]
struct Answer {
    preview: bool,
    bytes: i64,
    size: String,
    /// Moved to the Trash, or what would be.
    items: Vec<Line>,
    refused: Vec<Line>,
    next: &'static str,
}

/// Splits what was asked for into what may go and what may not, with the
/// reason. Nested items go with the one around them.
fn pick(asked: &[String], list: &[Suggestion], catalog: &Catalog) -> (Vec<PlanItem>, Vec<Line>) {
    let by_path: HashMap<&str, &Suggestion> = list.iter().rev().map(|s| (s.item.path.as_str(), s)).collect();
    let mut chosen: Vec<&Suggestion> = Vec::new();
    let mut refused = Vec::new();
    for path in asked {
        if chosen.iter().any(|s| s.item.path == *path) {
            continue;
        }
        match by_path.get(path.as_str()) {
            Some(s) if s.can_clean() => chosen.push(s),
            Some(s) => {
                let safety = &s.item.safety;
                let reason = if safety.level == Level::Safe {
                    format!("{}: can't be undone from here, so it's a person's decision.", s.item.action.summary())
                } else {
                    safety.reason.clone()
                };
                refused.push(Line::new(path, Some(s.item.bytes), Some(reason)));
            }
            None => refused.push(Line::new(
                path,
                None,
                Some("Not on Ballast's list. Only what `list` shows can be cleaned here.".into()),
            )),
        }
    }
    (suggestions::safe(chosen, catalog).into_iter().map(|s| s.item.clone()).collect(), refused)
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let session = Session::new()?;
    let list = session.suggestions(&Reader::startup()?, false)?;
    let asked: Vec<String> = if options.safe {
        list.iter().filter(|s| s.can_clean()).map(|s| s.item.path.clone()).collect()
    } else {
        options.paths.iter().map(|p| absolute(p)).collect::<Result<_>>()?
    };
    let (items, mut refused) = pick(&asked, &list, Catalog::current());
    if options.review {
        return review(&asked, &list, options.permanently, &session);
    }
    let (lines, next) = if options.yes {
        // Never beside an auto-clean, or another of these.
        let lock = FileLock::try_acquire(&paths::join(paths::support_dir(), "autoclean-run"))?;
        let Some(_lock) = lock else {
            return Err(Error::other("Ballast is already cleaning in the background. Try again in a moment."));
        };
        let outcomes = clean(&items, false, Origin::Agent, &session)?;
        refresh_status(&session)?;
        refused
            .extend(outcomes.iter().filter(|o| !o.succeeded()).map(|o| Line::new(&o.item.path, None, o.error.clone())));
        let done: Vec<Line> = outcomes
            .into_iter()
            .filter(Outcome::succeeded)
            .map(|o| Line::new(&o.item.path, Some(o.item.bytes), o.note))
            .collect();
        let next = if done.is_empty() {
            "Nothing was moved."
        } else {
            "The space comes back once the Trash is emptied; until then `undo` returns everything."
        };
        (done, next)
    } else {
        let lines = items.iter().map(|i| Line::new(&i.path, Some(i.bytes), None)).collect();
        (lines, "Nothing was changed. Run it again with --yes to do it.")
    };
    let bytes = lines.iter().filter_map(|l| l.bytes).sum();
    let answer = Answer { preview: !options.yes, bytes, size: format::bytes(bytes), items: lines, refused, next };
    output.show(&answer, |a| {
        for item in &a.items {
            println!(
                "{}  {}{}",
                size(item.bytes.unwrap_or(0)),
                item.path,
                item.note.as_ref().map_or(String::new(), |n| format!(" ({n})"))
            );
        }
        for item in &a.refused {
            println!("   refused  {}: {}", item.path, item.note.as_deref().unwrap_or(""));
        }
        println!("{} {} to the Trash. {}", if a.preview { "Would move" } else { "Moved" }, a.size, a.next);
    })
}

/// What was asked for, from the list: what needs a look, a tool's own
/// command, the Trash itself.
fn review(asked: &[String], list: &[Suggestion], permanently: bool, session: &Session) -> Result<()> {
    person::required()?;
    let mut items: Vec<PlanItem> = Vec::new();
    for path in asked {
        match list.iter().find(|s| s.item.path == *path) {
            Some(suggestion) => items.push(suggestion.item.clone()),
            None => println!("Not on Ballast's list: {path}"),
        }
    }
    decide(items, permanently, session)
}

/// A person at a terminal decides about each item. What's blocked or in use
/// still can't go, and everything is checked again right before it does.
pub(super) fn decide(candidates: Vec<PlanItem>, permanently: bool, session: &Session) -> Result<()> {
    person::required()?;
    let mut items: Vec<PlanItem> = Vec::new();
    for mut item in candidates {
        println!("\n{}  {}\n{}\n{}", format::bytes(item.bytes), item.path, item.safety.reason, item.action.summary());
        if item.safety.stops() || items.iter().any(|i| i.path == item.path) {
            continue;
        }
        if let CleanAction::Uninstall { data, .. } = &item.action {
            data.iter().for_each(|path| println!("  with {path}"));
        }
        let forever = item.action.is_always_permanent() || (permanently && !item.action.is_always_trashed());
        let question = if forever { "This can't be undone. Do it?" } else { "Move it to the Trash?" };
        if person::agrees(question)? {
            item.included = true;
            items.push(item);
        }
    }
    if items.is_empty() {
        println!("Nothing was changed.");
        return Ok(());
    }
    let Some(_lock) = FileLock::try_acquire(&paths::join(paths::support_dir(), "autoclean-run"))? else {
        return Err(Error::other("Ballast is already cleaning in the background. Try again in a moment."));
    };
    let before = status::capacity().map(|c| c.free);
    for outcome in clean(&items, permanently, Origin::Person, session)? {
        let result = outcome.error.as_deref().or(outcome.note.as_deref()).unwrap_or("done");
        println!("{}: {result}", outcome.item.path);
    }
    refresh_status(session)?;
    if let (Some(before), Some(after)) = (before, status::capacity().map(|c| c.free)) {
        let freed = (after - before).max(0);
        readings::record(after, Some(freed))?;
        println!("{} freed. {} free now.", format::bytes(freed), format::bytes(after));
    }
    Ok(())
}

fn clean(items: &[PlanItem], permanently: bool, origin: Origin, session: &Session) -> Result<Vec<Outcome>> {
    let mut cleaner = Cleaner::current(&session.preferences);
    cleaner.permanently = permanently;
    let cancel = cleaner.cancel.clone();
    let log = TrashLog::default();
    let mut record = CleanupRecord::new(permanently, origin);
    let mut problem = None;
    let outcomes = cleaner.clean(items, |item, outcome| {
        // Logged after every item, so a run stopped halfway can be undone.
        if outcome.is_some_and(|o| record.add(o))
            && let Err(error) = log.save(&record)
        {
            problem = Some(format!(
                "{} was moved to the Trash, but that couldn't be logged ({error}), so undo won't know about it. Stopped there; put it back from the Trash if you need it.",
                item.path
            ));
            cancel.set();
        }
    });
    // What macOS hid in a partly emptied folder would be indexed as gone.
    let full = platform::has_full_disk_access();
    let mut touched: Vec<String> = outcomes
        .iter()
        .filter(|o| (o.succeeded() || !o.moves.is_empty()) && (full || o.note.is_none()))
        .map(|o| o.item.path.clone())
        .collect();
    // An app's data was in other folders.
    let with_apps = outcomes.iter().filter(|o| o.item.action.is_always_trashed());
    touched.extend(with_apps.flat_map(|o| &o.moves).map(|m| m.from.clone()));
    if full && !touched.is_empty() {
        touched.push(trash::home());
    }
    // The index catches up later when this fails; the cleanup still stands.
    scan::remeasure(&touched, &[], &session.preferences, &Job::default());
    problem.map_or(Ok(outcomes), |p| Err(Error::other(p)))
}

#[cfg(test)]
mod tests {
    use ballast_core::catalog::{Category, Found, Target};
    use ballast_core::reclaim::Reclaim;
    use ballast_core::safety::Safety;
    use ballast_core::system::System;

    use super::*;

    fn suggestion(path: &str, category: Category, action: CleanAction, safety: Safety) -> Suggestion {
        let target = Target::new(path, path, category, Some(action.clone()));
        let item = PlanItem {
            name: path.into(),
            path: path.into(),
            bytes: 1000,
            reclaim: Reclaim::unmeasured(1000, &action),
            action,
            is_directory: true,
            safety,
            included: false,
        };
        Suggestion { found: Found::new(target, 1000), item }
    }

    #[test]
    fn only_what_is_listed_and_safe_is_picked() {
        use CleanAction::{EmptyTrash, Remove};
        let safe = || Safety::safe("Build output");
        let list = [
            suggestion("/p/a/node_modules", Category::Artifacts, Remove, safe()),
            suggestion("/p/a/node_modules/x/dist", Category::Artifacts, Remove, safe()),
            suggestion("/p/old", Category::Stale, Remove, safe()),
            suggestion("/p/check", Category::Artifacts, Remove, Safety::caution("Look first")),
            suggestion("/p/open", Category::Caches, Remove, Safety::blocked("Protected")),
            suggestion("/p/npm", Category::Caches, CleanAction::Command("npm cache clean --force".into()), safe()),
            suggestion("/p/.Trash", Category::Caches, EmptyTrash, safe()),
        ];
        let mut asked: Vec<String> = list.iter().map(|s| s.item.path.clone()).collect();
        asked.extend(["/p", "/p/a", "/p/a/node_modules"].map(String::from));
        let (items, refused) = pick(&asked, &list, &Catalog::new(System::Mac, "/Users/me"));
        assert_eq!(items.iter().map(|i| i.path.as_str()).collect::<Vec<_>>(), ["/p/a/node_modules"]);
        let paths: Vec<&str> = refused.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, ["/p/old", "/p/check", "/p/open", "/p/npm", "/p/.Trash", "/p", "/p/a"]);
        assert_eq!(refused[1].note.as_deref(), Some("Look first"));
    }
}
