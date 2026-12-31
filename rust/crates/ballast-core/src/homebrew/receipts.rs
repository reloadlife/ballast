//! What's installed, read from the receipts Homebrew leaves on disk.

use std::collections::BTreeSet;

use serde_json::Value;

use super::{Kind, Package, needed};
use crate::dates::SINCE_2001;
use crate::paths::{self, join};
use crate::text::natural;

const LARGEST_RECEIPT: u64 = 4_000_000;

struct Receipt(Value);

impl Receipt {
    fn read(path: &str) -> Option<Self> {
        let info = std::fs::symlink_metadata(paths::native(path)).ok()?;
        if !info.is_file() || info.len() >= LARGEST_RECEIPT {
            return None;
        }
        let value: Value = serde_json::from_slice(&std::fs::read(paths::native(path)).ok()?).ok()?;
        value.is_object().then_some(Self(value))
    }

    fn time(&self) -> f64 {
        self.0["time"].as_f64().unwrap_or(0.0)
    }

    /// "node", or "team/tools/same" from a tap of someone's own.
    fn full_name(&self, token: &str, core: &str) -> String {
        match self.0["source"]["tap"].as_str() {
            Some(tap) if !tap.is_empty() && tap != core => format!("{tap}/{token}"),
            _ => token.to_owned(),
        }
    }

    /// Formula receipts list dependencies; cask receipts keep a list for
    /// each kind. Anything else counts as none.
    fn dependencies(&self) -> Vec<String> {
        let names = |list: &Value| -> Vec<String> {
            let list = list.as_array().map_or(&[][..], Vec::as_slice);
            list.iter().filter_map(|d| Some(d["full_name"].as_str()?.to_owned())).collect()
        };
        match &self.0["runtime_dependencies"] {
            Value::Object(kinds) => kinds.values().flat_map(names).collect(),
            list => names(list),
        }
    }
}

/// Real folders in `folder` that aren't hidden, by name.
fn folders(folder: &str) -> Vec<String> {
    let entries = std::fs::read_dir(paths::native(folder)).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        // An entry's own type, so a link to a folder isn't one.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    names
}

/// Everything installed under `prefix`. Descriptions, latest versions and
/// sizes come later.
pub fn inventory(prefix: &str) -> Vec<Package> {
    let formulae = folders(&join(prefix, "Cellar")).into_iter().map(|t| (t, Kind::Formula));
    let casks = folders(&join(prefix, "Caskroom")).into_iter().map(|t| (t, Kind::Cask));
    let mut packages: Vec<Package> = formulae.chain(casks).filter_map(|(t, kind)| package(&t, kind, prefix)).collect();
    mark_orphans(&mut packages);
    packages
}

/// One formula or cask, after a change to it; None once it's gone.
pub fn package(name: &str, kind: Kind, prefix: &str) -> Option<Package> {
    match kind {
        Kind::Formula => formula(paths::name(name), prefix),
        Kind::Cask => cask(paths::name(name), prefix),
    }
}

fn formula(token: &str, prefix: &str) -> Option<Package> {
    let folder = join(&join(prefix, "Cellar"), token);
    let versions: Vec<(String, Option<Receipt>)> = folders(&folder)
        .into_iter()
        .map(|v| {
            let receipt = Receipt::read(&join(&folder, &format!("{v}/INSTALL_RECEIPT.json")));
            (v, receipt)
        })
        .collect();
    // The linked one is in use; otherwise the newest install.
    let linked = std::fs::read_link(paths::native(&join(prefix, &format!("opt/{token}")))).ok();
    let linked = linked.and_then(|l| l.file_name()?.to_str().map(str::to_owned));
    let time = |r: &Option<Receipt>| r.as_ref().map_or(0.0, Receipt::time);
    let (current, receipt) = versions.iter().find(|(v, _)| Some(v) == linked.as_ref()).or_else(|| {
        versions.iter().max_by(|a, b| time(&a.1).total_cmp(&time(&b.1)).then_with(|| natural(&a.0, &b.0)))
    })?;
    let name = receipt.as_ref().map_or_else(|| token.to_owned(), |r| r.full_name(token, "homebrew/core"));
    let mut package = Package::new(&name, Kind::Formula, current);
    package.pinned = paths::exists(&join(prefix, &format!("var/homebrew/pinned/{token}")));
    // A receipt that can't be read mustn't make a package look like an orphan.
    package.installed_on_request = receipt.as_ref().and_then(|r| r.0["installed_on_request"].as_bool()).unwrap_or(true);
    package.dependencies = receipt.as_ref().map(Receipt::dependencies).unwrap_or_default();
    package.old_versions = versions.iter().filter(|(v, _)| v != current).map(|(v, _)| v.clone()).collect();
    Some(package)
}

