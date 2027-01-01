use serde::Serialize;

use crate::apps::{Inventory, Locations, RunningApp};
use crate::catalog::{CleanAction, Found};
use crate::knowledge::Match;
use crate::paths;
use crate::reclaim::Reclaim;
use crate::safety::{Level, Rules, Safety};

/// Something that could be cleaned, with its verdict.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    pub name: String,
    /// Display path.
    pub path: String,
    pub bytes: i64,
    pub action: CleanAction,
    pub is_directory: bool,
    pub safety: Safety,
    /// Caution items are only cleaned once someone has said so.
    pub included: bool,
    /// What cleaning it gives back.
    pub reclaim: Reclaim,
}

/// The open Simulator, for a command that erases one.
pub(super) fn simulator<'a>(command: &str, apps: &'a Inventory) -> Option<&'a RunningApp> {
    apps.running_owner(&["com.apple.iphonesimulator", "Simulator"])
        .filter(|_| command.starts_with("xcrun simctl erase "))
}

impl PlanItem {
    pub fn is_ready(&self) -> bool {
        match self.safety.level {
            Level::Safe => true,
            Level::Caution => self.included,
            Level::QuitFirst | Level::Blocked => false,
        }
    }

    pub fn assess(name: &str, path: &str, bytes: i64, action: CleanAction, rules: &Rules) -> Self {
        let info = std::fs::symlink_metadata(paths::native(path));
        let is_directory = !matches!(action, CleanAction::Vacuum { .. }) && info.map_or(true, |m| m.is_dir());
        let mut safety = Self::verdict(path, &action, is_directory, rules);
        if let Some(other) = rules.other_opinion(path, &action) {
            safety = safety.stricter(other);
        }
        let reclaim = Reclaim::unmeasured(bytes, &action);
        let included = safety.level == Level::Safe;
        Self { name: name.to_owned(), path: path.to_owned(), bytes, action, is_directory, safety, included, reclaim }
    }

    /// A suggestion, if it's something Ballast can clean.
    pub fn from_found(found: &Found, rules: &Rules) -> Option<Self> {
        let target = &found.target;
        let mut item = Self::assess(&target.name, &target.path, found.bytes, target.action.clone()?, rules);
        item.reclaim = found.reclaim();
        Some(item)
    }

    fn verdict(path: &str, action: &CleanAction, is_directory: bool, rules: &Rules) -> Safety {
        let protection = || rules.user_protection_of(path);
        match action {
            CleanAction::Remove => rules.assess(path, is_directory),
            CleanAction::Command(command) => protection().unwrap_or_else(|| match simulator(command, &rules.apps) {
                Some(simulator) => Safety::quit(simulator, "this simulator"),
                None => Rules::command(command),
            }),
            CleanAction::Contents => {
                // Protected folders inside one being emptied are kept.
                if rules.is_in_protected(path) {
                    return Safety::blocked("You protected this folder in Settings.");
                }
                let known = rules.known(path);
                let owner = |known: &Match| rules.apps.running_owner(&known.owner_keys(path)).cloned();
                match known {
                    Some(known) if owner(&known).is_some() => {
                        Safety::quit(&owner(&known).expect("just found"), &known.entry.name)
                    }
                    Some(known) if known.level() == Level::Caution => Safety::caution(known.reason()),
                    _ => Safety::safe("Empties the folder. Anything belonging to an open app is kept."),
                }
            }
            CleanAction::Vacuum { owners, requires_review } => protection().unwrap_or_else(|| {
                if let Some(app) = rules.apps.running_owner(owners) {
                    Safety::quit(app, "this database")
                } else if *requires_review {
                    Safety::caution("Compacts unused space inside this SQLite database (VACUUM). Close any app using it first; VACUUM can rewrite implicit ROWIDs and needs up to 2× the file size in temporary free space.")
                } else {
                    Safety::safe("Compacts unused space inside the SQLite database (VACUUM) without deleting any data.")
                }
            }),
            // Like the file manager's, it also empties connected drives': say so.
            CleanAction::EmptyTrash => Safety::safe(if crate::volumes::MountTable::read().trashes().is_empty() {
                "Permanently deletes what's in the Trash."
            } else {
                "Permanently deletes what's in the Trash, including the Trash on connected drives."
            }),
            CleanAction::Uninstall { bundle_id, data } => {
                rules.uninstall(path, bundle_id, data, &Locations::of(&rules.home))
            }
            CleanAction::Leftovers { id } => rules.leftovers(path, id),
        }
    }
}
