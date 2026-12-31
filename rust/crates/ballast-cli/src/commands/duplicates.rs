use ballast_core::catalog::{Catalog, CleanAction};
use ballast_core::cleaner::{Cleaner, PlanItem};
use ballast_core::duplicates::{self, Choice, Group, Progress, Report, Stage};
use ballast_core::files::LARGE_FILE_THRESHOLD;
use ballast_core::history::TrashLog;
use ballast_core::locks::FileLock;
use ballast_core::reader::Reader;
use ballast_core::safety::Level;
use ballast_core::scan::{self, ScanStatus};
use ballast_core::sync::{CancelFlag, Throttle};
use ballast_core::{Error, Result, format, paths, platform};
use serde::Serialize;

use super::{Session, large, person, scan::refresh_status};
use crate::output::{Output, date};

#[derive(clap::Args)]
pub struct Options {
    /// Only compare files of at least this many megabytes
    #[arg(long, value_name = "MB", default_value_t = 0)]
    min: u32,
    /// How many sets of copies to show
    #[arg(long, value_name = "N", default_value_t = 20)]
    limit: usize,
    /// Ask which copies to move to the Trash, at a terminal
    #[arg(long)]
    review: bool,
    /// Leave the computer to whoever is using it: slower, at idle priority
    #[arg(long)]
    background: bool,
}

#[derive(Serialize)]
struct Answer {
    /// Large files looked at.
    checked: usize,
    found: usize,
    /// With one copy of each kept.
    frees_bytes: i64,
    frees: String,
    sets: Vec<Set>,
    /// What was left out, and why.
    notes: Vec<String>,
}

#[derive(Serialize)]
struct Set {
    /// Of each copy.
    bytes: i64,
    size: String,
    sha256: String,
    frees_bytes: i64,
    frees: String,
    copies: Vec<Line>,
}

#[derive(Serialize)]
struct Line {
    path: String,
    /// The one to keep unless a person picks another. None is when all of
    /// them are where a cleanup may take them.
    keep: bool,
    /// What removing this one gives back once the others are gone.
    frees_bytes: i64,
    verdict: &'static str,
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_changed: Option<String>,
}

impl Set {
    fn new(group: &Group, session: &Session) -> Self {
        let kept = group.suggested_keep();
        let freed = kept.map(|kept| group.freed(kept)).unwrap_or_default();
        let total = group.suggested_saving();
        let copies = group.copies.iter().map(|copy| {
            let safety = session.rules.assess(&copy.path, false);
            Line {
                path: copy.path.clone(),
                keep: kept == Some(copy.path.as_str()),
                frees_bytes: freed.get(copy.path.as_str()).copied().unwrap_or(0),
                verdict: safety.level.word(),
                reason: safety.reason,
                last_changed: date(copy.modified),
            }
        });
        Self {
            bytes: group.size,
            size: format::bytes(group.size),
            sha256: group.hash.clone(),
            frees_bytes: total,
            frees: format::bytes(total),
            copies: copies.collect(),
        }
    }
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if options.review {
        person::required()?;
    }
    if options.background {
        platform::run_in_background();
    }
    let session = Session::new()?;
    let report = find(options, &session, output)?;
    if options.review {
        return review(&report, options.limit, &session);
    }
    let answer = Answer {
        checked: report.checked,
        found: report.groups.len(),
        frees_bytes: report.reclaimable(),
        frees: format::bytes(report.reclaimable()),
        sets: report.groups.iter().take(options.limit).map(|g| Set::new(g, &session)).collect(),
        notes: report.notes(),
    };
    output.show(&answer, |a| {
        for set in &a.sets {
            println!("{} copies of {}, {} to gain", set.copies.len(), set.size, set.frees);
            for copy in &set.copies {
                println!("    {}  {}", if copy.keep { "keep" } else { "    " }, copy.path);
            }
            if !set.copies.iter().any(|c| c.keep) {
                println!("    All of these are where a cleanup may take them, so none is suggested.");
            }
        }
        println!(
            "{} of {} sets shown, {} to gain in all, among {} files of {} or more.",
            a.sets.len(),
            a.found,
            a.frees,
            a.checked,
            format::bytes((i64::from(options.min) * 1_000_000).max(LARGE_FILE_THRESHOLD))
        );
        a.notes.iter().for_each(|note| println!("{note}"));
        if a.found > 0 {
            println!("`ballast duplicates --review` asks a person which to remove.");
        }
    })
}

