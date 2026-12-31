//! Installed packages, read from what package managers leave on disk. No
//! tool is started and nothing goes online.

use std::collections::{BTreeMap, HashSet};

use serde_json::Value;

use super::lockfiles::LOCKFILES;
use super::origins::{NPM, Origins, is_on};
use super::{Ecosystem, Package};
use crate::paths::{self, join};
use crate::{Error, Result};

const HOMEBREW: [&str; 3] = ["/opt/homebrew", "/usr/local", "/home/linuxbrew/.linuxbrew"];

/// Where people keep projects, inside their home folder.
const PROJECTS: [&str; 7] = ["projects", "Projects", "Developer", "Code", "src", "workspace", "repos"];

/// Holds what others wrote, or what a build made.
const SKIPPED: [&str; 8] = ["node_modules", "DerivedData", "target", "dist", "build", "venv", "__pycache__", "Pods"];

const MOST_LOCKFILES: usize = 80;
const DEEPEST: usize = 3;

#[derive(Debug, Clone, Default)]
pub struct Inventory {
    pub packages: Vec<Package>,
    /// Installed, but nothing OSV could know.
    pub excluded: usize,
}

/// Each package once, in order.
#[derive(Default)]
struct Found {
    packages: BTreeMap<(&'static str, String, String), Package>,
    excluded: usize,
}

impl Found {
    fn add(&mut self, ecosystem: Ecosystem, name: &str, version: &str, source: &str) {
        if name.is_empty() || version.is_empty() {
            return;
        }
        let key = (ecosystem.name(), name.to_owned(), version.to_owned());
        let package = || Package { ecosystem, name: name.into(), version: version.into(), source: source.into() };
        self.packages.entry(key).or_insert_with(package);
    }
}

impl Inventory {
    /// Everything installed for this account, and what the lockfiles in the
    /// usual project folders and `more` pin.
    pub fn read(home: &str, more: &[String]) -> Result<Self> {
        let prefixes = HOMEBREW.map(String::from);
        let origins = Origins::read(home, &prefixes, &|name| std::env::var(name).ok());
        Self::read_from(home, &prefixes, more, &origins)
    }

    pub(super) fn read_from(home: &str, prefixes: &[String], more: &[String], origins: &Origins) -> Result<Self> {
        let mut found = Found::default();
        for prefix in prefixes {
            homebrew(prefix, &mut found);
        }
        node(home, prefixes, origins, &mut found);
        python(home, prefixes, origins, &mut found);
        cargo(home, origins, &mut found);
        ruby(home, prefixes, origins, &mut found);
        projects(PROJECTS.iter().map(|p| join(home, p)).chain(more.iter().cloned()), origins, &mut found);
        if found.packages.is_empty() && found.excluded == 0 {
            return Err(Error::other(
                "No supported packages were found in Homebrew, npm, PyPI, Cargo, Go, or RubyGems.",
            ));
        }
        Ok(Self { packages: found.packages.into_values().collect(), excluded: found.excluded })
    }

