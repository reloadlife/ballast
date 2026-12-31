//! Known vulnerabilities in installed packages. The packages are listed
//! without going online; checking them sends their names and versions to
//! OSV, so it happens only when a person has just said yes to that.

mod inventory;
mod lockfiles;
mod origins;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use crate::command::Run;
use crate::sync::{CancelFlag, unix_now};
use crate::{Error, Result};

pub use inventory::Inventory;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum Ecosystem {
    Homebrew,
    #[serde(rename = "npm")]
    Npm,
    PyPI,
    #[serde(rename = "crates.io")]
    Cargo,
    Go,
    RubyGems,
}

impl Ecosystem {
    pub const ALL: [Self; 6] = [Self::Homebrew, Self::Npm, Self::PyPI, Self::Cargo, Self::Go, Self::RubyGems];

    /// OSV's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Homebrew => "Homebrew",
            Self::Npm => "npm",
            Self::PyPI => "PyPI",
            Self::Cargo => "crates.io",
            Self::Go => "Go",
            Self::RubyGems => "RubyGems",
        }
    }

    /// What usually brings the fix.
    pub fn upgrade(self) -> &'static str {
        match self {
            Self::Homebrew => "brew upgrade",
            Self::Npm => "npm update / bun update",
            Self::PyPI => "pip install -U / uv sync --upgrade",
            Self::Cargo => "cargo update",
            Self::Go => "go get -u",
            Self::RubyGems => "bundle update / gem update",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub ecosystem: Ecosystem,
    pub name: String,
    pub version: String,
    /// Where it was found ("Global npm", a project's name). Never sent.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub package: Package,
    pub advisory: String,
}

impl Match {
    pub fn url(&self) -> String {
        format!("https://osv.dev/vulnerability/{}", self.advisory)
    }
}

#[derive(Debug, Clone)]
pub struct Report {
    pub checked: usize,
    pub excluded: usize,
    pub matches: Vec<Match>,
    /// Unix seconds.
    pub date: i64,
}

/// Asks OSV about every package. Whoever calls this has a person's yes to
/// sending names and versions, given for this one check.
pub fn check(inventory: &Inventory, cancel: &CancelFlag) -> Result<Report> {
    check_with(inventory, cancel, |body| request(body, cancel))
}

/// An answer that's missing anything is an error: "nothing found" is only
/// said when every package got an answer.
fn check_with(inventory: &Inventory, cancel: &CancelFlag, send: impl Fn(Vec<u8>) -> Result<Vec<u8>>) -> Result<Report> {
    let mut matches = BTreeMap::new();
    for batch in inventory.packages.chunks(100) {
        let mut pending: Vec<(&Package, Option<String>)> = batch.iter().map(|p| (p, None)).collect();
        for page in 0.. {
            if pending.is_empty() {
                break;
            }
            if cancel.is_set() {
                return Err(Error::Cancelled);
            }
            if page == 20 {
                return Err(Error::other("OSV returned too many pages. The check is incomplete; try again later."));
            }
            let queries: Vec<Value> = pending
                .iter()
                .map(|(package, token)| {
                    let mut query = json!({
                        "package": {"name": package.name, "ecosystem": package.ecosystem.name()},
                        "version": package.version,
                    });
                    if let Some(token) = token {
                        query["page_token"] = token.as_str().into();
                    }
                    query
                })
                .collect();
            let answer = send(json!({ "queries": queries }).to_string().into_bytes())?;
            let answer: Value = serde_json::from_slice(&answer).unwrap_or_default();
            let results = answer["results"].as_array().filter(|r| r.len() == pending.len());
            let results = results
                .ok_or_else(|| Error::other("OSV returned an incomplete response. No clean result can be reported."))?;
            let mut next = Vec::new();
            for ((package, _), result) in pending.into_iter().zip(results) {
                for advisory in result["vulns"].as_array().into_iter().flatten() {
                    let id = advisory["id"].as_str().filter(|id| !id.is_empty());
                    let id = id.ok_or_else(|| Error::other("OSV returned an invalid advisory."))?;
                    let key = (package.ecosystem.name(), package.name.clone(), package.version.clone(), id.to_owned());
                    matches.insert(key, Match { package: package.clone(), advisory: id.to_owned() });
                }
                if let Some(token) = result["next_page_token"].as_str().filter(|t| !t.is_empty()) {
                    next.push((package, Some(token.to_owned())));
                }
            }
            pending = next;
        }
    }
    Ok(Report {
        checked: inventory.packages.len(),
        excluded: inventory.excluded,
        matches: matches.into_values().collect(),
        date: unix_now(),
    })
}

/// Through the system's own curl, which knows its certificates and proxies.
fn request(body: Vec<u8>, cancel: &CancelFlag) -> Result<Vec<u8>> {
    let curl = if cfg!(target_os = "macos") { "/usr/bin/curl" } else { "curl" };
    // -q comes first: no one's .curlrc adds headers or a log.
    let arguments = [
        "-q",
        "--silent",
        "--show-error",
        "--fail",
        "--proto",
        "=https",
        "--max-time",
        "30",
        "--header",
        "Content-Type: application/json",
        "--data-binary",
        "@-",
        "https://api.osv.dev/v1/querybatch",
    ];
    let run = Run::new(curl, arguments).input(body).limit(16_000_000).timeout(Duration::from_secs(40)).cancel(cancel);
    let output = run.output().map_err(|e| Error::other(e.to_string()))?;
    if !output.succeeded() {
        let detail = output.tail();
        return Err(Error::other(format!(
            "OSV could not complete the request. The vulnerability check is incomplete. {detail}"
        )));
    }
    if output.truncated {
        return Err(Error::other("OSV response exceeded the size limit."));
    }
    Ok(output.stdout)
}