fn cask(token: &str, prefix: &str) -> Option<Package> {
    let folder = join(&join(prefix, "Caskroom"), token);
    let metadata = join(&folder, ".metadata");
    let receipt = Receipt::read(&join(&metadata, "INSTALL_RECEIPT.json"));
    // .metadata/<version>/<timestamp>/Casks/<token>.json: the newest
    // timestamp is the version installed now.
    let stamped = folders(&metadata).into_iter().filter_map(|version| {
        let stamp = folders(&join(&metadata, &version)).pop()?;
        Some((stamp, version))
    });
    let stamped = stamped.max_by(|a, b| a.0.cmp(&b.0));
    let modified =
        |name: &String| std::fs::metadata(paths::native(&join(&folder, name))).and_then(|m| m.modified()).ok();
    let newest = folders(&folder).into_iter().filter(|n| !n.ends_with(".upgrading")).max_by_key(modified);
    if stamped.is_none() && newest.is_none() && receipt.is_none() {
        return None;
    }
    let recorded = || Some(receipt.as_ref()?.0["source"]["version"].as_str()?.to_owned());
    let version = stamped.as_ref().map(|(_, version)| version.clone()).or(newest).or_else(recorded);
    let name = receipt.as_ref().map_or_else(|| token.to_owned(), |r| r.full_name(token, "homebrew/cask"));
    let mut package = Package::new(&name, Kind::Cask, &version.unwrap_or_else(|| "Unknown".into()));
    if let Some((stamp, version)) = &stamped {
        let definition = Receipt::read(&join(&metadata, &format!("{version}/{stamp}/Casks/{token}.json")));
        package.description = definition.and_then(|d| Some(d.0["desc"].as_str()?.to_owned())).unwrap_or_default();
    }
    package.installed_on_request = receipt.as_ref().and_then(|r| r.0["installed_on_request"].as_bool()).unwrap_or(true);
    package.dependencies = receipt.as_ref().map(Receipt::dependencies).unwrap_or_default();
    Some(package)
}

/// Dependencies installed for something that's gone since.
pub fn mark_orphans(packages: &mut [Package]) {
    let needed: BTreeSet<String> = needed(packages).into_iter().map(str::to_owned).collect();
    for package in packages {
        package.orphaned = package.kind == Kind::Formula
            && !package.installed_on_request
            && !needed.contains(&package.name)
            && !needed.contains(package.token());
    }
}

/// Changes whenever a package is installed, upgraded or removed: the dates
/// of the Cellar and Caskroom and of each package's folder. Spelled as the
/// app does, so neither takes the other's saved list for out of date.
pub fn fingerprint(prefix: &str) -> String {
    let date = |path: &str| {
        let modified = std::fs::symlink_metadata(paths::native(path)).and_then(|m| m.modified()).ok();
        let since_1970 = modified.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok());
        // Rounded the way a date that counts from 2001 is.
        let seconds = since_1970
            .map_or(0.0, |d| (d.as_secs() as f64 - SINCE_2001 + 1e-9 * f64::from(d.subsec_nanos())) + SINCE_2001);
        format!("{seconds:?}")
    };
    let mut text = String::new();
    for area in ["Cellar", "Caskroom"] {
        let folder = join(prefix, area);
        text += &format!("{area}={};", date(&folder));
        let mut names = paths::names_in(&folder);
        names.sort();
        for name in names {
            text += &format!("{name}={};", date(&join(&folder, &name)));
        }
    }
    // FNV-1a.
    let hash =
        text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| (hash ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{hash:x}")
}

/// The Caskroom links to apps moved into the person's chosen folder; those
/// links are followed instead of assuming every app is in /Applications.
pub fn linked_apps(storage: &str) -> Vec<String> {
    let mut apps = BTreeSet::new();
    for version in folders(storage) {
        let version = join(storage, &version);
        for name in paths::names_in(&version).iter().filter(|n| n.ends_with(".app")) {
            let app = paths::canonical(&join(&version, name));
            if paths::exists(&app) {
                apps.insert(app);
            }
        }
    }
    apps.into_iter().collect()
}