    /// Ecosystems with packages in them, and how many.
    pub fn counts(&self) -> Vec<(Ecosystem, usize)> {
        let count = |e| self.packages.iter().filter(|p| p.ecosystem == e).count();
        Ecosystem::ALL.into_iter().map(|e| (e, count(e))).filter(|(_, count)| *count > 0).collect()
    }
}

fn text(path: &str, limit: u64) -> Option<String> {
    let path = paths::native(path);
    let info = std::fs::metadata(&path).ok().filter(|i| i.is_file() && i.len() < limit)?;
    let mut text = String::with_capacity(info.len() as usize);
    std::io::Read::read_to_string(&mut std::fs::File::open(path).ok()?, &mut text).ok()?;
    Some(text)
}

fn json(path: &str, limit: u64) -> Option<Value> {
    serde_json::from_str(&text(path, limit)?).ok()
}

/// Names in a folder that aren't hidden.
fn visible(folder: &str) -> impl Iterator<Item = String> {
    paths::names_in(folder).into_iter().filter(|n| !n.starts_with('.'))
}

/// Real folders, not links to them.
fn folders(folder: &str) -> Vec<String> {
    let is_folder =
        |name: &String| std::fs::symlink_metadata(paths::native(&join(folder, name))).is_ok_and(|i| i.is_dir());
    visible(folder).filter(is_folder).collect()
}

fn homebrew(prefix: &str, found: &mut Found) {
    let cellar = join(prefix, "Cellar");
    for formula in folders(&cellar) {
        for version in folders(&join(&cellar, &formula)) {
            let receipt = json(&join(&cellar, &format!("{formula}/{version}/INSTALL_RECEIPT.json")), 1_000_000);
            if receipt.is_some_and(|r| is_core(&version, &r)) {
                found.add(Ecosystem::Homebrew, &formula, &version, "Homebrew");
            } else {
                found.excluded += 1;
            }
        }
    }
    found.excluded += folders(&join(prefix, "Caskroom")).len();
}

/// A released version from Homebrew's own collection: a tap's package with
/// the same name is something else.
pub(super) fn is_core(version: &str, receipt: &Value) -> bool {
    let source = &receipt["source"];
    source["tap"] == "homebrew/core" && source["spec"] == "stable" && !version.starts_with("HEAD")
}

fn node(home: &str, prefixes: &[String], origins: &Origins, found: &mut Found) {
    let mut roots: Vec<(String, String)> =
        prefixes.iter().map(|p| (join(p, "lib/node_modules"), "Global npm".into())).collect();
    for folder in [".npm-global/lib/node_modules", "AppData/Roaming/npm/node_modules"] {
        roots.push((join(home, folder), "Global npm".into()));
    }
    roots.push((join(home, ".bun/install/global/node_modules"), "Global bun".into()));
    let nvm = join(home, ".nvm/versions/node");
    for version in visible(&nvm).take(8) {
        roots.push((join(&nvm, &format!("{version}/lib/node_modules")), format!("Global nvm ({version})")));
    }
    for (root, source) in roots {
        for name in visible(&root) {
            let folder = join(&root, &name);
            let packages = if name.starts_with('@') {
                visible(&folder).map(|n| join(&folder, &n)).collect()
            } else {
                vec![folder]
            };
            for folder in packages {
                let Some(package) = json(&join(&folder, "package.json"), 256_000) else { continue };
                let name = package["name"].as_str().unwrap_or("");
                // A link is to someone's own working copy.
                let is_link = std::fs::symlink_metadata(paths::native(&folder)).is_ok_and(|i| i.is_symlink());
                if is_link || !is_published(&package) || !origins.is_public_npm(name) {
                    found.excluded += 1;
                } else {
                    found.add(Ecosystem::Npm, name, package["version"].as_str().unwrap_or(""), &source);
                }
            }
        }
    }
}

/// Nothing in its package.json says it isn't for everyone.
fn is_published(package: &Value) -> bool {
    let settings = &package["publishConfig"];
    // Some settings name a registry for one scope: "@acme:registry".
    let registries = settings.as_object().into_iter().flatten().filter(|(key, _)| key.ends_with("registry"));
    let from = registries.map(|(_, url)| url).chain([&package["_resolved"]]).filter(|url| !url.is_null());
    package["private"] != true
        && package["license"] != "UNLICENSED"
        && settings["access"] != "restricted"
        && from.into_iter().all(|url| url.as_str().is_some_and(|url| is_on(url, &NPM)))
}

fn python(home: &str, prefixes: &[String], origins: &Origins, found: &mut Found) {
    // `<lib>/python3.12/site-packages`
    let mut libraries: Vec<(String, String)> = prefixes.iter().map(|p| (join(p, "lib"), "Python".to_owned())).collect();
    libraries.push((join(home, ".local/lib"), "User Python".into()));
    for (tools, kind) in [(".local/pipx/venvs", "pipx"), (".local/share/uv/tools", "uv tool")] {
        let tools = join(home, tools);
        for tool in visible(&tools).take(40) {
            libraries.push((join(&tools, &format!("{tool}/lib")), format!("{kind}: {tool}")));
        }
    }
    let mut sites = Vec::new();
    for (library, source) in libraries {
        for version in visible(&library).filter(|n| n.starts_with("python")) {
            sites.push((join(&library, &format!("{version}/site-packages")), format!("{source} ({version})")));
        }
    }
    let windows = join(home, "AppData/Local/Programs/Python");
    for version in visible(&windows) {
        sites.push((join(&windows, &format!("{version}/Lib/site-packages")), format!("Python ({version})")));
    }
    for (site, source) in sites {
        for name in visible(&site).filter(|n| n.ends_with(".dist-info")) {
            // Installed from a folder, a file or a repository.
            if origins.python || paths::exists(&join(&site, &format!("{name}/direct_url.json"))) {
                found.excluded += 1;
                continue;
            }
            let Some(metadata) = text(&join(&site, &format!("{name}/METADATA")), 4_000_000) else { continue };
            // The headers end at the first empty line.
            let field = |key: &str| {
                metadata.lines().take_while(|l| !l.is_empty()).find_map(|l| l.strip_prefix(key)).unwrap_or("").trim()
            };
            found.add(Ecosystem::PyPI, field("Name: "), field("Version: "), &source);
        }
    }
}

/// "ripgrep 14.1.1 (registry+https://github.com/rust-lang/crates.io-index)"
fn cargo(home: &str, origins: &Origins, found: &mut Found) {
    let Some(record) = json(&join(home, ".cargo/.crates2.json"), 2_000_000) else { return };
    for key in record["installs"].as_object().into_iter().flat_map(|i| i.keys()) {
        let mut parts = key.split(' ');
        let (name, version, source) = (parts.next(), parts.next(), parts.next().unwrap_or(""));
        // Installed from someone's own folder or repository otherwise.
        if source.contains("github.com/rust-lang/crates.io-index") && !origins.cargo {
            found.add(Ecosystem::Cargo, name.unwrap_or(""), version.unwrap_or(""), "Global cargo");
        } else {
            found.excluded += 1;
        }
    }
}

fn ruby(home: &str, prefixes: &[String], origins: &Origins, found: &mut Found) {
    let roots = prefixes.iter().map(|p| join(p, "lib/ruby/gems")).chain([join(home, ".gem/ruby")]);
    for root in roots {
        for version in visible(&root) {
            for file in visible(&join(&root, &format!("{version}/specifications"))) {
                let gem = file.strip_suffix(".gemspec").and_then(|stem| stem.rsplit_once('-'));
                if let Some((name, version)) = gem.filter(|(_, v)| v.starts_with(|c: char| c.is_ascii_digit())) {
                    if origins.ruby {
                        found.excluded += 1;
                    } else {
                        found.add(Ecosystem::RubyGems, name, version, "Global RubyGems");
                    }
                }
            }
        }
    }
}

/// Lockfiles up to three folders down. Folder names are listed, no more.
fn projects(roots: impl Iterator<Item = String>, origins: &Origins, found: &mut Found) {
    let mut seen = HashSet::new();
    let mut left = MOST_LOCKFILES;
    for root in roots {
        // "projects" and "Projects" are one folder on most Macs.
        let root = paths::canonical(&root);
        if seen.insert(root.clone()) {
            walk(&root, 0, &mut left, origins, found);
        }
    }
}

fn walk(folder: &str, depth: usize, left: &mut usize, origins: &Origins, found: &mut Found) {
    let names = paths::names_in(folder);
    for lockfile in LOCKFILES.iter().filter(|l| names.iter().any(|n| n == l.name)) {
        if *left == 0 {
            return;
        }
        *left -= 1;
        let Some(text) = text(&join(folder, lockfile.name), lockfile.limit) else { continue };
        let pins = (lockfile.read)(&text, origins);
        found.excluded += pins.excluded;
        for (name, version) in pins.packages {
            found.add(lockfile.ecosystem, &name, &version, paths::name(folder));
        }
    }
    if depth == DEEPEST {
        return;
    }
    for name in names.iter().filter(|n| !n.starts_with('.') && !SKIPPED.contains(&n.as_str())) {
        let child = join(folder, name);
        if *left > 0 && std::fs::symlink_metadata(paths::native(&child)).is_ok_and(|i| i.is_dir()) {
            walk(&child, depth + 1, left, origins, found);
        }
    }
}