fn find(options: &Options, session: &Session, output: &Output) -> Result<Report> {
    let reader = Reader::startup()?;
    let mut files = reader.large_files(usize::MAX)?.ok_or_else(large::not_listed)?;
    files.retain(|f| f.row.file.bytes >= i64::from(options.min) * 1_000_000);
    let throttle = Throttle::default();
    let show = |progress: Progress| {
        if !throttle.ready() {
            return;
        }
        let title = match progress.stage {
            Stage::Comparing => format!("Comparing {} of {} files", progress.files, progress.total_files),
            Stage::Reading => {
                format!("Reading {} of {}", format::bytes(progress.bytes), format::bytes(progress.total_bytes))
            }
        };
        output.progress(&ScanStatus { title, walk: None });
    };
    // What can't be cleaned isn't worth reading.
    let is_protected = |path: &str| session.rules.assess(path, false).level == Level::Blocked;
    let list = session.suggestions(&reader, false)?;
    let may_be_cleaned = duplicates::cleaned_places(&session.rules, Catalog::current(), &list);
    let report = duplicates::find(&files, is_protected, may_be_cleaned, paths::home(), &CancelFlag::new(), show);
    output.end_progress();
    report
}

fn where_it_is(copy: &duplicates::Copy) -> &'static str {
    match copy {
        _ if copy.is_in_trash() => " (in the Trash)",
        _ if copy.may_be_cleaned => " (where a cleanup may take it)",
        _ => "",
    }
}

/// A person picks the copy to keep in each set, then says yes to each of the
/// others. All of it goes to the Trash.
fn review(report: &Report, limit: usize, session: &Session) -> Result<()> {
    platform::check_account()?;
    let mut chosen: Vec<Choice> = Vec::new();
    for group in report.groups.iter().take(limit) {
        println!("\n{} copies of {}:", group.copies.len(), format::bytes(group.size));
        for (i, copy) in group.copies.iter().enumerate() {
            println!("  {}  {}{}", i + 1, copy.path, where_it_is(copy));
        }
        let Some(number) = person::number("Keep which one, to remove others?", group.copies.len())? else { continue };
        let keep = &group.copies[number - 1];
        if keep.is_in_trash() {
            println!("That one is in the Trash, and would go with it. Put it back first, or keep another.");
            continue;
        }
        if keep.may_be_cleaned && group.suggested_keep().is_some() {
            println!("A cleanup may take that one, and it would be the last. Keep another.");
            continue;
        }
        let freed = group.freed(&keep.path);
        let mut items = Vec::new();
        for copy in group.copies.iter().filter(|c| c.path != keep.path && !c.is_in_trash()) {
            let bytes = freed[copy.path.as_str()];
            let mut item =
                PlanItem::assess(paths::name(&copy.path), &copy.path, bytes, CleanAction::Remove, &session.rules);
            println!("{}\n{} Gives back {}.", item.path, item.safety.reason, format::bytes(bytes));
            if !item.safety.stops() && person::agrees("Move it to the Trash?")? {
                item.included = true;
                items.push(item);
            }
        }
        if !items.is_empty() {
            chosen.push(Choice { group, kept: &keep.path, remove: items });
        }
    }
    if chosen.is_empty() {
        println!("Nothing was changed.");
        return Ok(());
    }
    let Some(_lock) = FileLock::try_acquire(&paths::join(paths::support_dir(), "autoclean-run"))? else {
        return Err(Error::other("Ballast is already cleaning in the background. Try again in a moment."));
    };
    let cleaner = Cleaner::current(&session.preferences);
    let (outcomes, problem) = duplicates::remove(&chosen, cleaner, &TrashLog::default(), |_, _| {});
    scan::after_cleanup(&outcomes, &session.preferences);
    for outcome in &outcomes {
        println!("{}: {}", outcome.item.path, outcome.error.as_deref().unwrap_or("in the Trash"));
    }
    refresh_status(session)?;
    if let Some(problem) = problem {
        return Err(Error::other(problem));
    }
    println!("The space comes back once the Trash is emptied.");
    Ok(())
}
