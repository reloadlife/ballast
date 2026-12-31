use ballast_core::artifacts::ArtifactKind;
use ballast_core::autoclean::{self, Allowed, DAY_CHOICES, Rule, Run, Settings};
use ballast_core::reader::Reader;
use ballast_core::safety::Level;
use ballast_core::scan::Job;
use ballast_core::schedule::{self, Task};
use ballast_core::sync::unix_now;
use ballast_core::{Error, Result, dates, format, notify, paths, platform};
use serde::Serialize;

use super::{Session, person, scan::refresh_status, settings::mention_open_app};
use crate::output::{Output, date, size};

/// Without a subcommand: the rules, what's due and the last run.
#[derive(clap::Args)]
pub struct Options {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Clean what the rules say is due
    Run {
        /// Only say what would be cleaned
        #[arg(long)]
        dry_run: bool,
        /// Started by the system's scheduler
        #[arg(long, hide = true)]
        scheduled: bool,
    },
    /// Show the rules, or change some, at a terminal
    Rules(Change),
    /// Run every day around 12:30, even when nobody is here
    On,
    /// Stop running every day
    Off,
}

#[derive(clap::Args)]
struct Change {
    /// Kinds of build folders as the list names them, such as nodeModules
    kinds: Vec<String>,
    /// Clean these
    #[arg(long, requires = "kinds")]
    on: bool,
    /// Leave these alone
    #[arg(long, requires = "kinds", conflicts_with = "on")]
    off: bool,
    /// Once the project hasn't changed for this many days: 1, 3, 7, 14, 30 or 90
    #[arg(long, requires = "kinds")]
    days: Option<i64>,
    /// Delete them instead of moving them to the Trash, which can't be undone
    #[arg(long, requires = "kinds")]
    permanently: bool,
    /// Move them to the Trash
    #[arg(long, requires = "kinds", conflicts_with = "permanently")]
    to_trash: bool,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    match &options.action {
        None => show(output),
        Some(Action::Run { dry_run, scheduled }) => clean(*dry_run, *scheduled, output),
        Some(Action::Rules(change)) if change.kinds.is_empty() => show(output),
        Some(Action::Rules(change)) => change_rules(change),
        Some(Action::On) => schedule_daily(true),
        Some(Action::Off) => schedule_daily(false),
    }
}

// MARK: Running

