//! Homebrew on macOS and Linux: what's installed, from its own receipts;
//! updates, and what it can clean up, from `brew` itself.

mod output;
mod receipts;
mod saved;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::command::{Output, Run, environment};
use crate::paths::{self, join};
use crate::reader::Reader;
use crate::sync::{CancelFlag, unix_now};
use crate::text::natural;
use crate::{Error, Result};

pub use output::{
    CleanupPreview, Failure, Removal, Service, Update, extras_failure, failure, parse, parse_autoremove, parse_cleanup,
    parse_outdated, parse_services, parse_size,
};
pub use receipts::{fingerprint, inventory, linked_apps, mark_orphans, package};
pub use saved::{Extras, Saved, forget_previews};

/// What `brew cleanup` can run as. The suggestion runs the stronger form.
const CLEANUP: &[&str] = &["cleanup"];
const CLEANUP_WITH_DOWNLOADS: &[&str] = &["cleanup", "-s", "--prune=all"];
const AUTOREMOVE: &[&str] = &["autoremove"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Formula,
    Cask,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Formula => "formula",
            Self::Cask => "cask",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub name: String,
    pub kind: Kind,
    pub installed: String,
    pub available: String,
    pub description: String,
    pub outdated: bool,
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::dates::since_2001_option")]
    pub last_used: Option<i64>,
    /// False when Homebrew installed it only as another package's dependency.
    pub installed_on_request: bool,
    /// A dependency nothing installed needs any more (`brew autoremove`
    /// would take it).
    pub orphaned: bool,
    /// Older versions still in the Cellar, which `brew cleanup` removes.
    pub old_versions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_version_bytes: Option<i64>,
    /// Runtime dependencies from the install receipt, as full names.
    pub dependencies: Vec<String>,
}

impl Package {
    pub fn new(name: &str, kind: Kind, installed: &str) -> Self {
        Self {
            name: name.into(),
            kind,
            installed: installed.into(),
            available: installed.into(),
            description: String::new(),
            outdated: false,
            pinned: false,
            bytes: None,
            last_used: None,
            installed_on_request: true,
            orphaned: false,
            old_versions: Vec::new(),
            old_version_bytes: None,
            dependencies: Vec::new(),
        }
    }

    /// "formula:node": a formula and a cask can share a name.
    pub fn id(&self) -> String {
        format!("{}:{}", self.kind.word(), self.name)
    }

    /// "node" for "node", "same" for "team/tap/same".
    pub fn token(&self) -> &str {
        paths::name(&self.name)
    }

