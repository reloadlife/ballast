//! Volumes: the startup disk's neighbours, each with an index of its own,
//! and what the safety rules need to know about the drive holding a path.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

use serde::Serialize;

use crate::paths::{self, is_inside, join};
use crate::{Error, Result};

/// A mounted volume that Ballast can index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MountedVolume {
    /// See [`crate::paths::canonical_volume_id`].
    pub id: String,
    pub name: String,
    /// Mount point.
    pub path: String,
    /// "APFS", "exFAT", "ext4"…
    pub format: String,
    pub is_read_only: bool,
    /// Keeps a change log that survives unplugging. Always false where the
    /// system has no such log.
    pub is_journaled: bool,
    pub is_removable: bool,
    pub total: i64,
    pub free: i64,
    pub device: u64,
}

/// One the list names but can't index, with why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsupportedVolume {
    pub name: String,
    pub path: String,
    pub reason: String,
}

/// The identifier of the volume holding `path`: what tells a drive from
/// another one mounted at the same place.
pub fn identifier(path: &str) -> Option<String> {
    crate::platform::volume_id(path).and_then(|id| paths::canonical_volume_id(&id))
}

/// One line of the system's own list of mounts, answered from memory: a dead
/// network share can't hold it up.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mount {
    pub path: String,
    /// "/dev/disk5s1", "/dev/sda1", "server:/share".
    pub source: String,
    /// "apfs", "ext4", "nfs".
    pub format: String,
    pub is_local: bool,
    pub is_read_only: bool,
}

/// What the safety rules need to know about the drive holding a path that
/// isn't on the startup disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveFacts {
    pub mount: String,
    pub name: String,
    pub is_connected: bool,
    pub is_read_only: bool,
    pub is_local: bool,
    /// A Time Machine drive.
    pub is_backup: bool,
    /// The system installed on it ("macOS"), if any.
    pub holds_system: Option<&'static str>,
}

impl DriveFacts {
    pub fn new(mount: &str, name: &str) -> Self {
        Self {
            mount: mount.into(),
            name: name.into(),
            is_connected: true,
            is_read_only: false,
            is_local: true,
            is_backup: false,
            holds_system: None,
        }
    }
}

/// A reading of the mounts, for judging many paths.
pub struct MountTable(Vec<Mount>);

impl MountTable {
    pub fn read() -> Self {
        Self(system::mounts())
    }

    pub fn mounts(&self) -> &[Mount] {
        &self.0
    }

    /// The mount holding `path`: the deepest one, and of those stacked on
    /// one folder the last, which hides the others.
    pub fn of(&self, path: &str) -> Option<&Mount> {
        self.0.iter().filter(|m| m.path == path || is_inside(path, &m.path)).max_by_key(|m| m.path.len())
    }

    /// The drive holding `path`; None for paths on the startup disk. A path
    /// whose drive isn't mounted gets `is_connected == false`.
    pub fn drive(&self, path: &str) -> Option<DriveFacts> {
        system::drive(self, path)
    }

    /// Something mounted at `folder` or inside it: removing the folder would
    /// reach into it.
    pub fn inside(&self, folder: &str) -> Option<&Mount> {
        self.0.iter().find(|m| {
            let mount = paths::display(&m.path);
            mount == folder || is_inside(&mount, folder)
        })
    }

    /// This account's Trash folders on connected, writable drives.
    pub fn trashes(&self) -> Vec<String> {
        system::trashes(self)
    }
}

/// Volumes worth listing, and the ones that can't be indexed.
pub fn mounted() -> (Vec<MountedVolume>, Vec<UnsupportedVolume>) {
    let (mut indexable, unsupported) = system::mounted(&MountTable::read());
    indexable.sort_by_key(|v| v.name.to_lowercase());
    (indexable, unsupported)
}

/// The volumes holding any of `paths`, without the startup disk's own. Other
/// drives are only looked at when one of the paths is on one.
pub fn holding(paths: &[String]) -> Vec<MountedVolume> {
    let table = MountTable::read();
    let own: Vec<&str> = ["/", paths::volume_root(), paths::home()]
        .iter()
        .filter_map(|p| table.of(p))
        .map(|m| m.path.as_str())
        .collect();
    if !paths.iter().any(|p| table.of(p).is_some_and(|m| !own.contains(&m.path.as_str()))) {
        return Vec::new();
    }
    let mut volumes = mounted().0;
    volumes.retain(|v| !own.contains(&v.path.as_str()) && paths.iter().any(|p| is_inside(p, &v.path)));
    volumes
}

