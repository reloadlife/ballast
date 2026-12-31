use std::time::Duration;

use ballast_core::snapshots::{self, Snapshot, Space, Step, Tool, Unread};
use ballast_core::system::System;
use ballast_core::text::plain;
use ballast_core::{Error, Result, dates, format, platform, readings, status};
use serde::Serialize;

use super::person;
use crate::interrupt::Interrupt;
use crate::output::{Output, size};

#[derive(clap::Args)]
pub struct Options {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Remove snapshots for good, oldest first, after you confirm it at a terminal
    Remove {
        /// Ids as `ballast snapshots` shows them; half of a pair brings the other
        #[arg(required_unless_present = "oldest", conflicts_with = "oldest")]
        ids: Vec<String>,
        /// The oldest ones that may go; a pair counts once
        #[arg(long, value_name = "COUNT", value_parser = clap::value_parser!(u32).range(1..))]
        oldest: Option<u32>,
    },
}

#[derive(Serialize)]
struct Answer {
    snapshots: Vec<Row>,
    space: Vec<Space>,
    unread: Vec<Unread>,
}

#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    snapshot: Snapshot,
    /// Whether a person may remove it. No program does it for them.
    can_remove: bool,
    size: Option<String>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if System::CURRENT == System::Mac {
        return Err(Error::other(
            "On macOS, `ballast system-data` lists Time Machine's local snapshots, and `ballast thin-snapshots` removes them.",
        ));
    }
    if let Some(Action::Remove { ids, oldest }) = &options.action {
        return remove(ids, *oldest);
    }
    let survey = snapshots::survey();
    let row = |snapshot: Snapshot| Row {
        can_remove: snapshot.can_remove(),
        size: snapshot.bytes.map(format::bytes),
        snapshot,
    };
    let answer = Answer {
        snapshots: survey.snapshots.into_iter().map(row).collect(),
        space: survey.space,
        unread: survey.unread,
    };
    output.show(&answer, |a| {
        if a.snapshots.is_empty() && a.unread.is_empty() {
            println!("There are no snapshots Ballast knows of.");
        }
        a.snapshots.iter().for_each(|row| print(&row.snapshot));
        a.space.iter().for_each(print_space);
        let count = a.snapshots.iter().filter(|s| s.can_remove).count();
        if count > 0 {
            println!("{count} may go: `ballast snapshots remove`, with ids or --oldest. That can't be undone.");
        }
        print_unread(&a.unread, "snapshots");
    })
}

fn print(snapshot: &Snapshot) {
    let bytes = snapshot.bytes.map_or_else(|| " ".repeat(10), size);
    let taken = snapshot.taken.map_or("no date".into(), dates::day);
    println!("{bytes}  {taken}  {}  {}", plain(&snapshot.place), plain(&snapshot.id));
    let title = snapshot.tool.title();
    let note = if snapshot.note.is_empty() { String::new() } else { format!(": {}", snapshot.note) };
    println!("            {}", plain(&format!("{title}{note}")));
    if let Some(why) = &snapshot.kept {
        println!("            Stays. {}", plain(why));
    }
}

/// What all of a place's snapshots take.
pub fn print_space(space: &Space) {
    let bytes = space.bytes.map_or_else(|| " ".repeat(10), size);
    let least = if space.at_least && space.bytes.is_some() { "at least, " } else { "" };
    let limit = space.limit.map_or(String::new(), |l| format!(", of {} they may take", format::bytes(l)));
    println!("{bytes}  {least}for all snapshots of {}{limit}", plain(&space.place));
    if let Some(note) = &space.note {
        println!("            {note}");
    }
}

/// What's hidden, and what shows it: the tool's own command, and this one.
pub fn print_unread(unread: &[Unread], command: &str) {
    for item in unread {
        let title = if item.tool == Tool::Unknown { "Others" } else { item.tool.title() };
        println!("{title}: {}", plain(&item.why));
        if let Some(command) = &item.command {
            println!("            {}", plain(command));
        }
    }
    if !unread.is_empty() && !platform::is_administrator() {
        println!("As an administrator, Ballast shows all of them: {}", as_administrator(command));
    }
}

fn as_administrator(rest: &str) -> String {
    // sudo doesn't look into folders people install things in themselves.
    let program = std::env::current_exe().ok().and_then(|p| p.into_os_string().into_string().ok());
    let program = program.unwrap_or_else(|| "ballast".into());
    if cfg!(windows) { format!("\"{program}\" {rest}") } else { format!("sudo '{program}' {rest}") }
}

fn remove(ids: &[String], oldest: Option<u32>) -> Result<()> {
    person::required()?;
    let survey = snapshots::survey();
    let again = || match oldest {
        Some(count) => as_administrator(&format!("snapshots remove --oldest {count}")),
        None => {
            let ids: Vec<String> = ids.iter().map(|id| format!("'{id}'")).collect();
            as_administrator(&format!("snapshots remove {}", ids.join(" ")))
        }
    };
    let steps = match oldest {
        Some(count) => snapshots::oldest(&survey, count as usize),
        None => {
            let is_hidden = !survey.unread.is_empty() && !platform::is_administrator();
            snapshots::plan(&survey, ids).map_err(|e| {
                let more = if is_hidden {
                    format!(" Some only show for an administrator: {}", again())
                } else {
                    String::new()
                };
                Error::other(plain(&format!("{e}{more}")))
            })?
        }
    };
    if steps.is_empty() {
        println!("There's nothing that may go.");
        print_unread(&survey.unread, "snapshots");
        return Ok(());
    }
    let all = || steps.iter().flat_map(|s| &s.snapshots);
    all().for_each(print);
    if snapshots::need_administrator(&steps) {
        return Err(Error::other(plain(&format!("Only an administrator may remove these: {}", again()))));
    }
    println!(
        "Each goes through the tool that made it, never to the Trash. Files only a snapshot still has are gone for good."
    );
    // A name that can't be shown as it is can't be typed either.
    let name = match all().collect::<Vec<_>>()[..] {
        [one] if plain(&one.id) == one.id => one.id.clone(),
        _ => format!("remove {}", all().count()),
    };
    if !person::types(&name)? {
        println!("Nothing was changed.");
        return Ok(());
    }
    println!("Control-C stops after the one that's going.");
    let interrupt = Interrupt::catch();
    let progress = |index: usize, step: &Step| println!("{} of {}: {}", index + 1, steps.len(), plain(&step.name()));
    let done = snapshots::remove(&steps, progress, || interrupt.wait(Duration::ZERO))?;
    println!("{}", done.message());
    // With sudo this would be the administrator's history, not the person's.
    if let Some(capacity) = status::capacity().filter(|_| cfg!(windows) && done.freed > 0) {
        readings::record(capacity.free, Some(done.freed))?;
    }
    if !done.left.is_empty() {
        println!("Still there: {}", plain(&done.left.join(", ")));
    }
    done.problem.map_or(Ok(()), |problem| Err(Error::other(plain(&problem))))
}
