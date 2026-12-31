//! What "System Data" is made of: everything outside the home folder and the
//! apps. Most of it is folders in the index; on macOS the rest is volumes of
//! their own, snapshots and space the system can take back, which only its
//! own tools know about, and elsewhere what other tools' snapshots hold.

use serde::Serialize;

use crate::open_deleted::Holder;
use crate::reader::{Overview, Reader};
use crate::snapshots::{Space, Unread};
use crate::system::System;
use crate::{paths, status};

/// A smaller folder isn't worth a row.
const FLOOR: i64 = 100 << 20;
/// Nor is a smaller remainder.
const REST_FLOOR: i64 = 500 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub name: String,
    pub detail: String,
    pub bytes: i64,
    /// The folder to look into, when it is one.
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Report {
    /// As much as the storage bar shows for System Data.
    pub total: i64,
    pub folders: Vec<Part>,
    /// Volumes macOS keeps beside the one with your data.
    pub volumes: Vec<Part>,
    /// Names of local snapshots; elsewhere than on macOS their ids, as in
    /// `snapshots::survey`.
    pub snapshots: Vec<String>,
    /// What they take, place by place. Not on macOS, which doesn't say.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub snapshot_space: Vec<Space>,
    /// Snapshots only an administrator can see, with what shows them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub snapshots_unread: Vec<Unread>,
    /// What the system frees by itself when it's needed.
    pub purgeable: i64,
    /// Deleted files programs still have open.
    pub open_deleted: Vec<Holder>,
}

/// What the system's own tools say.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Volumes {
    pub volumes: Vec<Volume>,
    pub snapshots: Vec<String>,
    pub snapshot_space: Vec<Space>,
    pub snapshots_unread: Vec<Unread>,
    pub purgeable: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub name: String,
    pub role: String,
    pub bytes: i64,
}

