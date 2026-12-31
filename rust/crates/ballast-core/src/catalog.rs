//! Locations worth cleaning, and how each is cleaned.

mod targets;

use std::collections::HashSet;
use std::sync::LazyLock;

use serde::Serialize;

use crate::artifacts::ArtifactKind;
use crate::knowledge::Knowledge;
use crate::paths::{self, is_inside};
use crate::reclaim::Reclaim;
use crate::safety::Level;
use crate::system::System;

pub use targets::{DOCKER_BUILDER_PRUNE, DOCKER_IMAGE_PRUNE, DOCKER_PRUNE};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Caches,
    Artifacts,
    Stale,
    Developer,
    AppData,
    Personal,
}

impl Category {
    pub const ALL: [Self; 6] =
        [Self::Caches, Self::Artifacts, Self::Stale, Self::Developer, Self::AppData, Self::Personal];

    /// The stale threshold is a setting.
    pub fn title(self, stale_months: i64) -> String {
        match self {
            Self::Caches => "Caches".into(),
            Self::Artifacts => "Project Build Artifacts".into(),
            Self::Stale if stale_months % 12 == 0 => {
                format!("Untouched for {}+ Year{}", stale_months / 12, if stale_months == 12 { "" } else { "s" })
            }
            Self::Stale => format!("Untouched for {stale_months}+ Months"),
            Self::Developer => "Developer Tools".into(),
            Self::AppData => "App Data".into(),
            Self::Personal => "Personal Files".into(),
        }
    }

    /// Safe to delete without losing anything: it all comes back on its own.
    pub fn is_reclaimable(self) -> bool {
        matches!(self, Self::Caches | Self::Artifacts)
    }

    pub fn advice(self) -> &'static str {
        match self {
            Self::Caches => "Rebuilt automatically when needed.",
            Self::Artifacts => "Rebuilt by the next install or build.",
            Self::Stale => "Big folders where nothing has changed in that time.",
            Self::Developer => "Reinstallable, but check you don't need it.",
            Self::AppData => "Clear from inside each app.",
            Self::Personal => "Review by hand.",
        }
    }
}

/// How Ballast frees a location's space.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CleanAction {
    /// Remove the file or folder itself.
    Remove,
    /// Remove everything inside, keep the folder.
    Contents,
    /// Permanently delete what's in the Trash.
    EmptyTrash,
    /// Let the owning tool clean up after itself (npm, go, brew…).
    #[serde(serialize_with = "command")]
    Command(String),
    /// Compact a SQLite database in place without deleting data. One that
    /// isn't a known app's needs a tick.
    Vacuum { owners: Vec<String>, requires_review: bool },
    /// Move an app and its data to the Trash.
    Uninstall { bundle_id: String, data: Vec<String> },
    /// Move the data folder of an app that's gone to the Trash. `id` is the
    /// app's identifier, and the folder's name.
    Leftovers { id: String },
}

/// `{"type": "command", "command": "npm cache clean --force"}`
fn command<S: serde::Serializer>(command: &str, output: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Line<'a> {
        command: &'a str,
    }
    Line { command }.serialize(output)
}

impl CleanAction {
    /// Commands, compaction and Empty Trash can't go through the Trash.
    pub fn is_always_permanent(&self) -> bool {
        matches!(self, Self::EmptyTrash | Self::Command(_) | Self::Vacuum { .. })
    }

    /// Uninstalls go to the Trash even when permanent deletion is chosen: an
    /// app's data is worth a way back.
    pub fn is_always_trashed(&self) -> bool {
        matches!(self, Self::Uninstall { .. } | Self::Leftovers { .. })
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Remove => "Remove".into(),
            Self::Contents => "Remove everything inside".into(),
            Self::EmptyTrash => "Empty the Trash".into(),
            Self::Command(command) => command.clone(),
            Self::Vacuum { .. } => "Compact database in place (VACUUM)".into(),
            Self::Uninstall { data, .. } if data.is_empty() => "Move the app to the Trash".into(),
            Self::Uninstall { .. } => "Move the app and its data to the Trash".into(),
            Self::Leftovers { .. } => "Move the data it left behind to the Trash".into(),
        }
    }
}

/// POSIX single-quote escaping.
pub fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

/// `text` as one argument of a command line on `system`. None when cmd has
/// no way to write it: `%NAME%` means something even between quotes.
pub fn quoted(text: &str, system: System) -> Option<String> {
    if system != System::Windows {
        return Some(shell_quote(text));
    }
    (!text.contains(['"', '%', '!']) && !text.contains(char::is_control)).then(|| format!("\"{text}\""))
}

/// A known location, or one a suggestion found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub name: String,
    /// Display path.
    pub path: String,
    pub category: Category,
    /// How to free it from inside Ballast; None means review by hand.
    pub action: Option<CleanAction>,
    /// False for single files (a database to compact, a runaway log).
    pub is_directory: bool,
    /// What to run in a terminal, for what Ballast itself won't clean.
    pub terminal_command: Option<String>,
}