    fn short_id(&self) -> String {
        format!("{}:{}", self.kind.word(), self.token())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Name,
    /// Largest first.
    Size,
    OldestUse,
    NewestUse,
}

/// In order, with what isn't known last.
pub fn sort(packages: &mut [Package], order: Sort) {
    packages.sort_by(|a, b| {
        let first = match order {
            Sort::Name => std::cmp::Ordering::Equal,
            Sort::Size => b.bytes.unwrap_or(-1).cmp(&a.bytes.unwrap_or(-1)),
            Sort::OldestUse => a.last_used.unwrap_or(i64::MAX).cmp(&b.last_used.unwrap_or(i64::MAX)),
            Sort::NewestUse => b.last_used.unwrap_or(i64::MIN).cmp(&a.last_used.unwrap_or(i64::MIN)),
        };
        first.then_with(|| natural(&a.name, &b.name)).then_with(|| a.id().cmp(&b.id()))
    });
}

/// Packages no other installed package needs (`brew leaves`), by id.
pub fn leaves(packages: &[Package]) -> HashSet<String> {
    let needed = needed(packages);
    let is_leaf = |p: &&Package| !needed.contains(p.name.as_str()) && !needed.contains(p.token());
    packages.iter().filter(is_leaf).map(Package::id).collect()
}

fn needed(packages: &[Package]) -> HashSet<&str> {
    packages.iter().flat_map(|p| &p.dependencies).flat_map(|d| [d.as_str(), paths::name(d)]).collect()
}

/// Fresh receipts, keeping what was already known about packages whose
/// installed version hasn't changed.
pub fn merge(fresh: Vec<Package>, previous: &[Package]) -> Vec<Package> {
    let known: HashMap<String, &Package> = previous.iter().rev().map(|p| (p.id(), p)).collect();
    fresh
        .into_iter()
        .map(|mut package| {
            let Some(old) = known.get(&package.id()) else { return package };
            if package.description.is_empty() {
                package.description.clone_from(&old.description);
            }
            package.bytes = old.bytes;
            package.last_used = old.last_used;
            if package.old_versions == old.old_versions {
                package.old_version_bytes = old.old_version_bytes;
            }
            if package.installed == old.installed {
                package.available.clone_from(&old.available);
                package.outdated = old.outdated;
                if package.kind == Kind::Cask {
                    package.pinned = old.pinned;
                }
            }
            package
        })
        .collect()
}

/// Marks what has an update; everything else is current.
pub fn apply_updates(updates: &HashMap<String, Update>, packages: &mut [Package]) {
    for package in packages {
        let update = updates.get(&package.id()).or_else(|| updates.get(&package.short_id()));
        package.outdated = update.is_some();
        package.available = update.map_or_else(|| package.installed.clone(), |u| u.available.clone());
        if package.kind == Kind::Formula {
            package.pinned |= update.is_some_and(|u| u.pinned);
        }
    }
}

/// Descriptions from `brew info`, which install receipts don't carry.
pub fn apply_details(details: &[Package], packages: &mut [Package]) {
    let by_id: HashMap<String, &Package> = details.iter().rev().map(|p| (p.id(), p)).collect();
    let by_token: HashMap<String, &Package> = details.iter().rev().map(|p| (p.short_id(), p)).collect();
    for package in packages {
        let Some(detail) = by_id.get(&package.id()).or_else(|| by_token.get(&package.short_id())) else { continue };
        if !detail.description.is_empty() {
            package.description.clone_from(&detail.description);
        }
        if package.kind == Kind::Formula {
            package.pinned = detail.pinned;
        }
    }
}

/// Sizes from the disk index and, on macOS, last use from Spotlight.
pub fn measure(packages: &mut [Package], prefix: &str, reader: Option<&Reader>) {
    let size = |path: &str| reader?.size(path);
    // None unless every part is known.
    let total = |sizes: Vec<Option<i64>>| sizes.into_iter().sum::<Option<i64>>();
    for package in packages {
        let area = if package.kind == Kind::Formula { "Cellar" } else { "Caskroom" };
        let storage = join(&join(prefix, area), package.token());
        let apps = if package.kind == Kind::Cask { linked_apps(&storage) } else { Vec::new() };
        let mut roots = vec![storage.clone()];
        for app in &apps {
            if !roots.iter().any(|r| r == app || paths::is_inside(app, r)) {
                roots.push(app.clone());
            }
        }
        package.bytes = total(roots.iter().map(|r| size(r)).collect());
        let old: Vec<Option<i64>> = package.old_versions.iter().map(|v| size(&join(&storage, v))).collect();
        package.old_version_bytes = if old.is_empty() { None } else { total(old) };
        package.last_used = apps.iter().filter_map(|a| last_used(a)).max();
    }
}

#[cfg(target_os = "macos")]
use crate::apps::last_used;
#[cfg(not(target_os = "macos"))]
fn last_used(_app: &str) -> Option<i64> {
    None
}

/// One Homebrew installation.
#[derive(Debug, Clone)]
pub struct Homebrew {
    pub executable: String,
    /// Cellar and Caskroom live directly under it.
    pub prefix: String,
    pub cancel: CancelFlag,
}

impl Homebrew {
    pub fn find() -> Option<Self> {
        let own = join(paths::home(), ".linuxbrew/bin/brew");
        let places = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew", "/home/linuxbrew/.linuxbrew/bin/brew", &own];
        // With a slash in it, only that exact file is looked at.
        let executable = places.iter().find_map(|p| environment::locate(p, ""))?;
        let prefix = paths::parent(paths::parent(&executable)?)?.to_owned();
        Some(Self { executable, prefix, cancel: CancelFlag::new() })
    }

    fn run(&self, arguments: &[&str], minutes: u64) -> Result<Output> {
        let run = Run::new(&self.executable, arguments.iter().copied()).timeout(Duration::from_secs(minutes * 60));
        run.cancel(&self.cancel).output().map_err(|e| Error::other(e.to_string()))
    }

    fn ask(&self, arguments: &[&str], minutes: u64) -> Result<Output> {
        let output = self.run(arguments, minutes)?;
        if output.succeeded() {
            return Ok(output);
        }
        let detail = output.tail();
        Err(Error::other(if detail.is_empty() {
            format!("brew exited with status {}.", output.status)
        } else {
            detail
        }))
    }

    /// What's installed, without starting `brew`: the saved list, brought up
    /// to date from the receipts when anything changed.
    pub fn packages(&self, reader: Option<&Reader>) -> Vec<Package> {
        let saved = Saved::load(&self.prefix, &saved::inventory_file());
        let current = fingerprint(&self.prefix);
        let mut packages = match saved {
            Some(saved) if saved.fingerprint == current => saved.packages,
            saved => merge(inventory(&self.prefix), saved.as_ref().map_or(&[], |s| &s.packages)),
        };
        measure(&mut packages, &self.prefix, reader);
        packages
    }

