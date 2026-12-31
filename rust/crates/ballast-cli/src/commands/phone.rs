//! Photos and videos on a phone connected by cable. Reading and copying are
//! for anyone; whatever deletes from the phone asks a person first.

use ballast_core::Result;

use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    #[command(subcommand)]
    action: Option<Action>,
    /// Which phone, if more than one is connected
    #[arg(long, global = true, value_name = "NAME")]
    phone: Option<String>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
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

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(clap::Args)]
struct Chosen {
    /// Names as the phone gives them; every item with one of these
    #[arg(long = "name", value_name = "NAME", conflicts_with = "group")]
    names: Vec<String>,
    #[arg(long, value_enum)]
    group: Option<Group>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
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

#[cfg(not(target_os = "macos"))]
pub fn run(_options: &Options, _output: &Output) -> Result<()> {
    Err(ballast_core::Error::other(format!(
        "Ballast can't read phones on {}: it uses macOS's own camera support, and there's no such thing here. Copy photos with your file manager instead.",
        ballast_core::system::System::CURRENT.name()
    )))
}

#[cfg(target_os = "macos")]
pub use cable::run;

#[cfg(target_os = "macos")]
mod cable {
    use std::io::{IsTerminal, Write};
    use std::time::Duration;

    use ballast_core::phone::{self, CablePhone, Groups, Item, Outcome, Reading};
    use ballast_core::sync::CancelFlag;
    use ballast_core::text::plain;
    use ballast_core::{Error, dates, format, paths, platform};
    use serde::Serialize;

    use super::*;
    use crate::commands::{absolute, person};
    use crate::output::{date, size};

    /// How long to wait for a phone to be unlocked.
    const PATIENCE: Duration = Duration::from_secs(90);

    #[derive(Serialize)]
    struct Phones {
        phones: Vec<Phone>,
    }

    #[derive(Serialize)]
    struct Phone {
        name: String,
        /// Off while iCloud Photos is on.
        can_delete: bool,
        icloud_photos: bool,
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
        #[serde(skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    }

    impl From<Outcome> for Done {
        fn from(o: Outcome) -> Self {
            Self { copied: o.copied, deleted: o.deleted, freed_bytes: o.freed, kept: o.kept, problem: o.problem }
        }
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
        let items = read(&mut phone, output)?;
        match action {
            Action::List { chosen } => list(&pick(items, chosen, true)?, output),
            Action::Copy { folder, chosen, then_delete } => {
                let items = pick(items, chosen, false)?;
                copy(&mut phone, &items, folder, *then_delete, output)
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
                finish(phone::delete(&items, &mut phone), output)
            }
        }
    }

    fn overview(phones: Vec<CablePhone>, options: &Options, output: &Output) -> Result<()> {
        let mut answer = Phones { phones: Vec::new() };
        for mut phone in phones {
            if options.phone.as_ref().is_some_and(|name| *name != phone.name()) {
                continue;
            }
            let groups = Groups::new(read(&mut phone, output)?);
            answer.phones.push(Phone {
                name: phone.name(),
                can_delete: phone.can_delete(),
                icloud_photos: phone.uses_icloud_photos(),
                large_videos: Pile::new(&groups.videos),
                screenshots: Pile::new(&groups.screenshots),
                burst_extras: Pile::new(&groups.burst_extras),
                others: Pile::new(&groups.others),
            });
        }
        output.show(&answer, |a| {
            if a.phones.is_empty() {
                println!("No phone is connected by cable. An Android phone shows once its USB mode is PTP.");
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
                if !phone.can_delete {
                    println!("{}", refusal(phone.icloud_photos));
                }
            }
        })
    }

    fn refusal(icloud: bool) -> &'static str {
        if icloud {
            "iCloud Photos is on, so this phone only lets photos be copied. Delete them on the phone."
        } else {
            "This phone only lets photos be copied, not deleted."
        }
    }

    fn can_delete(phone: &CablePhone) -> Result<()> {
        if phone.can_delete() { Ok(()) } else { Err(Error::other(refusal(phone.uses_icloud_photos()))) }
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

    fn say(text: &str, output: &Output) {
        if !output.json && std::io::stderr().is_terminal() {
            let _ = write!(std::io::stderr(), "\r{text}\x1b[K");
        }
    }

    fn read(phone: &mut CablePhone, output: &Output) -> Result<Vec<Item>> {
        let name = plain(&phone.name());
        let items = phone.read(PATIENCE, &CancelFlag::new(), |reading| match reading {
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

    fn copy(phone: &mut CablePhone, items: &[Item], folder: &str, then_delete: bool, output: &Output) -> Result<()> {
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
        let outcome = phone::transfer(items, phone, &folder, then_delete, &CancelFlag::new(), |index| {
            say(&format!("Copying {} of {count}", index + 1), output);
        });
        output.end_progress();
        finish(outcome, output)
    }

    fn finish(outcome: Outcome, output: &Output) -> Result<()> {
        output.show(&Done::from(outcome), |d| {
            if d.copied > 0 {
                println!("Copied {}.", d.copied);
            }
            if d.deleted > 0 {
                println!("Deleted {} from the phone, {} freed there.", d.deleted, format::bytes(d.freed_bytes));
            }
            if d.kept > 0 {
                println!("{} stayed on the phone. {}", d.kept, plain(d.problem.as_deref().unwrap_or("")));
            }
        })
    }
}
