//! Reading what `brew` prints: its JSON, its dry runs and its failures.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Kind, Package};
use crate::paths::is_inside;
use crate::text::natural;
use crate::{Error, Result};

/// What a check learned about an installed package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub available: String,
    pub pinned: bool,
}

fn json(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|e| Error::other(format!("Homebrew's answer couldn't be read: {e}")))
}

/// `brew info --json=v2 --installed`. An entry whose shape changed is
/// skipped; an answer without both lists isn't Homebrew's inventory.
pub fn parse(bytes: &[u8]) -> Result<Vec<Package>> {
    let answer = json(bytes)?;
    let (Some(formulae), Some(casks)) = (answer["formulae"].as_array(), answer["casks"].as_array()) else {
        return Err(Error::other("Homebrew returned an unrecognized list of packages."));
    };
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let formulae = formulae.iter().filter_map(|f| {
        let name = text(&f["full_name"]).or_else(|| text(&f["name"]))?;
        let installed = f["installed"].as_array().map_or(&[][..], Vec::as_slice);
        let installed: Vec<&str> = installed.iter().filter_map(|i| i["version"].as_str()).collect();
        let mut package = Package::new(&name, Kind::Formula, &installed.join(", "));
        package.available = text(&f["versions"]["stable"]).unwrap_or_else(|| "HEAD".into());
        package.pinned = f["pinned"].as_bool().unwrap_or(false);
        Some((package, f))
    });
    let casks = casks.iter().filter_map(|c| {
        let name = text(&c["full_token"]).or_else(|| text(&c["token"]))?;
        let mut package = Package::new(&name, Kind::Cask, c["installed"].as_str().unwrap_or("Unknown"));
        package.available = text(&c["version"]).unwrap_or_else(|| "Unknown".into());
        Some((package, c))
    });
    let mut packages: Vec<Package> = formulae
        .chain(casks)
        .map(|(mut package, entry)| {
            package.description = text(&entry["desc"]).unwrap_or_default();
            package.outdated = entry["outdated"].as_bool().unwrap_or(false);
            package
        })
        .collect();
    packages.sort_by(|a, b| natural(&a.name, &b.name));
    Ok(packages)
}

/// `brew outdated --json=v2`, by package id ("formula:node").
pub fn parse_outdated(bytes: &[u8]) -> Result<HashMap<String, Update>> {
    let answer = json(bytes)?;
    let lists = [(Kind::Formula, answer["formulae"].as_array()), (Kind::Cask, answer["casks"].as_array())];
    if lists.iter().all(|(_, list)| list.is_none()) {
        return Err(Error::other("Homebrew returned an unrecognized list of updates."));
    }
    let entries = lists.into_iter().flat_map(|(kind, list)| list.into_iter().flatten().map(move |e| (kind, e)));
    let updates = entries.filter_map(|(kind, entry)| {
        let available = entry["current_version"].as_str().unwrap_or("newer").to_owned();
        let pinned = entry["pinned"].as_bool().unwrap_or(false);
        Some((format!("{}:{}", kind.word(), entry["name"].as_str()?), Update { available, pinned }))
    });
    Ok(updates.collect())
}

/// A service Homebrew can run in the background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    /// "started", "none", "error"…
    pub status: String,
    pub user: Option<String>,
}

/// `brew services list --json`.
pub fn parse_services(bytes: &[u8]) -> Result<Vec<Service>> {
    let answer = json(bytes)?;
    let list = answer.as_array().ok_or_else(|| Error::other("Homebrew returned an unrecognized list of services."))?;
    let service = |entry: &Value| {
        Some(Service {
            name: entry["name"].as_str()?.to_owned(),
            status: entry["status"].as_str().unwrap_or("unknown").to_owned(),
            user: entry["user"].as_str().map(str::to_owned),
        })
    };
    Ok(list.iter().filter_map(service).collect())
}

/// What to tell someone when a change fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    /// To run by hand, when Ballast can't do it itself.
    pub command: Option<String>,
}

impl Failure {
    pub(super) fn new(message: String) -> Self {
        Self { message, command: None }
    }

    /// Some packages (casks with .pkg installers) need `sudo`, and brew runs
    /// here without a terminal to ask for the password in.
    fn password(what: &str, command: &str) -> Self {
        let message = format!(
            "Homebrew needs your administrator password {what}, which it can only ask for in Terminal. Run this command there:"
        );
        Self { message, command: Some(command.into()) }
    }
}

fn needs_password(output: &str) -> bool {
    let output = output.to_lowercase();
    let signs =
        ["sudo", "a terminal is required", "password:", "no tty present", "askpass", "administrator privileges"];
    signs.iter().any(|s| output.contains(s))
}

/// The line that says what went wrong.
fn error(output: &str) -> String {
    let lines = || output.lines().map(uncoloured).filter(|l| !l.is_empty());
    let line = lines().rfind(|l| l.starts_with("Error:")).or_else(|| lines().next_back());
    line.map_or_else(|| "brew exited with an error.".into(), |l| l.chars().take(600).collect())
}

