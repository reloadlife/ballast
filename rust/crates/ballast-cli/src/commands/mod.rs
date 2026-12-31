mod admin_scan;
mod alerts;
mod apps;
mod auto_clean;
mod brew;
mod check_space;
mod clean;
mod disks;
mod drive;
mod duplicates;
mod eject;
mod explain;
mod export;
mod fans;
mod folder;
mod grew;
mod health;
mod history;
mod hotspots;
mod installers;
mod large;
mod list;
mod mcp;
mod measure;
mod media;
mod monitor;
mod next;
mod open_deleted;
mod overview;
mod person;
mod phone;
mod projects;
mod put_back;
mod scan;
mod search;
mod sensors;
mod settings;
mod snapshots;
mod status;
mod system_data;
mod thin_snapshots;
mod top;
mod undo;
mod uninstall;
mod worktrees;

use ballast_core::apps::Inventory;
use ballast_core::preferences::Preferences;
use ballast_core::reader::Reader;
use ballast_core::safety::Rules;
use ballast_core::suggestions::{self, Suggestion};
use ballast_core::{Error, Result, paths};
use clap::Subcommand;

use crate::output::Output;

#[derive(Subcommand)]
pub enum Command {
    /// Free space, what's safe to clean, and how old the figures are
    Status,
    /// What's worth doing now, most pressing first
    Next(next::Options),
    /// What can be cleaned, largest first, with a verdict for each
    List(list::Options),
    /// What fills a folder
    Folder(folder::Options),
    /// What's on a disk, folder by folder from the top
    Overview(overview::Options),
    /// Folders anywhere with this in their name, largest first
    Search(search::Options),
    /// The largest files
    Large(large::Options),
    /// Folders where space concentrates
    Hotspots(hotspots::Options),
    /// Which folders grew
    Grew(grew::Options),
    /// Large files with the same contents
    Duplicates(duplicates::Options),
    /// Find out how much of what `list` shows nothing else shares
    Measure(measure::Options),
    /// A folder list as a CSV or JSON file
    Export(export::Options),
    /// The disks, connected or not, and their indexes
    Disks(disks::Options),
    /// What a path is, and whether removing it is safe
    Explain(explain::Options),
    /// Bring the index up to date
    Scan(scan::Options),
    /// Move items from `list` to the Trash; a preview without --yes
    Clean(clean::Options),
    /// Put the last cleanup made here back from the Trash
    Undo,
    /// Processor, memory, disk, network, battery and heat, right now
    Monitor(monitor::Options),
    /// The apps that use most, and quitting them
    Top(top::Options),
    /// What slowed the computer down lately
    Alerts(alerts::Options),
    /// Every temperature and fan this computer reports
    Sensors,
    /// Fans, and holding them at a speed
    Fans(fans::Options),
    /// Projects, with their build folders, worktrees and last change
    Projects(projects::Options),
    /// Git worktrees, and which can go without losing anything
    Worktrees(worktrees::Options),
    /// Homebrew: what's installed, updates, and what it can clean up
    Brew(brew::Options),
    /// Drives, encryption, firewall and updates; known vulnerabilities too, if asked
    Health(health::Options),
    /// Photos and videos on a phone connected by cable
    Phone(phone::Options),
    /// Apps nobody has opened in a while, where the system records that
    Apps(apps::Options),
    /// Uninstall apps, at a terminal: to the Trash on macOS, elsewhere by what installed them
    Uninstall(uninstall::Options),
    /// Installers and disk images left in Downloads, Desktop and Documents
    Installers(installers::Options),
    /// What music, audio, photo and video apps keep
    Media(media::Options),
    /// What "System Data" is made of
    SystemData,
    /// Snapper, Timeshift and ZFS snapshots, restore points and shadow copies (Linux, Windows)
    Snapshots(snapshots::Options),
    /// Remove Time Machine's local snapshots, at a terminal (macOS)
    ThinSnapshots,
    /// Eject a mounted disk image, at a terminal (macOS)
    Eject(eject::Options),
    /// Deleted files programs still have open, which keeps their space taken
    OpenDeleted,
    /// The last cleanups, and which can be put back
    History,
    /// Put any cleanup back from the Trash; asks at a terminal
    PutBack(put_back::Options),
    /// Clean build folders of projects nobody touched for a while
    AutoClean(auto_clean::Options),
    /// Warn when free space runs low
    CheckSpace(check_space::Options),
    /// Show or change what Ballast protects, skips and warns about
    Settings(settings::Options),
    /// Measure folders locked by permissions; asks for an administrator's password
    AdminScan,
    /// Serve these as tools for AI agents (MCP over stdio)
    Mcp,
}

