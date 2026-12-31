use ballast_core::apps::Inventory;
use ballast_core::preferences::Preferences;
use ballast_core::safety::{Level, Rules};
use ballast_core::scan::{IndexLock, Job};
use ballast_core::volumes::{self, MountTable};
use ballast_core::{Result, dates, format, paths, platform, reader::Reader, status};
use serde::Serialize;

use super::drive;
use crate::output::{Output, scanned};

#[derive(clap::Args)]
pub struct Options {
    /// Delete the index of this drive, by name, path or identifier; nothing on
    /// the drive changes
    #[arg(long, value_name = "NAME_OR_PATH")]
    forget: Option<String>,
}

#[derive(Serialize)]
struct Answer {
    disks: Vec<Disk>,
}

#[derive(Default, Serialize)]
struct Disk {
    name: String,
    path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    format: String,
    /// None for the startup disk, and for what can't be indexed.
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    is_startup: bool,
    is_connected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    free_bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_bytes: Option<i64>,
    has_index: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    scanned_at: Option<String>,
    #[serde(skip)]
    scanned: Option<i64>,
    /// Why it can't be scanned, or can't be cleaned; missing when it can.
    #[serde(skip_serializing_if = "Option::is_none")]
    cannot_scan: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cannot_clean: Option<String>,
}

fn startup() -> Disk {
    let capacity = status::capacity();
    let scanned = Reader::startup().ok().and_then(|r| r.scanned_at());
    let mounts = MountTable::read();
    Disk {
        name: platform::volume_name(),
        path: paths::display(paths::volume_root()),
        format: mounts.of(paths::volume_root()).map(|m| volumes::format_name(&m.format)).unwrap_or_default(),
        is_startup: true,
        is_connected: true,
        free_bytes: capacity.map(|c| c.free),
        total_bytes: capacity.map(|c| c.total),
        has_index: scanned.is_some(),
        scanned_at: scanned.map(dates::to_iso),
        scanned,
        ..Disk::default()
    }
}

fn other(disk: volumes::Disk, rules: &Rules) -> Disk {
    let is_connected = disk.mounted.is_some();
    let gone = (!is_connected).then(|| format!("{} isn't connected.", disk.name));
    // What the rules say about an ordinary folder there is what they say
    // about the drive.
    let verdict = rules.assess(&paths::join(&disk.path, "Folder"), true);
    Disk {
        cannot_scan: gone.clone(),
        cannot_clean: gone.or_else(|| (verdict.level == Level::Blocked).then_some(verdict.reason)),
        name: disk.name,
        path: disk.path,
        format: disk.format,
        id: Some(disk.id),
        is_connected,
        free_bytes: disk.free,
        total_bytes: (disk.total > 0).then_some(disk.total),
        has_index: disk.scanned_at.is_some(),
        scanned_at: disk.scanned_at.map(dates::to_iso),
        scanned: disk.scanned_at,
        ..Disk::default()
    }
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if let Some(asked) = &options.forget {
        return forget(asked, output);
    }
    let rules = Rules::current(Inventory::default(), &Preferences::load()?);
    let (disks, unsupported) = drive::all();
    let unsupported = unsupported.into_iter().map(|v| Disk {
        name: v.name,
        path: v.path,
        is_connected: true,
        cannot_clean: Some(v.reason.clone()),
        cannot_scan: Some(v.reason),
        ..Disk::default()
    });
    let disks = std::iter::once(startup()).chain(disks.into_iter().map(|d| other(d, &rules))).chain(unsupported);
    output.show(&Answer { disks: disks.collect() }, |a| {
        for disk in &a.disks {
            let space = match (disk.free_bytes, disk.total_bytes) {
                (Some(free), Some(total)) => format!("{} free of {}", format::bytes(free), format::bytes(total)),
                (None, Some(total)) => format::bytes(total),
                _ => String::new(),
            };
            let parts = [disk.path.as_str(), &disk.format, &space];
            let parts: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
            println!("{}: {}", disk.name, parts.join(", "));
            match (&disk.cannot_scan, &disk.cannot_clean) {
                (Some(reason), _) if !disk.has_index => println!("    {reason}"),
                (Some(reason), _) | (None, Some(reason)) => println!("    {} {reason}", scanned(disk.scanned)),
                _ => println!("    {}", scanned(disk.scanned)),
            }
        }
    })
}

#[derive(Serialize)]
struct Forgotten {
    forgotten: String,
}

fn forget(asked: &str, output: &Output) -> Result<()> {
    let disk = drive::find(asked)?;
    let folder = paths::volumes_dir();
    if let Some(index) = paths::volume_index(&disk.id).filter(|i| paths::exists(i)) {
        // Not while it's being written. Let go right away: the lock is in the
        // folder that goes.
        drop(IndexLock::acquire(&index, &Job { wait: false, ..Job::default() })?);
    }
    volumes::forget(&disk.id, &folder)?;
    output.show(&Forgotten { forgotten: disk.name }, |a| {
        println!("The index of {} is gone. Nothing on the drive changed.", a.forgotten);
    })
}
