//! Reading the packages a project's lockfiles pin.
//!
//! Only packages from the public registries are listed: OSV knows no others,
//! and a private package's name is nobody else's business.

use serde_json::Value;

use super::Ecosystem::{self, Cargo, Go, Npm, PyPI, RubyGems};

/// Names and versions, and how many were left out.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Pins {
    pub packages: Vec<(String, String)>,
    pub excluded: usize,
}

impl Pins {
    fn add(&mut self, name: &str, version: &str) {
        if !name.is_empty() && !version.is_empty() {
            self.packages.push((name.to_owned(), version.to_owned()));
        }
    }
}

pub(super) struct Lockfile {
    pub name: &'static str,
    pub ecosystem: Ecosystem,
    /// Bigger ones aren't read.
    pub limit: u64,
    pub read: fn(&str) -> Pins,
}

pub(super) const LOCKFILES: [Lockfile; 5] = [
    Lockfile { name: "package-lock.json", ecosystem: Npm, limit: 8_000_000, read: package_lock },
    Lockfile { name: "requirements.txt", ecosystem: PyPI, limit: 1_000_000, read: requirements },
    Lockfile { name: "Cargo.lock", ecosystem: Cargo, limit: 4_000_000, read: cargo_lock },
    Lockfile { name: "go.mod", ecosystem: Go, limit: 1_000_000, read: go_mod },
    Lockfile { name: "Gemfile.lock", ecosystem: RubyGems, limit: 2_000_000, read: gemfile_lock },
];

pub(super) fn package_lock(text: &str) -> Pins {
    let mut pins = Pins::default();
    let Ok(lock) = serde_json::from_str::<Value>(text) else { return pins };
    let mut add = |name: &str, entry: &Value| {
        let Some(version) = entry["version"].as_str() else { return };
        // Missing for bundled packages and in lockfiles told to leave it out.
        let from = entry["resolved"].as_str().unwrap_or("https://registry.npmjs.org/");
        let public = ["https://registry.npmjs.org/", "https://registry.yarnpkg.com/"];
        if public.iter().any(|r| from.starts_with(r)) {
            pins.add(name, version);
        } else {
            pins.excluded += 1;
        }
    };
    let entries = |key: &str| lock[key].as_object().into_iter().flatten();
    if lock["packages"].is_object() {
        // "node_modules/a/node_modules/@scope/b"
        for (path, entry) in entries("packages") {
            if let Some((_, name)) = path.rsplit_once("node_modules/") {
                add(name, entry);
            }
        }
    } else {
        entries("dependencies").for_each(|(name, entry)| add(name, entry));
    }
    pins
}

pub(super) fn requirements(text: &str) -> Pins {
    let mut pins = Pins::default();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((name, version)) = line.split_once("==").filter(|_| !line.starts_with('-')) else { continue };
        // "name[extra] == 1.0 ; python_version > '3'"
        let name = name.split('[').next().unwrap_or("").trim();
        let version = version.trim_start_matches('=').trim_start();
        pins.add(name, version.split([';', ' ', '\\', ',']).next().unwrap_or(""));
    }
    pins
}

pub(super) fn cargo_lock(text: &str) -> Pins {
    let mut pins = Pins::default();
    for package in text.split("[[package]]").skip(1) {
        let value = |key: &str| {
            let start = format!("{key} = \"");
            package.lines().find_map(|l| l.trim().strip_prefix(start.as_str())?.strip_suffix('"')).unwrap_or("")
        };
        let source = value("source");
        if source.contains("github.com/rust-lang/crates.io-index") || source.contains("//index.crates.io/") {
            pins.add(value("name"), value("version"));
        } else if !source.is_empty() {
            pins.excluded += 1;
        }
    }
    pins
}

pub(super) fn go_mod(text: &str) -> Pins {
    let mut pins = Pins::default();
    let mut in_require = false;
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        let required = match line {
            "require (" => {
                in_require = true;
                continue;
            }
            ")" => {
                in_require = false;
                continue;
            }
            _ if in_require => line,
            _ => line.strip_prefix("require ").unwrap_or(""),
        };
        let mut parts = required.split_whitespace();
        if let (Some(module), Some(version)) = (parts.next(), parts.next()) {
            pins.add(module, version.strip_prefix('v').unwrap_or(version));
        }
    }
    pins
}

pub(super) fn gemfile_lock(text: &str) -> Pins {
    let mut pins = Pins::default();
    let (mut is_public, mut in_specs) = (false, false);
    for line in text.lines() {
        if !line.starts_with(' ') {
            // "GEM", "GIT", "PATH": each with its own remote.
            (is_public, in_specs) = (false, false);
        } else if let Some(remote) = line.strip_prefix("  remote: ") {
            is_public = remote.starts_with("https://rubygems.org");
        } else if line == "  specs:" {
            in_specs = true;
        } else if let Some(gem) = line.strip_prefix("    ").filter(|g| in_specs && !g.starts_with(' ')) {
            // "nokogiri (1.16.0-arm64-darwin)"
            let version = gem.split_once('(').and_then(|(name, rest)| Some((name, rest.split_once(')')?.0)));
            let Some((name, version)) = version else { continue };
            if is_public {
                pins.add(name.trim(), version.split('-').next().unwrap_or(""));
            } else {
                pins.excluded += 1;
            }
        }
    }
    pins
}