/// Why something at `path` can't be cleaned as part of `volume` right now:
/// drives get unplugged, swapped and locked while a list is on screen.
pub fn check_ready(volume: &MountedVolume, path: &str) -> std::result::Result<(), String> {
    // Where its folder really is; a link there could lead off the drive.
    let folder = paths::parent(path).map(paths::canonical);
    let table = MountTable::read();
    let mount = folder.as_deref().and_then(|f| table.of(f));
    judge(volume, mount, identifier(&volume.path).as_deref(), crate::walker::device(&volume.path))
}

fn judge(
    volume: &MountedVolume,
    mount: Option<&Mount>,
    id: Option<&str>,
    device: Option<u64>,
) -> std::result::Result<(), String> {
    let name = &volume.name;
    if id != Some(&volume.id) || device != Some(volume.device) {
        return Err(format!("{name} isn't connected any more, or another drive is in its place."));
    }
    match mount.filter(|m| m.path == volume.path && m.is_local) {
        None => Err(format!("It isn't on {name}.")),
        Some(mount) if mount.is_read_only => Err("This drive is read-only.".into()),
        Some(_) => Ok(()),
    }
}

/// Short names for the formats people know.
pub fn format_name(kind: &str) -> String {
    match kind.to_lowercase().as_str() {
        "apfs" => "APFS",
        "hfs" | "hfsplus" => "Mac OS Extended",
        "exfat" => "exFAT",
        "msdos" | "vfat" | "fat32" => "FAT32",
        "ntfs" | "ntfs3" | "fuseblk" => "NTFS",
        "refs" => "ReFS",
        "btrfs" => "Btrfs",
        "xfs" => "XFS",
        "zfs" => "ZFS",
        _ => return kind.to_owned(),
    }
    .to_owned()
}

/// A volume with an index, connected or not.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownVolume {
    pub id: String,
    pub name: String,
    pub format: String,
    /// Where it was mounted when last scanned.
    pub last_path: String,
    pub scanned_at: Option<i64>,
    pub is_journaled: bool,
    pub is_removable: bool,
    /// Capacity when last seen, for the list while it's unplugged.
    pub total: i64,
}

/// Every volume with an index in `directory` (`paths::volumes_dir()`).
pub fn known(directory: &str) -> Vec<KnownVolume> {
    let mut found: Vec<KnownVolume> = paths::names_in(directory)
        .into_iter()
        .filter(|name| paths::canonical_volume_id(name).as_ref() == Some(name))
        .filter_map(|id| {
            let index = join(&join(directory, &id), "index.sqlite");
            let db = crate::index::open_existing(&index).ok()?;
            let meta = |key: &str| db.meta(key).ok().flatten();
            let path = meta("mountPath")?;
            Some(KnownVolume {
                name: meta("volumeName").unwrap_or_else(|| paths::name(&path).to_owned()),
                format: meta("format").unwrap_or_default(),
                scanned_at: meta("scannedAt").and_then(|t| t.parse::<f64>().ok()).map(|t| t as i64),
                is_journaled: meta("journaled").as_deref() == Some("1"),
                is_removable: meta("removable").as_deref() != Some("0"),
                total: meta("totalBytes").and_then(|t| t.parse().ok()).unwrap_or(0),
                last_path: path,
                id,
            })
        })
        .collect();
    found.sort_by_key(|v| v.name.to_lowercase());
    found
}

