//! Photos and videos on a phone connected by cable. Reading and copying are
//! for anyone; whatever deletes from the phone asks a person first.

use std::io::{IsTerminal, Write};
use std::time::Duration;

use ballast_core::phone::{self, CablePhone, Groups, Item, Outcome, Reading};
use ballast_core::sync::CancelFlag;
use ballast_core::text::plain;
use ballast_core::{Error, Result, dates, format, paths, platform};
use serde::Serialize;

use crate::commands::{absolute, person};
use crate::interrupt::Interrupt;
use crate::output::{Output, date, size};

#[derive(clap::Args)]
pub struct Options {
    #[command(subcommand)]
    action: Option<Action>,
    /// Which phone, if more than one is connected
    #[arg(long, global = true, value_name = "NAME")]
    phone: Option<String>,
}

#[derive(clap::Subcommand)]
enum Action {
    /// List what's in a group, or everything
    List {
        #[command(flatten)]
        chosen: Chosen,
    },
    /// Copy to a folder; nothing there is overwritten
    Copy {
        folder: String,
        #[command(flatten)]
        chosen: Chosen,
        /// Then delete from the phone what was copied in full, after you confirm it at a terminal
        #[arg(long)]
        then_delete: bool,
    },
    /// Delete from the phone for good, after you confirm it at a terminal
    Delete {
        #[command(flatten)]
        chosen: Chosen,
    },
}