impl Target {
    pub fn new(
        name: impl Into<String>,
        path: impl Into<String>,
        category: Category,
        action: Option<CleanAction>,
    ) -> Self {
        Self { name: name.into(), path: path.into(), category, action, is_directory: true, terminal_command: None }
    }
    pub fn terminal(mut self, command: impl Into<String>) -> Self {
        self.terminal_command = Some(command.into());
        self
    }
    pub fn file(mut self) -> Self {
        self.is_directory = false;
        self
    }
}

/// A location with its size: a suggestion.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    #[serde(flatten)]
    pub target: Target,
    pub bytes: i64,
    /// Unix seconds of the newest modification inside; 0 when unknown.
    pub newest: i64,
    /// For build folders: what kind, and when its project last changed.
    pub kind: Option<ArtifactKind>,
    pub project_newest: i64,
    /// What cleaning it gives back, when that isn't worked out from `bytes`
    /// (a tool's own preview, a measured share).
    pub measured: Option<Reclaim>,
    /// Folders inside that `bytes` leaves out: they have rows of their own.
    pub excluding: Vec<String>,
}

impl Found {
    pub fn new(target: Target, bytes: i64) -> Self {
        Self { target, bytes, newest: 0, kind: None, project_newest: 0, measured: None, excluding: Vec::new() }
    }
    pub fn newest(mut self, newest: i64) -> Self {
        self.newest = newest;
        self
    }

    pub fn reclaim(&self) -> Reclaim {
        self.measured.unwrap_or_else(|| match &self.target.action {
            Some(action) => Reclaim::unmeasured(self.bytes, action),
            None => Reclaim::new(None, Some(self.bytes)),
        })
    }

    /// May be picked together with others. Never the Trash: emptying it
    /// can't be undone, so it always takes its own decision.
    pub fn is_bulk_selectable(&self) -> bool {
        self.target.category.is_reclaimable() && self.target.action != Some(CleanAction::EmptyTrash)
    }
}

/// One system's known locations for one home folder.
pub struct Catalog {
    /// An entry may sit inside a folder another entry empties: the outer
    /// one's size leaves it out and emptying the outer one keeps it, so
    /// nothing is counted or cleaned twice.
    pub targets: Vec<Target>,
    /// What emptying a folder leaves in place: entries listed on their own
    /// inside another entry's folder, what the knowledge base says needs
    /// more than "safe", and Ballast's own files.
    pub kept_when_emptying: Vec<String>,
}

impl Catalog {
    pub fn new(system: System, home: &str) -> Self {
        let targets = targets::all(system, home);
        let emptied: Vec<&str> =
            targets.iter().filter(|t| t.action == Some(CleanAction::Contents)).map(|t| t.path.as_str()).collect();
        let is_emptied = |path: &str| emptied.iter().any(|e| is_inside(path, e));
        let nested = targets.iter().map(|t| t.path.clone());
        let known = Knowledge::of(system).literal_paths(home, |e| e.verdict >= Level::Caution);
        let models = [".cache/mlx", ".cache/lm-studio/models"].map(|p| paths::join(home, p));
        // IDEs' caches have rows of their own; what's beside them stays.
        let ides = ["Library/Caches/JetBrains", "Library/Caches/Google", ".cache/JetBrains", ".cache/Google"]
            .map(|p| paths::join(home, p));
        let own = [paths::logs_dir(), paths::support_dir().to_owned()];
        let mut seen = HashSet::new();
        let kept = nested
            .chain(known)
            .chain(models)
            .chain(ides)
            .chain(own)
            .filter(|p| is_emptied(p) && seen.insert(p.clone()))
            .collect();
        Self { targets, kept_when_emptying: kept }
    }

    pub fn current() -> &'static Self {
        static CURRENT: LazyLock<Catalog> = LazyLock::new(|| Catalog::new(System::CURRENT, paths::home()));
        &CURRENT
    }

    /// Kept folders inside `folder`, outermost only, so their sizes can be
    /// taken off the folder's once.
    pub fn kept_inside(&self, folder: &str) -> Vec<&str> {
        let inside: Vec<&str> =
            self.kept_when_emptying.iter().map(String::as_str).filter(|p| is_inside(p, folder)).collect();
        inside.iter().copied().filter(|p| !inside.iter().any(|other| is_inside(p, other))).collect()
    }

    /// Whether cleaning `outer` with `action` also cleans `inner`. Emptying a
    /// folder keeps what's listed on its own, and tool commands only touch
    /// what they know, so they never cover anything.
    pub fn covers(&self, outer: &str, action: &CleanAction, inner: &str) -> bool {
        is_inside(inner, outer)
            && match action {
                CleanAction::Command(_) => false,
                CleanAction::Contents => !self.kept_when_emptying.iter().any(|k| inner == k || is_inside(inner, k)),
                _ => true,
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_disks_are_where_the_tools_keep_them() {
        let catalog = Catalog::new(System::Mac, "/Users/me");
        let has = |path: &str| catalog.targets.iter().any(|t| t.path == format!("/Users/me/{path}"));
        assert!(has("Library/Group Containers/HUAQ24HBR6.dev.orbstack") && has(".colima") && !has(".orbstack"));
    }
}