/// Path, name and what it is.
type Area = (&'static str, &'static str, &'static str);

const MAC: [Area; 8] = [
    (
        "/private/var/folders",
        "Temporary files & system caches",
        "Per-user temporary files and caches kept by macOS and apps. Mostly cleared by a restart.",
    ),
    (
        "/private/tmp",
        "Shared temporary folder (/tmp)",
        "Files scripts, builds and command-line tools leave in /tmp. macOS removes items unused for three days.",
    ),
    (
        "/System",
        "Downloaded macOS assets",
        "Simulator runtimes, Metal toolchains, voices, fonts and machine-learning models macOS downloads on demand. Remove unused Xcode runtimes in Xcode › Settings › Components.",
    ),
    (
        "/Library",
        "Shared app data",
        "Data for every user on this Mac: simulators, audio libraries, printer drivers, shared frameworks.",
    ),
    (
        "/private/var/db",
        "System databases & diagnostics",
        "Indexes, logs and diagnostic data macOS maintains. Managed by macOS.",
    ),
    ("/private/var/log", "System logs", "Log files macOS rotates and trims on its own."),
    ("/opt", "Homebrew & /opt", "Software installed with Homebrew or into /opt. Clean it with brew cleanup."),
    ("/usr", "/usr/local", "Command-line tools installed outside Homebrew."),
];

const LINUX: [Area; 12] = [
    ("/usr", "Installed software", "Programs and libraries from your package manager. Remove packages with it."),
    ("/nix", "Nix store", "Every package version Nix installed. sudo nix-collect-garbage -d removes old ones."),
    ("/var/lib/docker", "Docker images and containers", "docker system prune removes what no container uses."),
    ("/var/lib/containers", "Podman images and containers", "sudo podman system prune removes what no container uses."),
    ("/var/lib/flatpak", "Flatpak apps", "flatpak uninstall --unused removes runtimes nothing needs."),
    ("/var/lib/snapd", "Snap apps", "Installed apps and up to two older versions of each."),
    ("/var/log", "System logs", "sudo journalctl --vacuum-size=200M keeps the newest 200 MB."),
    (
        "/var/cache",
        "Downloaded packages",
        "What the package manager downloaded to install. Its clean command removes it.",
    ),
    (
        "/tmp",
        "Shared temporary folder (/tmp)",
        "Files scripts, builds and tools leave there. Most systems empty it at every restart.",
    ),
    ("/var/tmp", "Temporary files that survive a restart", "Files builds and tools leave there."),
    ("/boot", "Kernels", "What the computer starts with. Removing old kernel packages makes it smaller."),
    ("/root", "The administrator's home folder", "Files of the root account."),
];

const WINDOWS: [Area; 3] = [
    (
        "C:/Windows",
        "Windows",
        "The system with its updates. Settings › System › Storage › Temporary files removes what it no longer needs.",
    ),
    ("C:/ProgramData", "Shared app data", "Data apps keep for every account, and installers for repairing them."),
    (
        "C:/Windows.old",
        "The previous Windows version",
        "What going back needs. Windows removes it after ten days, or Settings › System › Storage does now.",
    ),
];

/// Reads what only the system's tools know. Takes seconds on macOS;
/// elsewhere it's snapshots, where there are any.
pub fn volumes() -> Volumes {
    #[cfg(target_os = "macos")]
    {
        use crate::command::{Run, environment};
        let run = |tool: &str, arguments: &[&str]| {
            let run = Run::new(tool, arguments.iter().copied())
                .timeout(std::time::Duration::from_secs(60))
                .environment(environment::diagnostics());
            run.output().ok().filter(|o| o.succeeded())
        };
        let list = run("/usr/sbin/diskutil", &["apfs", "list", "-plist"]);
        let snapshots = run("/usr/bin/tmutil", &["listlocalsnapshots", "/"]);
        Volumes {
            volumes: list.map(|o| parse_containers(&o.stdout)).unwrap_or_default(),
            snapshots: snapshots.map(|o| parse_snapshots(&o.text())).unwrap_or_default(),
            purgeable: crate::platform::purgeable(),
            ..Volumes::default()
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let survey = crate::snapshots::survey();
        Volumes {
            snapshots: survey.snapshots.into_iter().map(|s| s.id).collect(),
            snapshot_space: survey.space,
            snapshots_unread: survey.unread,
            ..Volumes::default()
        }
    }
}

/// `diskutil apfs list -plist`: every volume in the container with your data
/// except that one.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_containers(list: &[u8]) -> Vec<Volume> {
    let parse = || {
        let list = plist::Value::from_reader(std::io::Cursor::new(list)).ok()?;
        let containers = list.as_dictionary()?.get("Containers")?.as_array()?;
        let volumes = containers.iter().filter_map(|c| c.as_dictionary()?.get("Volumes")?.as_array());
        let read = |volume: &plist::Value| {
            let volume = volume.as_dictionary()?;
            let role = volume.get("Roles").and_then(|r| r.as_array()?.first()?.as_string()).unwrap_or("");
            let bytes = volume.get("CapacityInUse").and_then(|b| b.as_signed_integer()).unwrap_or(0);
            let name = volume.get("Name").and_then(|n| n.as_string()).unwrap_or(role);
            Some(Volume { name: name.to_owned(), role: role.to_owned(), bytes })
        };
        volumes.map(|v| v.iter().filter_map(read).collect::<Vec<_>>()).find(|v| v.iter().any(|v| v.role == "Data"))
    };
    let mut volumes = parse().unwrap_or_default();
    volumes.retain(|v| v.role != "Data" && v.bytes > 0);
    volumes
}

/// Names from `tmutil listlocalsnapshots /`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_snapshots(output: &str) -> Vec<String> {
    output.lines().map(str::trim).filter(|l| l.starts_with("com.apple.")).map(str::to_owned).collect()
}

/// Copies of your files Time Machine keeps between backups, rather than
/// something an update left.
pub fn is_time_machine(snapshot: &str) -> bool {
    snapshot.starts_with("com.apple.TimeMachine.")
}

fn volume_part(volume: &Volume) -> Part {
    let (name, detail) = match volume.role.as_str() {
        "System" => ("macOS", "The sealed, read-only system itself. Nothing here can or should be removed."),
        "Preboot" => (
            "Boot & update files",
            "What your Mac needs to start up, plus parts of installed macOS updates. Shrinks after updates settle; not cleanable by hand.",
        ),
        "VM" => ("Swap & sleep image", "Memory swapped to disk and the hibernation image. Shrinks after a restart."),
        "Recovery" => ("macOS Recovery", "The recovery system. Needed; can't be removed."),
        "Update" => ("Staged updates", "macOS updates waiting to install. Cleared once they install."),
        _ => (volume.name.as_str(), "A macOS volume in the same container as your data."),
    };
    Part { name: name.into(), detail: detail.into(), bytes: volume.bytes, path: None }
}

/// Everything together. `used` is what the disk says is taken: `scan::used_space`.
pub fn report(
    reader: &Reader,
    system: System,
    home: &str,
    used: i64,
    volumes: Volumes,
    open_deleted: Vec<Holder>,
) -> crate::Result<Report> {
    let overview = reader.overview()?;
    // Partial sizes too: what couldn't be read ends up in "Not measured".
    let size = |path: &str| reader.folder(path).ok().flatten().map_or(0, |r| r.total);
    let mut report = parts(&overview, size, system, home, used, &volumes);
    (report.snapshots, report.purgeable, report.open_deleted) = (volumes.snapshots, volumes.purgeable, open_deleted);
    (report.snapshot_space, report.snapshots_unread) = (volumes.snapshot_space, volumes.snapshots_unread);
    Ok(report)
}