/// Deletes a volume's index folder, and nothing outside `directory`.
pub fn forget(id: &str, directory: &str) -> Result<()> {
    let folder =
        paths::volume_dir(id, directory).ok_or_else(|| Error::other(format!("not a volume identifier: {id}")))?;
    match std::fs::remove_dir_all(paths::native(&folder)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// A volume in the list of disks: connected, indexed, or both.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    pub id: String,
    pub name: String,
    pub format: String,
    /// Where it's mounted, or was when last seen.
    pub path: String,
    pub is_removable: bool,
    pub is_journaled: bool,
    pub is_read_only: bool,
    pub scanned_at: Option<i64>,
    pub total: i64,
    /// Set while it's connected.
    pub free: Option<i64>,
    #[serde(skip)]
    pub mounted: Option<MountedVolume>,
}

/// Connected volumes first, then unplugged ones with an index.
pub fn disks(mounted: Vec<MountedVolume>, known: Vec<KnownVolume>) -> Vec<Disk> {
    let ids: Vec<String> = mounted.iter().map(|m| m.id.clone()).collect();
    let connected = mounted.into_iter().map(|m| Disk {
        id: m.id.clone(),
        name: m.name.clone(),
        format: m.format.clone(),
        path: m.path.clone(),
        is_removable: m.is_removable,
        is_journaled: m.is_journaled,
        is_read_only: m.is_read_only,
        scanned_at: known.iter().find(|k| k.id == m.id).and_then(|k| k.scanned_at),
        total: m.total,
        free: Some(m.free),
        mounted: Some(m),
    });
    let unplugged = known.iter().filter(|k| !ids.contains(&k.id)).map(|k| Disk {
        id: k.id.clone(),
        name: k.name.clone(),
        format: k.format.clone(),
        path: k.last_path.clone(),
        is_removable: k.is_removable,
        is_journaled: k.is_journaled,
        is_read_only: false,
        scanned_at: k.scanned_at,
        total: k.total,
        free: None,
        mounted: None,
    });
    connected.chain(unplugged).collect()
}

/// The disk someone means, by where it's mounted, its identifier or its name.
/// A name two of them share is no answer.
pub fn find<'a>(disks: &'a [Disk], asked: &str) -> Result<&'a Disk> {
    let trimmed = |path: &str| paths::normalize_separators(path).trim_end_matches('/').to_owned();
    let path = trimmed(asked);
    if let Some(disk) = disks.iter().find(|d| !path.is_empty() && trimmed(&d.path) == path) {
        return Ok(disk);
    }
    let id = paths::canonical_volume_id(asked);
    if let Some(disk) = disks.iter().find(|d| id.as_ref() == Some(&d.id)) {
        return Ok(disk);
    }
    let name = asked.to_lowercase();
    let named: Vec<&Disk> = disks.iter().filter(|d| d.name.to_lowercase() == name).collect();
    match named.as_slice() {
        [disk] => Ok(disk),
        [] => {
            Err(Error::other(format!("No drive called {asked} is connected or indexed. `ballast disks` lists them.")))
        }
        several => {
            let ids: Vec<String> = several.iter().map(|d| format!("{} ({})", d.id, d.path)).collect();
            Err(Error::other(format!("Several drives are called {asked}. Use one's identifier: {}.", ids.join(", "))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(mounts: &[(&str, bool)]) -> MountTable {
        MountTable(
            mounts.iter().map(|(p, local)| Mount { path: (*p).into(), is_local: *local, ..Mount::default() }).collect(),
        )
    }

    #[test]
    fn the_deepest_mount_holds_a_path() {
        let table = table(&[("/", true), ("/a/b", true), ("/a", false)]);
        assert_eq!(table.of("/a/b/c").unwrap().path, "/a/b");
        assert_eq!(table.of("/a/bc").unwrap().path, "/a");
        assert_eq!(table.of("/x").unwrap().path, "/");
        assert_eq!(table.inside("/a").unwrap().path, "/a/b");
        assert_eq!(table.inside("/a/b").unwrap().path, "/a/b", "the folder is the disk");
        assert!(table.inside("/a/c").is_none());
    }

    #[test]
    fn forgetting_only_takes_identifiers() {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::from_native(dir.path()).unwrap();
        assert!(forget("..", &root).is_err() && forget("", &root).is_err());
        let folder = join(&root, "12AB-34CD");
        std::fs::create_dir(paths::native(&folder)).unwrap();
        forget("12ab-34cd", &root).unwrap();
        assert!(!paths::exists(&folder));
        forget("12ab-34cd", &root).unwrap();
    }

    #[test]
    fn unplugged_disks_follow_connected_ones() {
        let known = |id: &str| KnownVolume {
            id: id.into(),
            name: id.into(),
            format: String::new(),
            last_path: String::new(),
            scanned_at: Some(5),
            is_journaled: false,
            is_removable: true,
            total: 1,
        };
        let mounted = MountedVolume {
            id: "B".into(),
            name: "b".into(),
            path: "/b".into(),
            format: "ext4".into(),
            is_read_only: false,
            is_journaled: false,
            is_removable: true,
            total: 9,
            free: 3,
            device: 1,
        };
        let disks = disks(vec![mounted], vec![known("A"), known("B")]);
        let seen: Vec<_> = disks.iter().map(|d| (d.id.as_str(), d.free, d.scanned_at)).collect();
        assert_eq!(seen, [("B", Some(3), Some(5)), ("A", None, Some(5))]);
    }

    #[test]
    fn a_drive_has_to_be_the_same_one_and_writable() {
        let volume = MountedVolume {
            id: "12AB-34CD".into(),
            name: "Work".into(),
            path: "/Volumes/Work".into(),
            format: String::new(),
            is_read_only: false,
            is_journaled: false,
            is_removable: true,
            total: 0,
            free: 0,
            device: 7,
        };
        let mount = Mount { path: "/Volumes/Work".into(), is_local: true, ..Mount::default() };
        let check = |mount: Option<&Mount>, id, device| judge(&volume, mount, id, device);
        assert_eq!(check(Some(&mount), Some("12AB-34CD"), Some(7)), Ok(()));
        for (id, device) in [(Some("22AB-34CD"), Some(7)), (None, Some(7)), (Some("12AB-34CD"), Some(8))] {
            assert!(check(Some(&mount), id, device).unwrap_err().contains("connected"), "swapped or gone");
        }
        let other = |change: fn(&mut Mount)| {
            let mut mount = mount.clone();
            change(&mut mount);
            check(Some(&mount), Some("12AB-34CD"), Some(7)).unwrap_err()
        };
        assert!(other(|m| m.is_read_only = true).contains("read-only"));
        assert!(other(|m| m.path = "/".into()).contains("isn't on Work"));
        assert!(check(None, Some("12AB-34CD"), Some(7)).is_err());
        assert!(holding(&[paths::home().to_owned()]).is_empty(), "the startup disk's own");
    }

    #[test]
    fn a_disk_is_found_by_path_identifier_or_a_name_only_it_has() {
        let disk = |id: &str, name: &str, path: &str| Disk {
            id: id.into(),
            name: name.into(),
            format: String::new(),
            path: path.into(),
            is_removable: true,
            is_journaled: false,
            is_read_only: false,
            scanned_at: None,
            total: 0,
            free: None,
            mounted: None,
        };
        let disks = [
            disk("12AB-34CD", "Work", "/Volumes/Work"),
            disk("22AB-34CD", "Stick", "/Volumes/Stick"),
            disk("32AB-34CD", "stick", "D:/"),
        ];
        let found = |asked: &str| find(&disks, asked).ok().map(|d| d.id.as_str());
        for asked in ["work", "/Volumes/Work/", "12ab-34cd"] {
            assert_eq!(found(asked), Some("12AB-34CD"), "{asked}");
        }
        assert_eq!((found("D:"), found("/Volumes/Stick")), (Some("32AB-34CD"), Some("22AB-34CD")));
        assert!(find(&disks, "Stick").unwrap_err().to_string().contains("22AB-34CD (/Volumes/Stick)"));
        assert_eq!((found("/Volumes/Work/photos"), found(""), found("/")), (None, None, None));
    }

    #[test]
    fn known_volumes_come_from_their_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::from_native(dir.path()).unwrap();
        let id = "1ED2DA26-D2CF-4ED4-B5DB-28FE4F622AA9";
        for folder in [id, "notes"] {
            std::fs::create_dir(paths::native(&join(&root, folder))).unwrap();
        }
        let index = join(&join(&root, id), "index.sqlite");
        let db = crate::index::IndexDb::open(&index, crate::index::Mode::Build).unwrap();
        for (key, value) in [
            ("mountPath", "/Volumes/Photos SSD"),
            ("volumeName", "Photos SSD"),
            ("journaled", "0"),
            ("scannedAt", "5.5"),
        ] {
            db.set_meta(key, value).unwrap();
        }
        db.close().unwrap();
        let known = known(&root);
        assert_eq!(known.len(), 1, "a folder that isn't an identifier is ignored");
        assert_eq!((known[0].name.as_str(), known[0].is_journaled), ("Photos SSD", false));
        let disks = disks(Vec::new(), known);
        assert_eq!(
            (disks[0].path.as_str(), disks[0].free, disks[0].scanned_at),
            ("/Volumes/Photos SSD", None, Some(5))
        );
    }

    #[test]
    fn the_startup_disk_is_not_a_drive() {
        let table = MountTable::read();
        assert!(!table.mounts().is_empty());
        assert_eq!(table.drive(paths::home()), None);
        mounted();
    }
}
