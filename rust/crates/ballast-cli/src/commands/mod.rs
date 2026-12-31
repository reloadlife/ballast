mod brew;
mod clean;
mod explain;
mod folder;
mod health;
mod list;
mod mcp;
mod next;
mod person;
mod phone;
mod projects;
mod scan;
mod status;
mod undo;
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
    /// What a path is, and whether removing it is safe
    Explain(explain::Options),
    /// Bring the index up to date
    Scan(scan::Options),
    /// Move items from `list` to the Trash; a preview without --yes
    Clean(clean::Options),
    /// Put the last cleanup made here back from the Trash
    Undo,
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
    /// Serve these as tools for AI agents (MCP over stdio)
    Mcp,
}

pub fn run(command: Command, output: &Output) -> Result<()> {
    match command {
        Command::Status => status::run(output),
        Command::Next(options) => next::run(&options, output),
        Command::List(options) => list::run(&options, output),
        Command::Folder(options) => folder::run(&options, output),
        Command::Explain(options) => explain::run(&options, output),
        Command::Scan(options) => scan::run(&options, output),
        Command::Clean(options) => clean::run(&options, output),
        Command::Undo => undo::run(output),
        Command::Projects(options) => projects::run(&options, output),
        Command::Worktrees(options) => worktrees::run(&options, output),
        Command::Brew(options) => brew::run(&options, output),
        Command::Health(options) => health::run(&options, output),
        Command::Phone(options) => phone::run(&options, output),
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