pub fn run(command: Command, output: &Output) -> Result<()> {
    match command {
        Command::Status => status::run(output),
        Command::Next(options) => next::run(&options, output),
        Command::List(options) => list::run(&options, output),
        Command::Folder(options) => folder::run(&options, output),
        Command::Overview(options) => overview::run(&options, output),
        Command::Search(options) => search::run(&options, output),
        Command::Large(options) => large::run(&options, output),
        Command::Hotspots(options) => hotspots::run(&options, output),
        Command::Grew(options) => grew::run(&options, output),
        Command::Duplicates(options) => duplicates::run(&options, output),
        Command::Measure(options) => measure::run(&options, output),
        Command::Export(options) => export::run(&options, output),
        Command::Disks(options) => disks::run(&options, output),
        Command::Explain(options) => explain::run(&options, output),
        Command::Scan(options) => scan::run(&options, output),
        Command::Clean(options) => clean::run(&options, output),
        Command::Undo => undo::run(output),
        Command::Monitor(options) => monitor::run(&options, output),
        Command::Top(options) => top::run(&options, output),
        Command::Alerts(options) => alerts::run(&options, output),
        Command::Sensors => sensors::run(output),
        Command::Fans(options) => fans::run(&options, output),
        Command::Projects(options) => projects::run(&options, output),
        Command::Worktrees(options) => worktrees::run(&options, output),
        Command::Brew(options) => brew::run(&options, output),
        Command::Health(options) => health::run(&options, output),
        Command::Phone(options) => phone::run(&options, output),
        Command::Apps(options) => apps::run(&options, output),
        Command::Uninstall(options) => uninstall::run(&options),
        Command::Installers(options) => installers::run(&options, output),
        Command::Media(options) => media::run(&options, output),
        Command::SystemData => system_data::run(output),
        Command::Snapshots(options) => snapshots::run(&options, output),
        Command::ThinSnapshots => thin_snapshots::run(),
        Command::Eject(options) => eject::run(&options),
        Command::OpenDeleted => open_deleted::run(output),
        Command::History => history::run(output),
        Command::PutBack(options) => put_back::run(&options),
        Command::AutoClean(options) => auto_clean::run(&options, output),
        Command::CheckSpace(options) => check_space::run(&options, output),
        Command::Settings(options) => settings::run(&options, output),
        Command::AdminScan => admin_scan::run(output),
        Command::Mcp => mcp::serve(),
    }
}

/// A typed path as the one absolute spelling the index and the list use.
/// Links aren't followed: what's named is what's meant.
fn absolute(path: &str) -> Result<String> {
    let typed = paths::normalize_separators(path);
    let full = match typed.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{}{rest}", paths::home()),
        _ if std::path::Path::new(path).is_absolute() => typed.into_owned(),
        _ => {
            let folder = std::env::current_dir()?;
            let folder = paths::from_native(&folder)
                .ok_or_else(|| Error::other("The current folder's name isn't valid text."))?;
            paths::join(&folder, &typed)
        }
    };
    let (start, rest) = match full.strip_prefix('/') {
        Some(rest) => ("/", rest),
        None => full.split_at(full.find('/').map_or(full.len(), |i| i + 1)),
    };
    let mut kept: Vec<&str> = Vec::new();
    for part in rest.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            kept.pop();
        } else {
            kept.push(part);
        }
    }
    Ok(format!("{start}{}", kept.join("/")))
}

/// Everything a verdict needs, read once.
struct Session {
    preferences: Preferences,
    rules: Rules<'static>,
}

impl Session {
    fn new() -> Result<Self> {
        let preferences = Preferences::load()?;
        Ok(Self { rules: Rules::current(Inventory::current(), &preferences), preferences })
    }

    /// What could be cleaned. `live_tools` also asks Docker and the like.
    fn suggestions(&self, reader: &Reader, live_tools: bool) -> Result<Vec<Suggestion>> {
        suggestions::current(reader, &self.preferences, &self.rules, live_tools)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_read_as_typed() {
        let root = if cfg!(windows) { "C:/" } else { "/" };
        assert_eq!(absolute(&format!("{root}a/b/../c//./d/")).unwrap(), format!("{root}a/c/d"));
        assert_eq!(absolute(&format!("{root}../..")).unwrap(), root);
        assert_eq!(absolute("~/x").unwrap(), paths::join(paths::home(), "x"));
        assert!(absolute("--yes").unwrap().ends_with("/--yes"));
    }
}
