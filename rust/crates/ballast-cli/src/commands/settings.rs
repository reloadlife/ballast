use ballast_core::apps::Inventory;
use ballast_core::autoclean::Settings;
use ballast_core::preferences::{FolderList, Preferences, SETTINGS};
use ballast_core::schedule::{self, Task};
use ballast_core::{Result, paths, platform};
use serde::Serialize;
use serde_json::{Map, Value};

use super::{absolute, person};
use crate::output::Output;

/// Without a subcommand: every setting.
#[derive(clap::Args)]
pub struct Options {
    #[command(subcommand)]
    action: Option<Action>,
}

/// All of these are a person's to change, at a terminal.
#[derive(clap::Subcommand)]
enum Action {
    /// Change a setting: `set stale-months 12`, `set low-space-alert off`
    Set { name: String, value: String },
    /// Never clean these folders, nor anything inside them
    Protect(Folders),
    /// Take folders off the protected list
    Unprotect(Folders),
    /// Never look inside these folders, nor count them
    Exclude(Folders),
    /// Take folders off the excluded list
    Include(Folders),
}

#[derive(clap::Args)]
struct Folders {
    #[arg(required = true)]
    folders: Vec<String>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    match &options.action {
        None => show(output),
        Some(Action::Set { name, value }) => set(name, value),
        Some(Action::Protect(f)) => change(FolderList::Protected, true, f),
        Some(Action::Unprotect(f)) => change(FolderList::Protected, false, f),
        Some(Action::Exclude(f)) => change(FolderList::Excluded, true, f),
        Some(Action::Include(f)) => change(FolderList::Excluded, false, f),
    }
}

#[derive(Serialize)]
struct Answer {
    protected_folders: Vec<String>,
    excluded_folders: Vec<String>,
    #[serde(flatten)]
    settings: Map<String, Value>,
}

fn show(output: &Output) -> Result<()> {
    let preferences = Preferences::load()?;
    let value = |name| preferences.value(name).expect("every setting has a value");
    let answer = Answer {
        protected_folders: preferences.protected_folders.clone(),
        excluded_folders: preferences.excluded_folders.clone(),
        settings: SETTINGS.iter().map(|(name, _)| (name.replace('-', "_"), value(name))).collect(),
    };
    output.show(&answer, |a| {
        for (title, list) in [("Protected", &a.protected_folders), ("Excluded", &a.excluded_folders)] {
            let list: Vec<String> = list.iter().map(|f| paths::abbreviated(f)).collect();
            println!("{title} folders: {}", if list.is_empty() { "none".into() } else { list.join(", ") });
        }
        for (name, about) in SETTINGS {
            println!("{name:<30} {:<4} {about}", text(&value(name)));
        }
    })
}

fn text(value: &Value) -> String {
    match value {
        Value::Bool(true) => "on".into(),
        Value::Bool(false) => "off".into(),
        value => value.to_string(),
    }
}

fn set(name: &str, value: &str) -> Result<()> {
    person::required()?;
    platform::check_account()?;
    let preferences = Preferences::change(|p| p.set(name, value))?;
    // This one is also an hourly job.
    if name == "low-space-alert" {
        schedule::sync(&Settings::default(), &preferences, &[Task::SpaceCheck])?;
    }
    println!("{name}: {}", preferences.value(name).as_ref().map(text).unwrap_or_default());
    mention_open_app();
    Ok(())
}

fn change(list: FolderList, add: bool, folders: &Folders) -> Result<()> {
    person::required()?;
    platform::check_account()?;
    let folders = folders.folders.iter().map(|f| absolute(f)).collect::<Result<Vec<_>>>()?;
    let mut preferences = Preferences::change(|p| {
        folders.iter().try_for_each(|f| if add { p.add_folder(list, f) } else { p.remove_folder(list, f) })
    })?;
    let name = if list == FolderList::Protected { "Protected" } else { "Excluded" };
    println!("{name} folders:");
    for folder in preferences.folders(list) {
        println!("  {}", paths::abbreviated(folder));
    }
    if list == FolderList::Excluded {
        println!("Run `ballast scan` to measure the disk by this list.");
    }
    mention_open_app();
    Ok(())
}

/// The app reads its settings when it starts, and saves all of them when one
/// changes.
pub fn mention_open_app() {
    if cfg!(target_os = "macos") && Inventory::current().running.iter().any(|a| a.id == "dev.mamad.Ballast") {
        println!("The Ballast app is open. Quit and reopen it, or it may save its old settings over this.");
    }
}