fn parts(
    overview: &Overview,
    size: impl Fn(&str) -> i64,
    system: System,
    home: &str,
    used: i64,
    volumes: &Volumes,
) -> Report {
    let part = |name: &str, detail: &str, bytes: i64, path: Option<&str>| Part {
        name: name.into(),
        detail: detail.into(),
        bytes,
        path: path.map(str::to_owned),
    };
    let root = if system == System::Windows { "C:/" } else { "/" };
    let (areas, accounts): (&[Area], &str) = match system {
        System::Mac => (&MAC, "/Users"),
        System::Linux => (&LINUX, "/home"),
        System::Windows => (&WINDOWS, "C:/Users"),
    };
    let own = overview.home.as_ref().map_or(0, |h| h.total);
    let apps = status::applications_size(overview, system);
    let mut folders = Vec::new();
    let mut measured = 0;
    for (path, name, detail) in areas {
        let bytes = if *path == home { 0 } else { size(path) };
        if bytes > FLOOR {
            folders.push(part(name, detail, bytes, Some(path)));
            measured += bytes;
        }
    }

    let is_there = paths::is_inside(home, accounts);
    let others = size(accounts) - if is_there { own } else { 0 };
    if others > FLOOR && overview.home.is_some() {
        let (name, detail) = match system {
            System::Mac => ("Other users & Shared", "Other accounts on this Mac and /Users/Shared."),
            _ => ("Other users", "Other accounts on this computer, and what they share."),
        };
        folders.push(part(name, detail, others, Some(accounts)));
    }
    let rest = overview.root.total - own - others.max(0) - apps - measured;
    if rest > REST_FLOOR {
        let detail = "Everything else outside your home folder and the apps.";
        folders.push(part("Other system files", detail, rest, Some(root)));
    }

    // What no folder and no volume explains is space Ballast couldn't look
    // into. As the balancing row, it makes the parts add up.
    let total = (used - apps - own).max(0);
    let held: i64 = volumes.snapshot_space.iter().filter(|s| s.on_startup_disk).filter_map(|s| s.bytes).sum();
    let mut volumes: Vec<Part> = volumes.volumes.iter().map(volume_part).collect();
    let mut explained: i64 = folders.iter().chain(&volumes).map(|p| p.bytes).sum();
    // An administrator's scan reads some of them as folders: never twice.
    let held = held.min(total - explained);
    if held > FLOOR {
        let detail = "Older versions of files kept to go back to. `ballast snapshots` lists them.";
        volumes.push(part("Snapshots", detail, held, None));
        explained += held;
    }
    if total - explained > REST_FLOOR {
        let locked = overview.locked_by_permissions + overview.locked_by_privacy;
        let detail = match (locked, system) {
            (0, System::Mac) => "File-system overhead and space APFS doesn't attribute to any folder.".into(),
            (0, _) => "File-system overhead, and space no folder accounts for.".into(),
            _ => format!("Space Ballast couldn't look inside: {locked} locked folders, plus file-system overhead."),
        };
        folders.push(part("Not measured", &detail, total - explained, None));
    }
    folders.sort_by_key(|p| std::cmp::Reverse(p.bytes));
    volumes.sort_by_key(|p| std::cmp::Reverse(p.bytes));
    Report { total, folders, volumes, ..Report::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::DirRow;

    const GB: i64 = 1 << 30;

    fn row(name: &str, total: i64) -> DirRow {
        let (id, own, own_files, files, err, newest) = (1, 0, 0, 0, 0, 0);
        DirRow { id, parent: Some(0), name: name.into(), own, own_files, total, files, err, newest }
    }

    fn overview(total: i64, home: i64, apps: &str, locked: usize) -> Overview {
        Overview {
            root: row("/", total),
            top: vec![row(apps, 20 * GB)],
            home: Some(row("me", home)),
            home_children: Vec::new(),
            locked_by_permissions: locked,
            locked_by_privacy: 0,
            scanned_at: None,
        }
    }

    #[test]
    fn the_parts_add_up_to_the_total() {
        let volumes = Volumes {
            volumes: vec![
                Volume { name: "VM".into(), role: "VM".into(), bytes: 4 * GB },
                Volume { name: "Macintosh HD".into(), role: "System".into(), bytes: 12 * GB },
            ],
            ..Volumes::default()
        };
        let size = |path: &str| match path {
            "/Users" => 110 * GB,
            "/Library" => 30 * GB,
            "/private/tmp" => 10 << 20,
            _ => 0,
        };
        let report =
            parts(&overview(170 * GB, 100 * GB, "Applications", 3), size, System::Mac, "/Users/me", 190 * GB, &volumes);
        assert_eq!(report.total, 70 * GB);
        let names: Vec<(&str, i64)> = report.folders.iter().map(|p| (p.name.as_str(), p.bytes / GB)).collect();
        assert_eq!(
            names,
            [("Shared app data", 30), ("Other users & Shared", 10), ("Other system files", 10), ("Not measured", 4)]
        );
        assert!(report.folders[3].detail.contains("3 locked folders"));
        let sum: i64 = report.folders.iter().chain(&report.volumes).map(|p| p.bytes).sum();
        assert_eq!(sum, report.total);
        assert_eq!(report.volumes[0].name, "macOS");
    }

    #[test]
    fn a_home_folder_elsewhere_is_counted_once() {
        let size = |path: &str| match path {
            "/root" => 40 * GB,
            "/usr" => 10 * GB,
            "/home" => 5 * GB,
            _ => 0,
        };
        let report =
            parts(&overview(75 * GB, 40 * GB, "opt", 0), size, System::Linux, "/root", 75 * GB, &Volumes::default());
        let names: Vec<(&str, i64)> = report.folders.iter().map(|p| (p.name.as_str(), p.bytes / GB)).collect();
        assert_eq!((names, report.total), (vec![("Installed software", 10), ("Other users", 5)], 15 * GB));
    }

    #[test]
    fn snapshots_explain_part_of_what_was_not_measured() {
        let space = |bytes: Option<i64>, on_startup_disk: bool| Space {
            place: "/".into(),
            bytes,
            at_least: true,
            limit: None,
            note: None,
            on_startup_disk,
        };
        let known = |bytes: i64| Volumes {
            snapshot_space: vec![space(Some(bytes), true), space(Some(90 * GB), false), space(None, true)],
            ..Volumes::default()
        };
        let report = |bytes: i64| {
            parts(&overview(60 * GB, 40 * GB, "opt", 0), |_| 0, System::Linux, "/home/me", 90 * GB, &known(bytes))
        };
        let with = report(6 * GB);
        assert_eq!((with.volumes[0].name.as_str(), with.volumes[0].bytes), ("Snapshots", 6 * GB));
        let sum = |r: &Report| r.folders.iter().chain(&r.volumes).map(|p| p.bytes).sum::<i64>();
        assert_eq!((sum(&with), with.total), (30 * GB, 30 * GB));
        // More than is left to explain: read as folders already.
        assert_eq!(sum(&report(60 * GB)), 30 * GB);
    }

    #[test]
    fn every_volume_role_gets_plain_words() {
        for role in ["System", "Preboot", "VM", "Recovery", "Update"] {
            assert_ne!(volume_part(&Volume { name: "x".into(), role: role.into(), bytes: 1 }).name, "x");
        }
        assert_eq!(volume_part(&Volume { name: "x".into(), role: "xART".into(), bytes: 1 }).name, "x");
    }

    #[test]
    fn reads_what_the_tools_print() {
        let list = br#"<?xml version="1.0"?><plist version="1.0"><dict><key>Containers</key><array>
            <dict><key>Volumes</key><array><dict><key>Name</key><string>Other</string><key>Roles</key><array/>
                <key>CapacityInUse</key><integer>9</integer></dict></array></dict>
            <dict><key>Volumes</key><array>
                <dict><key>Name</key><string>Data</string><key>Roles</key><array><string>Data</string></array><key>CapacityInUse</key><integer>5</integer></dict>
                <dict><key>Name</key><string>VM</string><key>Roles</key><array><string>VM</string></array><key>CapacityInUse</key><integer>3</integer></dict>
                <dict><key>Name</key><string>Empty</string><key>Roles</key><array><string>Update</string></array><key>CapacityInUse</key><integer>0</integer></dict>
            </array></dict></array></dict></plist>"#;
        assert_eq!(parse_containers(list), [Volume { name: "VM".into(), role: "VM".into(), bytes: 3 }]);
        assert!(parse_containers(b"no").is_empty());
        let names = parse_snapshots(
            "Snapshots for volume group containing disk /:\ncom.apple.TimeMachine.2026-09-27-093012.local\ncom.apple.os.update-5203530F\n",
        );
        assert_eq!((names.len(), is_time_machine(&names[0]), is_time_machine(&names[1])), (2, true, false));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_mac_has_a_system_volume() {
        let volumes = volumes();
        assert!(volumes.volumes.iter().any(|v| v.role == "System"), "{volumes:?}");
        assert!(volumes.volumes.iter().all(|v| v.bytes > 0 && v.role != "Data") && volumes.purgeable >= 0);
    }
}