pub fn failure(output: &str, verb: &str, package: &Package) -> Failure {
    let name = &package.name;
    if needs_password(output) {
        let command = format!("brew {verb} --{} {name}", package.kind.word());
        return Failure::password(&format!("to {verb} {name}"), &command);
    }
    Failure::new(format!("Couldn't {verb} {name}. {}", error(output)))
}

/// The same for `autoremove` and `cleanup`.
pub fn extras_failure(output: &str, command: &str) -> Failure {
    if needs_password(output) {
        return Failure::password("for this", command);
    }
    Failure::new(format!("Couldn't run {command}. {}", error(output)))
}

/// A line without terminal colours or surrounding space.
fn uncoloured(line: &str) -> String {
    let mut parts = line.split("\x1b[");
    let mut text = parts.next().unwrap_or("").to_owned();
    for part in parts {
        let end = part.find(|c: char| !c.is_ascii_digit() && c != ';');
        text += match end {
            Some(end) if part[end..].starts_with('m') => &part[end + 1..],
            _ => part,
        };
    }
    text.trim().to_owned()
}

/// Formula names from `brew autoremove`, a dry run or a real one: "==> Would
/// autoremove 2 unneeded formulae:" and one name on each line. No such
/// heading means there's nothing to remove.
pub fn parse_autoremove(output: &str) -> Vec<String> {
    let is_name = |line: &str| !line.is_empty() && line.chars().all(|c| c.is_alphanumeric() || "@+._/-".contains(c));
    let mut names = Vec::new();
    let mut listing = false;
    for line in output.lines().map(uncoloured) {
        if line.starts_with("==>") {
            listing = line.contains("Would autoremove") || line.contains("Autoremoving");
        } else if listing && is_name(&line) {
            names.push(line);
        } else {
            // A real run's "Uninstalling /opt/homebrew/Cellar/…" ends the list.
            listing = false;
        }
    }
    names
}

/// Something `brew cleanup` would remove.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removal {
    pub path: String,
    /// What Homebrew says it takes; None for broken links and empty folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<i64>,
    /// For a folder, how many files are in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<i64>,
}

/// What `brew cleanup` would remove: old versions of installed packages, and
/// downloads in Homebrew's cache.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupPreview {
    pub items: Vec<Removal>,
    /// Homebrew's own total, or the items' sizes added up.
    pub bytes: i64,
}

impl CleanupPreview {
    /// Old versions of installed packages, and then everything else.
    pub fn split(&self, prefix: &str) -> (Vec<&Removal>, Vec<&Removal>) {
        let areas = ["Cellar", "Caskroom"].map(|a| crate::paths::join(prefix, a));
        self.items.iter().partition(|i| areas.iter().any(|a| is_inside(&i.path, a)))
    }
}

/// Reads "Would remove: <path> (4.2MB)" for files, "(12 files, 4.2MB)" for
/// old versions, "Would remove (broken link): <path>" without a size, and
/// the total from "This operation would free approximately 8.7MB of disk
/// space.", which is more exact than adding up rounded sizes.
pub fn parse_cleanup(output: &str) -> CleanupPreview {
    let mut items = Vec::new();
    let mut total = None;
    let item = |path: &str| Removal { path: path.to_owned(), bytes: None, files: None };
    for line in output.lines().map(uncoloured) {
        if let Some(rest) = line.strip_prefix("Would remove: ") {
            let sized = rest.strip_suffix(')').and_then(|r| r.rsplit_once(" (")).and_then(|(path, detail)| {
                let (files, size) = detail.rsplit_once(", ").map_or((None, detail), |(f, s)| (Some(f), s));
                let files = files.and_then(|f| f.strip_suffix(" files")?.replace(',', "").parse().ok());
                Some(Removal { path: path.to_owned(), bytes: Some(parse_size(size)?), files })
            });
            items.push(sized.unwrap_or_else(|| item(rest)));
        } else if let Some((_, path)) = line.strip_prefix("Would remove (").and_then(|rest| rest.split_once("): ")) {
            items.push(item(path));
        } else if let Some((_, rest)) =
            line.split_once("would free approximately ").or_else(|| line.split_once("has freed approximately "))
        {
            total = rest.split_whitespace().next().and_then(parse_size);
        }
    }
    let bytes = total.unwrap_or_else(|| items.iter().filter_map(|i| i.bytes).sum());
    CleanupPreview { items, bytes }
}

/// "4.2MB", "640B", "17.4KB" as Homebrew prints them: decimal units.
pub fn parse_size(text: &str) -> Option<i64> {
    let text = text.trim().to_uppercase();
    let units = [("TB", 1e12), ("GB", 1e9), ("MB", 1e6), ("KB", 1e3), ("B", 1.0)];
    let (number, scale) = units.iter().find_map(|(unit, scale)| Some((text.strip_suffix(unit)?, scale)))?;
    let number: f64 = number.trim().parse().ok().filter(|n: &f64| *n >= 0.0 && n.is_finite())?;
    Some((number * scale).round() as i64)
}