    /// Asks Homebrew what has an update, `update` first fetching its list of
    /// new versions, and saves the answer.
    pub fn check(&self, packages: &mut [Package], update: bool) -> Result<()> {
        if update {
            self.ask(&["update"], 5)?;
        }
        let outdated = self.ask(&["outdated", "--json=v2"], 1)?;
        apply_updates(&parse_outdated(&outdated.stdout)?, packages);
        if packages.iter().any(|p| p.description.is_empty()) {
            // Only descriptions: the rest stands without them.
            let details = self.ask(&["info", "--json=v2", "--installed"], 2).and_then(|o| parse(&o.stdout));
            if let Ok(details) = details {
                apply_details(&details, packages);
            }
        }
        let saved = Saved::new(&self.prefix, fingerprint(&self.prefix), packages.to_vec());
        saved.save(&saved::inventory_file())
    }

    /// What `autoremove` and both kinds of `cleanup` would take, from
    /// Homebrew's own dry runs. Saved, for the suggestion's figure.
    pub fn extras(&self) -> Result<Extras> {
        let preview = |arguments: &[&str]| {
            self.ask(&[arguments, &["--dry-run"]].concat(), 2)
                .map(|o| o.text())
                .map_err(|e| Error::other(format!("Couldn't ask Homebrew what it can clean up: {e}")))
        };
        let extras = Extras {
            version: saved::VERSION,
            prefix: self.prefix.clone(),
            date: unix_now(),
            orphans: Some(parse_autoremove(&preview(AUTOREMOVE)?)),
            old_versions: Some(parse_cleanup(&preview(CLEANUP)?)),
            full_cleanup: Some(parse_cleanup(&preview(CLEANUP_WITH_DOWNLOADS)?)),
        };
        extras.save(&saved::extras_file())?;
        Ok(extras)
    }

    /// What the last `extras` found.
    pub fn saved_extras(&self) -> Option<Extras> {
        Extras::load(&self.prefix, &saved::extras_file())
    }

    /// Background services Homebrew started or could start.
    pub fn services(&self) -> Result<Vec<Service>> {
        parse_services(&self.ask(&["services", "list", "--json"], 1)?.stdout)
    }

    /// Upgrades one package. Whoever calls this has asked a person.
    pub fn upgrade(&self, package: &Package) -> std::result::Result<String, Failure> {
        self.change("upgrade", package).map(|()| format!("{} updated.", package.name))
    }

    /// Uninstalls one package. Whoever calls this has asked a person.
    pub fn uninstall(&self, package: &Package) -> std::result::Result<String, Failure> {
        self.change("uninstall", package).map(|()| format!("{} uninstalled.", package.name))
    }

    fn change(&self, verb: &str, package: &Package) -> std::result::Result<(), Failure> {
        let arguments = arguments(verb, package);
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let output = self.run(&arguments, 30).map_err(|e| Failure::new(e.to_string()))?;
        if output.succeeded() { Ok(()) } else { Err(failure(&both(&output), verb, package)) }
    }

    /// Uninstalls dependencies nothing needs. Whoever calls this has asked a
    /// person.
    pub fn remove_orphans(&self) -> std::result::Result<String, Failure> {
        let removed = parse_autoremove(&self.clean(AUTOREMOVE)?);
        Ok(match removed.len() {
            0 => "There were no unneeded dependencies to remove.".into(),
            1 => "Removed 1 unneeded dependency.".into(),
            count => format!("Removed {count} unneeded dependencies."),
        })
    }

    /// Removes old versions, and with `downloads` everything Homebrew
    /// downloaded. Whoever calls this has asked a person.
    pub fn clean_up(&self, downloads: bool) -> std::result::Result<String, Failure> {
        let output = self.clean(if downloads { CLEANUP_WITH_DOWNLOADS } else { CLEANUP })?;
        let freed = parse_cleanup(&output).bytes;
        Ok(if freed > 0 {
            format!("Freed about {}.", crate::format::bytes(freed))
        } else {
            "There was nothing to clean up.".into()
        })
    }

    fn clean(&self, arguments: &[&str]) -> std::result::Result<String, Failure> {
        let output = self.run(arguments, 30).map_err(|e| Failure::new(e.to_string()))?;
        // What the saved previews listed is gone, all or in part.
        let _ = forget_previews(&saved::extras_file());
        if output.succeeded() {
            Ok(output.text())
        } else {
            Err(extras_failure(&both(&output), &format!("brew {}", arguments.join(" "))))
        }
    }
}

fn both(output: &Output) -> String {
    format!("{}\n{}", output.errors(), output.text())
}

pub fn arguments(verb: &str, package: &Package) -> Vec<String> {
    vec![verb.into(), format!("--{}", package.kind.word()), "--".into(), package.name.clone()]
}

/// What the suggestion for the Homebrew at `prefix` would free, once
/// `extras` has asked.
pub fn known_cleanup(prefix: &str) -> Option<i64> {
    Some(Extras::load(prefix, &saved::extras_file())?.full_cleanup?.bytes)
}

/// After a cleanup command ran from somewhere else: if it was Homebrew's,
/// the saved previews no longer hold.
pub fn after_command(command: &str) {
    if command.starts_with("brew cleanup") {
        let _ = forget_previews(&saved::extras_file());
    }
}
