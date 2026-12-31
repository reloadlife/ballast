//! Reading the packages a project's lockfiles pin.
//!
//! Only packages clearly from the public registries are listed.

use std::collections::HashSet;

use serde_json::Value;

use super::Ecosystem::{self, Cargo, Go, Npm, PyPI, RubyGems};
use super::origins::{NPM, Origins, PYPI, RUBYGEMS, is_on};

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

    fn exclude_all(&mut self) {
        self.excluded += self.packages.len();
        self.packages.clear();
    }
}

pub(super) struct Lockfile {
    pub name: &'static str,
    pub ecosystem: Ecosystem,
    /// Bigger ones aren't read.
    pub limit: u64,
    pub read: fn(&str, &Origins) -> Pins,
}

pub(super) const LOCKFILES: [Lockfile; 5] = [
    Lockfile { name: "package-lock.json", ecosystem: Npm, limit: 8_000_000, read: package_lock },
    Lockfile { name: "requirements.txt", ecosystem: PyPI, limit: 1_000_000, read: requirements },
    Lockfile { name: "Cargo.lock", ecosystem: Cargo, limit: 4_000_000, read: cargo_lock },
    Lockfile { name: "go.mod", ecosystem: Go, limit: 1_000_000, read: go_mod },
    Lockfile { name: "Gemfile.lock", ecosystem: RubyGems, limit: 2_000_000, read: gemfile_lock },
];

pub(super) fn package_lock(text: &str, origins: &Origins) -> Pins {
    let mut pins = Pins::default();
    let Ok(lock) = serde_json::from_str::<Value>(text) else { return pins };
    let mut add = |name: &str, entry: &Value| {
        let Some(version) = entry["version"].as_str() else { return };
        // Missing for bundled packages and in lockfiles told to leave it out:
        // then nothing says where it's from.
        let is_public = entry["resolved"].as_str().is_some_and(|from| is_on(from, &NPM));
        if is_public && origins.is_public_npm(name) {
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

pub(super) fn requirements(text: &str, origins: &Origins) -> Pins {
    let mut pins = Pins::default();
    // An index of someone's own can hold any of the names, and another file
    // can name one.
    let mut is_public = !origins.python;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('-') {
            is_public &= is_harmless(line);
            continue;
        }
        let Some((name, version)) = line.split_once("==") else { continue };
        // "name[extra] == 1.0 ; python_version > '3'"
        let name = name.split('[').next().unwrap_or("").trim();
        let version = version.trim_start_matches('=').trim_start();
        pins.add(name, version.split([';', ' ', '\\', ',']).next().unwrap_or(""));
    }
    if !is_public {
        pins.exclude_all();
    }
    pins
}

/// An option that says nothing about where packages come from.
fn is_harmless(line: &str) -> bool {
    let (option, value) = line.split_once(['=', ' ']).unwrap_or((line, ""));
    match option {
        "-i" | "--index-url" | "--extra-index-url" => is_on(value, &PYPI),
        "--hash" | "-e" | "--editable" | "--no-binary" | "--only-binary" | "--prefer-binary" | "--require-hashes"
        | "--pre" => true,
        _ => false,
    }
}

pub(super) fn cargo_lock(text: &str, origins: &Origins) -> Pins {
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
    if origins.cargo {
        pins.exclude_all();
    }
    pins
}

pub(super) fn go_mod(text: &str, origins: &Origins) -> Pins {
    let mut pins = Pins::default();
    let mut required = Vec::new();
    let mut replaced = HashSet::new();
    // "require", inside its parentheses.
    let mut block = "";
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        if line == ")" {
            block = "";
            continue;
        }
        let (directive, rest) =
            if block.is_empty() { line.split_once([' ', '\t', '(']).unwrap_or((line, "")) } else { (block, line) };
        if block.is_empty() && line.ends_with('(') {
            block = directive;
            continue;
        }
        let mut parts = rest.split_whitespace();
        match (directive, parts.next(), parts.next()) {
            ("require", Some(module), Some(version)) => required.push((module, version)),
            // Something else is built in its place.
            ("replace", Some(module), _) => drop(replaced.insert(module)),
            _ => {}
        }
    }
    for (module, version) in required {
        if origins.is_public_go(module) && !replaced.contains(module) {
            pins.add(module, version.strip_prefix('v').unwrap_or(version));
        } else {
            pins.excluded += 1;
        }
    }
    pins
}

pub(super) fn gemfile_lock(text: &str, origins: &Origins) -> Pins {
    let mut pins = Pins::default();
    let (mut is_public, mut in_specs) = (false, false);
    let mut remotes = 0;
    for line in text.lines() {
        if !line.starts_with(' ') {
            // "GEM", "GIT", "PATH": each with its own remote.
            (is_public, in_specs, remotes) = (false, false, 0);
        } else if let Some(remote) = line.strip_prefix("  remote: ") {
            // With more than one, a gem could be from any of them.
            is_public = is_on(remote, &RUBYGEMS) && (remotes == 0 || is_public) && !origins.ruby;
            remotes += 1;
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