#[derive(Serialize)]
struct Line {
    path: String,
    kind: &'static str,
    bytes: i64,
    size: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct Answer {
    dry_run: bool,
    folders: usize,
    bytes: i64,
    size: String,
    freed_bytes: i64,
    freed: String,
    /// Due by age, but protected, in use or not safe.
    not_eligible: usize,
    items: Vec<Line>,
}

impl Answer {
    fn new(run: &Run) -> Self {
        let line = |e: &autoclean::Entry| Line {
            path: e.path.clone(),
            kind: e.kind.key(),
            bytes: e.bytes,
            size: format::bytes(e.bytes),
            error: e.error.clone(),
        };
        let bytes = run.cleaned_bytes();
        Self {
            dry_run: run.dry_run,
            folders: run.cleaned().count(),
            bytes,
            size: format::bytes(bytes),
            freed_bytes: run.freed,
            freed: format::bytes(run.freed),
            not_eligible: run.skipped,
            items: run.entries.iter().map(line).collect(),
        }
    }
}

fn clean(dry_run: bool, scheduled: bool, output: &Output) -> Result<()> {
    platform::check_account()?;
    if scheduled {
        platform::run_in_background();
    }
    let session = Session::new()?;
    let settings = Settings::load()?;
    if !dry_run {
        if !settings.any_enabled() {
            return Err(Error::other("No auto-clean rules are on. Turn one on with `ballast auto-clean rules`."));
        }
        // The rules may delete for good: only at the time and by the rules a
        // person set, or with one here to say yes.
        if !scheduled {
            person::required()?;
        } else if !settings.background {
            return Err(Error::other("Auto-clean isn't turned on. A person can do that: `ballast auto-clean on`."));
        } else if !paths::uses_account_settings() {
            // Anyone can write rules somewhere else and point this at them.
            return Err(Error::other(
                "These aren't your account's own auto-clean rules, so they don't run without a person: `ballast auto-clean run`.",
            ));
        }
    }
    let attended = !dry_run && !scheduled;
    let report = |status| output.progress(&status);
    let job = Job { report: &report, ..Job::default() };
    let go = |allowed| {
        let run = autoclean::run(allowed, &session.preferences, &job);
        output.end_progress();
        run
    };
    let mut run = go(if dry_run || attended { Allowed::Look } else { Allowed::Rules })?;
    if attended {
        if run.cleaned().next().is_none() {
            println!("Nothing is due under the rules that are on.");
            return Ok(());
        }
        if !output.json {
            show_run(&run, false, output)?;
        }
        if !agrees_to(&run)? {
            println!("Nothing was changed.");
            return Ok(());
        }
        run = go(Allowed::Agreed(&run))?;
    }
    if !dry_run {
        refresh_status(&session)?;
    }
    show_run(&run, scheduled, output)?;
    if scheduled && !dry_run && run.cleaned().next().is_some() {
        let count = run.cleaned().count();
        let title = format!("Ballast cleaned {count} build folder{}", if count == 1 { "" } else { "s" });
        let body = match run.freed {
            0 => "Moved to the Trash.".into(),
            freed => format!("{} freed.", format::bytes(freed)),
        };
        if let Err(error) = notify::post(&title, &body) {
            eprintln!("{error}");
        }
    }
    Ok(())
}

fn agrees_to(run: &Run) -> Result<bool> {
    let forever = run.cleaned().filter(|e| e.permanent).count();
    if forever == 0 {
        return person::agrees(&format!("Move {} to the Trash?", folders(run.cleaned().count())));
    }
    println!("By your rules {} would be deleted, not moved to the Trash.", folders(forever));
    person::types("delete")
}

fn folders(count: usize) -> String {
    format!("{count} folder{}", if count == 1 { "" } else { "s" })
}

fn days(count: i64) -> String {
    format!("{count} day{}", if count == 1 { "" } else { "s" })
}

fn show_run(run: &Run, dated: bool, output: &Output) -> Result<()> {
    output.show(&Answer::new(run), |a| {
        let stamp = if dated { format!("{} auto-clean", dates::to_iso(run.date)) } else { "Auto-clean".into() };
        let dry = if a.dry_run { " (dry run)" } else { "" };
        println!("{stamp}{dry}: {}, {}; {} not eligible", folders(a.folders), a.size, a.not_eligible);
        for entry in &run.entries {
            let (mark, error) = match &entry.error {
                None => ("✓", String::new()),
                Some(error) => ("–", format!(" ({error})")),
            };
            println!("  {mark} {}: {}{error}", entry.kind.title(), entry.path);
        }
    })
}

// MARK: Rules

#[derive(Serialize)]
struct RuleRow {
    kind: &'static str,
    title: &'static str,
    on: bool,
    days: i64,
    permanently: bool,
    found: usize,
    found_bytes: i64,
    due: usize,
    due_bytes: i64,
}

#[derive(Serialize)]
struct Overview {
    /// The person wants it to run every day.
    daily: bool,
    /// The system's scheduler has it.
    scheduled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_run: Option<String>,
    last_run_bytes: i64,
    due: usize,
    due_bytes: i64,
    rules: Vec<RuleRow>,
}

/// Every rule with what it would act on: kinds found here first, biggest
/// first.
fn rows(settings: &Settings, session: &Session, reader: Option<&Reader>) -> Result<Vec<RuleRow>> {
    let artifacts = reader.map_or(Ok(&[][..]), Reader::artifacts)?;
    let due: Vec<_> = autoclean::due(artifacts, settings, unix_now())
        .into_iter()
        .filter(|(a, _)| session.rules.assess(&a.path, true).level == Level::Safe)
        .collect();
    let row = |rule: &Rule| {
        let found = || artifacts.iter().filter(|a| a.kind == rule.kind);
        let due = || due.iter().filter(|(a, _)| a.kind == rule.kind);
        RuleRow {
            kind: rule.kind.key(),
            title: rule.kind.title(),
            on: rule.enabled,
            days: rule.days,
            permanently: rule.permanent,
            found: found().count(),
            found_bytes: found().map(|a| a.bytes).sum(),
            due: due().count(),
            due_bytes: due().map(|(a, _)| a.bytes).sum(),
        }
    };
    let mut rows: Vec<RuleRow> = settings.rules.iter().map(row).collect();
    rows.sort_by(|a, b| b.found_bytes.cmp(&a.found_bytes).then(a.title.cmp(b.title)));
    Ok(rows)
}

fn show(output: &Output) -> Result<()> {
    let session = Session::new()?;
    let settings = Settings::load()?;
    // Without an index the rules can still be shown.
    let reader = Reader::startup().ok();
    let rules = rows(&settings, &session, reader.as_ref())?;
    let last = Run::last();
    let answer = Overview {
        daily: settings.background,
        scheduled: schedule::is_installed(Task::AutoClean),
        last_run: last.as_ref().and_then(|r| date(r.date)),
        last_run_bytes: last.as_ref().map_or(0, Run::cleaned_bytes),
        due: rules.iter().map(|r| r.due).sum(),
        due_bytes: rules.iter().map(|r| r.due_bytes).sum(),
        rules,
    };
    output.show(&answer, |a| {
        println!(
            "Every day in the background: {}",
            match (a.daily, a.scheduled) {
                (true, true) => "on, around 12:30",
                (true, false) => "on, but not scheduled. Run `ballast auto-clean on` again.",
                (false, _) => "off",
            }
        );
        let due =
            if a.due == 0 { "nothing".into() } else { format!("{}, {}", folders(a.due), format::bytes(a.due_bytes)) };
        println!("Due, by the last scan: {due}");
        match &last {
            Some(run) => println!(
                "Last run: {}, {}, {}",
                dates::ago(run.date),
                folders(run.cleaned().count()),
                format::bytes(run.cleaned_bytes())
            ),
            None => println!("Last run: never"),
        }
        println!();
        for r in &a.rules {
            let state = match (r.on, r.permanently) {
                (false, _) => "off".into(),
                (true, false) => format!("to the Trash after {}", days(r.days)),
                (true, true) => format!("deleted after {}", days(r.days)),
            };
            let found = if r.found == 0 { "none here".into() } else { folders(r.found) };
            println!("{}  {:<16} {} ({found}): {state}", size(r.found_bytes), r.kind, r.title);
        }
    })
}

/// "nodeModules", however it's typed: "node-modules" too.
fn kind(name: &str) -> Result<ArtifactKind> {
    let plain = |s: &str| s.replace(['-', '_'], "").to_lowercase();
    let found = ArtifactKind::ALL.iter().copied().find(|k| plain(k.key()) == plain(name));
    found.ok_or_else(|| Error::other(format!("There's no rule for {name}. `ballast auto-clean rules` lists them.")))
}

fn change_rules(change: &Change) -> Result<()> {
    person::required()?;
    platform::check_account()?;
    let kinds = change.kinds.iter().map(|k| kind(k)).collect::<Result<Vec<_>>>()?;
    if let Some(days) = change.days.filter(|d| !DAY_CHOICES.contains(d)) {
        return Err(Error::other(format!("{days} days isn't a choice: it's 1, 3, 7, 14, 30 or 90.")));
    }
    if change.permanently {
        println!("These folders would be deleted with nobody watching.");
        for kind in &kinds {
            if !person::types(kind.key())? {
                println!("Nothing was changed.");
                return Ok(());
            }
        }
    }
    let settings = Settings::change(|settings| {
        for kind in &kinds {
            let rule = settings.rule_mut(*kind);
            rule.enabled = (rule.enabled || change.on) && !change.off;
            rule.days = change.days.unwrap_or(rule.days);
            rule.permanent = (rule.permanent || change.permanently) && !change.to_trash;
        }
    })?;
    // The last rule turned off takes the daily run with it.
    schedule::sync(&settings, &Session::new()?.preferences, &[Task::AutoClean])?;
    for kind in kinds {
        let rule = settings.rule(kind);
        let how = if rule.permanent { "deleted" } else { "moved to the Trash" };
        if rule.enabled {
            println!("{}: {how} once the project hasn't changed for {}.", kind.title(), days(rule.days));
        } else {
            println!("{}: off.", kind.title());
        }
    }
    if settings.any_enabled() && !settings.background {
        println!("`ballast auto-clean run` cleans what's due now; `ballast auto-clean on` does it every day.");
    }
    mention_open_app();
    Ok(())
}

fn schedule_daily(on: bool) -> Result<()> {
    person::required()?;
    platform::check_account()?;
    if on && !Settings::load()?.any_enabled() {
        return Err(Error::other(
            "Turn on a rule first, such as `ballast auto-clean rules nodeModules --on --days 30`.",
        ));
    }
    let settings = Settings::change(|s| s.background = on)?;
    schedule::sync(&settings, &Session::new()?.preferences, &[Task::AutoClean])?;
    println!(
        "{}",
        match (on, schedule::is_installed(Task::AutoClean)) {
            (true, true) => "Auto-clean runs every day around 12:30, and tells you when it cleaned something.",
            (true, false) => "Saved, but not scheduled: BALLAST_DATA_DIR is set, so this is a trial.",
            (false, _) => "Auto-clean doesn't run on its own.",
        }
    );
    mention_open_app();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_found_however_they_are_typed() {
        for name in ["nodeModules", "node-modules", "NODE_MODULES"] {
            assert_eq!(kind(name).unwrap(), ArtifactKind::NodeModules);
        }
        assert!(kind("node").is_err());
    }
}