#[derive(clap::Args)]
struct Chosen {
    /// Names as the phone gives them; every item with one of these
    #[arg(long = "name", value_name = "NAME", conflicts_with = "group")]
    names: Vec<String>,
    #[arg(long, value_enum)]
    group: Option<Group>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Group {
    /// 100 MB or more
    LargeVideos,
    Screenshots,
    /// Burst frames besides the ones Photos shows
    BurstExtras,
    Others,
    All,
}

/// How long macOS waits for a phone to be unlocked.
const PATIENCE: Duration = Duration::from_secs(90);

#[derive(Serialize)]
struct Phones {
    phones: Vec<Phone>,
}

#[derive(Serialize)]
struct Phone {
    name: String,
    can_delete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    why_not_delete: Option<String>,
    /// Left out where it can't be known.
    #[serde(skip_serializing_if = "Option::is_none")]
    icloud_photos: Option<bool>,
    large_videos: Pile,
    screenshots: Pile,
    burst_extras: Pile,
    others: Pile,
}

#[derive(Serialize)]
struct Pile {
    items: usize,
    bytes: i64,
    size: String,
}

impl Pile {
    fn new(items: &[Item]) -> Self {
        let bytes = items.iter().map(|i| i.bytes).sum();
        Self { items: items.len(), bytes, size: format::bytes(bytes) }
    }
}

#[derive(Serialize)]
struct Row {
    name: String,
    bytes: i64,
    size: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    date: Option<String>,
    is_video: bool,
}

#[derive(Serialize)]
struct Done {
    copied: usize,
    deleted: usize,
    freed_bytes: i64,
    kept: usize,
    /// Whether these are gone, the phone didn't say.
    unknown: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    /// Someone stopped it before the end.
    stopped: bool,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if matches!(&options.action, Some(Action::Delete { .. } | Action::Copy { then_delete: true, .. })) {
        person::required()?;
    }
    if matches!(&options.action, Some(Action::Delete { .. } | Action::Copy { .. })) {
        platform::check_account()?;
    }
    let phones = phone::connected()?;
    let Some(action) = &options.action else { return overview(phones, options, output) };
    let mut phone = choose(phones, options.phone.as_deref())?;
    let stop = CancelFlag::new();
    let items = read(&mut phone, &stop, output)?;
    match action {
        Action::List { chosen } => list(&pick(items, chosen, true)?, output),
        Action::Copy { folder, chosen, then_delete } => {
            let items = pick(items, chosen, false)?;
            copy(&mut phone, &items, folder, *then_delete, &stop, output)
        }
        Action::Delete { chosen } => {
            let items = pick(items, chosen, false)?;
            can_delete(&phone)?;
            show(&items);
            println!("This deletes {} from {} for good.", described(&items), plain(&phone.name()));
            if !person::types("delete")? {
                println!("Nothing was changed.");
                return Ok(());
            }
            stop_with_interrupt(&stop);
            finish(phone::delete(&items, &mut phone), &stop, output)
        }
    }
}

fn overview(phones: Vec<CablePhone>, options: &Options, output: &Output) -> Result<()> {
    let mut answer = Phones { phones: Vec::new() };
    for mut phone in phones {
        if options.phone.as_ref().is_some_and(|name| *name != phone.name()) {
            continue;
        }
        let groups = Groups::new(read(&mut phone, &CancelFlag::new(), output)?);
        answer.phones.push(Phone {
            name: phone.name(),
            can_delete: phone.can_delete(),
            why_not_delete: phone.why_not_delete(),
            icloud_photos: phone.uses_icloud_photos(),
            large_videos: Pile::new(&groups.videos),
            screenshots: Pile::new(&groups.screenshots),
            burst_extras: Pile::new(&groups.burst_extras),
            others: Pile::new(&groups.others),
        });
    }
    output.show(&answer, |a| {
        if a.phones.is_empty() {
            let mode = if cfg!(target_os = "macos") { "PTP" } else { "File transfer or PTP" };
            println!("No phone is connected by cable. An Android phone shows once its USB mode is {mode}.");
        }
        for phone in &a.phones {
            println!("{}", plain(&phone.name));
            for (pile, what) in [
                (&phone.large_videos, "large videos"),
                (&phone.screenshots, "screenshots"),
                (&phone.burst_extras, "burst frames besides the ones Photos shows"),
                (&phone.others, "other photos and videos"),
            ] {
                println!("{}  {} {what}", size(pile.bytes), pile.items);
            }
            if let Some(reason) = &phone.why_not_delete {
                println!("{}", plain(reason));
            }
        }
    })
}

fn can_delete(phone: &CablePhone) -> Result<()> {
    phone.why_not_delete().map_or(Ok(()), |reason| Err(Error::Other(reason)))
}

fn choose(mut phones: Vec<CablePhone>, name: Option<&str>) -> Result<CablePhone> {
    if let Some(name) = name {
        phones.retain(|p| p.name() == name);
    }
    match phones.len() {
        1 => Ok(phones.remove(0)),
        0 => Err(Error::other("No such phone is connected by cable.")),
        _ => {
            let names: Vec<String> = phones.iter().map(|p| plain(&p.name())).collect();
            Err(Error::other(format!("Which phone? Add --phone with one of: {}", names.join(", "))))
        }
    }
}

/// From here on Control-C sets the flag, so a file that's on its way is
/// cleared up, the phone let go and what's done said. Not before: a question
/// at the terminal has to end with it. On macOS it ends the command at once,
/// as it always has.
fn stop_with_interrupt(stop: &CancelFlag) {
    if !cfg!(target_os = "macos") {
        let (stop, interrupt) = (stop.clone(), Interrupt::catch());
        std::thread::spawn(move || {
            while !interrupt.wait(Duration::from_secs(86_400)) {}
            stop.set();
        });
    }
}

fn say(text: &str, output: &Output) {
    if !output.json && std::io::stderr().is_terminal() {
        let _ = write!(std::io::stderr(), "\r{text}\x1b[K");
    }
}

fn read(phone: &mut CablePhone, stop: &CancelFlag, output: &Output) -> Result<Vec<Item>> {
    let name = plain(&phone.name());
    let items = phone.read(PATIENCE, stop, |reading| match reading {
        Reading::Locked => say(&format!("Unlock {name}, and tap Trust if it asks"), output),
        Reading::Percent(percent) => say(&format!("Reading {name}: {percent}%"), output),
    });
    output.end_progress();
    items
}

/// Deleting and copying take only what was named, never everything
/// because nothing was said.
fn pick(items: Vec<Item>, chosen: &Chosen, all: bool) -> Result<Vec<Item>> {
    if !chosen.names.is_empty() {
        if let Some(missing) = chosen.names.iter().find(|n| !items.iter().any(|i| i.name == **n)) {
            return Err(Error::other(format!("{} isn't on this phone.", plain(missing))));
        }
        return Ok(items.into_iter().filter(|i| chosen.names.contains(&i.name)).collect());
    }
    let group = match chosen.group {
        None if !all => return Err(Error::other("Say which: --group or --name.")),
        None | Some(Group::All) => return Ok(items),
        Some(group) => group,
    };
    let groups = Groups::new(items);
    Ok(match group {
        Group::LargeVideos => groups.videos,
        Group::Screenshots => groups.screenshots,
        Group::BurstExtras => groups.burst_extras,
        Group::Others | Group::All => groups.others,
    })
}

fn described(items: &[Item]) -> String {
    let bytes = format::bytes(items.iter().map(|i| i.bytes).sum());
    if items.len() == 1 { format!("1 item ({bytes})") } else { format!("{} items ({bytes})", items.len()) }
}

fn show(items: &[Item]) {
    for item in items {
        let day = item.date.map_or_else(|| "no date".into(), dates::day);
        println!("{}  {day:>12}  {}", size(item.bytes), plain(&item.name));
    }
}

fn list(items: &[Item], output: &Output) -> Result<()> {
    let rows: Vec<Row> = items
        .iter()
        .map(|i| Row {
            name: i.name.clone(),
            bytes: i.bytes,
            size: format::bytes(i.bytes),
            date: i.date.and_then(date),
            is_video: i.is_video,
        })
        .collect();
    output.show(&rows, |_| {
        show(items);
        println!("{}", described(items));
    })
}

fn copy(
    phone: &mut CablePhone,
    items: &[Item],
    folder: &str,
    then_delete: bool,
    stop: &CancelFlag,
    output: &Output,
) -> Result<()> {
    let folder = absolute(folder)?;
    if !std::fs::metadata(paths::native(&folder)).is_ok_and(|i| i.is_dir()) {
        return Err(Error::other(format!("{} isn't a folder.", plain(&folder))));
    }
    phone::check_room(items, &folder)?;
    if then_delete {
        can_delete(phone)?;
        show(items);
        println!(
            "This copies {} to {}, and deletes each one from {} for good once its copy is complete.",
            described(items),
            plain(&folder),
            plain(&phone.name())
        );
        if !person::types("delete")? {
            println!("Nothing was changed.");
            return Ok(());
        }
    }
    let count = items.len();
    stop_with_interrupt(stop);
    let outcome = phone::transfer(items, phone, &folder, then_delete, stop, |index| {
        say(&format!("Copying {} of {count}", index + 1), output);
    });
    output.end_progress();
    finish(outcome, stop, output)
}

/// Says how it went. Anything but all of it is a failure for whoever goes by
/// the exit status.
fn finish(outcome: Outcome, stop: &CancelFlag, output: &Output) -> Result<()> {
    let Outcome { copied, deleted, freed: freed_bytes, kept, unknown, problem } = outcome;
    let is_all = kept == 0 && unknown == 0;
    let stopped = stop.is_set() && !is_all;
    output.show(&Done { copied, deleted, freed_bytes, kept, unknown, problem, stopped }, |d| {
        if d.copied > 0 {
            println!("Copied {}.", d.copied);
        }
        if d.deleted > 0 {
            println!("Deleted {} from the phone, {} freed there.", d.deleted, format::bytes(d.freed_bytes));
        }
        if d.kept > 0 {
            println!("{} stayed on the phone.", d.kept);
        }
        if d.unknown > 0 {
            println!("{} may be gone from the phone or not.", d.unknown);
        }
        if let Some(problem) = &d.problem {
            println!("{}", plain(problem));
        }
        if d.stopped {
            println!("It was stopped before the end.");
        }
    })?;
    if is_all { Ok(()) } else { Err(Error::other("")) }
}
