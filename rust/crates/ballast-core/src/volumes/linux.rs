use super::*;
use crate::platform;

/// Everything else in the mount table is the kernel's own.
const REAL: [&str; 20] = [
    "ext2", "ext3", "ext4", "btrfs", "xfs", "zfs", "f2fs", "bcachefs", "jfs", "reiserfs", "nilfs2", "exfat", "vfat",
    "msdos", "ntfs", "ntfs3", "fuseblk", "hfsplus", "apfs", "udf",
];
const REMOTE: [&str; 13] = [
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "smbfs",
    "9p",
    "ceph",
    "afs",
    "fuse.sshfs",
    "fuse.rclone",
    "fuse.gvfsd-fuse",
    "fuse.davfs2",
    "davfs",
];
/// Where desktops and people mount drives.
const PLACES: [&str; 3] = ["/media", "/run/media", "/mnt"];

pub(super) fn mounts() -> Vec<Mount> {
    platform::linux::mounts()
        .into_iter()
        .map(|m| Mount {
            is_local: !REMOTE.contains(&m.fs_type.as_str()),
            path: m.path,
            source: m.source,
            format: m.fs_type,
            is_read_only: m.read_only,
        })
        .collect()
}

fn is_place(path: &str) -> bool {
    PLACES.iter().any(|p| is_inside(path, p))
}

pub(super) fn drive(table: &MountTable, path: &str) -> Option<DriveFacts> {
    let mount = table.of(path)?;
    let home = table.of(paths::home());
    // A home folder on a server is still the home folder.
    let is_network = !mount.is_local && home.is_none_or(|h| h.path != mount.path);
    if !is_network && !is_place(path) {
        return None;
    }
    let mut facts = DriveFacts::new(&mount.path, paths::name(&mount.path));
    if is_network {
        // Asking a server anything more can hang while it's unreachable.
        facts.is_local = false;
        return Some(facts);
    }
    if !is_place(&mount.path) && !PLACES.contains(&mount.path.as_str()) {
        // Only the empty folder is left, or it's an ordinary folder there.
        return None;
    }
    facts.is_read_only = mount.is_read_only;
    let has = |file: &str| paths::exists(&join(&mount.path, file));
    facts.is_backup = has("Backups.backupdb");
    facts.holds_system = if has("etc/fstab") || has("etc/os-release") {
        Some("Linux")
    } else if has("Windows/System32") {
        Some("Windows")
    } else if has("System/Library/CoreServices/SystemVersion.plist") {
        Some("macOS")
    } else {
        None
    };
    Some(facts)
}

/// The partition with the home folder. The startup disk's index covers it
/// (`IndexTarget::also`), so it isn't another drive.
fn holds_home(table: &MountTable, mount: &Mount, home: &str) -> bool {
    table.of(home).is_some_and(|m| m.path == mount.path)
}

pub(super) fn mounted(table: &MountTable) -> (Vec<MountedVolume>, Vec<UnsupportedVolume>) {
    let root = crate::walker::device("/");
    let home = &paths::canonical(paths::home());
    let mut seen: Vec<&str> = Vec::new();
    let (mut indexable, mut unsupported) = (Vec::new(), Vec::new());
    for mount in table.mounts() {
        let name = paths::name(&mount.path).to_owned();
        if !mount.is_local {
            unsupported.push(UnsupportedVolume {
                name,
                path: mount.path.clone(),
                reason: "Network drives aren't supported yet.".into(),
            });
            continue;
        }
        // The system's own partitions, and one drive mounted in many places
        // (containers, Snap, Btrfs subvolumes).
        let is_system = mount.path == "/"
            || ["/boot", "/efi", "/snap", "/var", "/nix", "/etc", "/usr"]
                .iter()
                .any(|s| mount.path == *s || is_inside(&mount.path, s));
        if is_system
            || holds_home(table, mount, home)
            || !REAL.contains(&mount.format.as_str())
            || seen.contains(&mount.source.as_str())
        {
            continue;
        }
        let device = crate::walker::device(&mount.path);
        if device.is_none() || device == root || !std::path::Path::new(&mount.path).is_dir() {
            continue;
        }
        seen.push(&mount.source);
        let Some(id) = identifier(&mount.path) else {
            let reason = "This drive has no identifier, so Ballast can't keep an index for it.".into();
            unsupported.push(UnsupportedVolume { name, path: mount.path.clone(), reason });
            continue;
        };
        let capacity = platform::capacity(&mount.path).unwrap_or(platform::Capacity { free: 0, total: 0 });
        indexable.push(MountedVolume {
            id,
            name,
            path: mount.path.clone(),
            format: format_name(&mount.format),
            is_read_only: mount.is_read_only,
            is_journaled: false,
            is_removable: is_place(&mount.path),
            total: capacity.total,
            free: capacity.free,
            device: device.unwrap_or(0),
        });
    }
    (indexable, unsupported)
}

/// `$topdir/.Trash/$uid` and `$topdir/.Trash-$uid`, from the FreeDesktop
/// trash specification.
pub(super) fn trashes(table: &MountTable) -> Vec<String> {
    // SAFETY: takes no arguments and can't fail.
    let user = unsafe { libc::getuid() };
    let mounts = table
        .mounts()
        .iter()
        .filter(|m| m.path != "/" && m.is_local && !m.is_read_only && REAL.contains(&m.format.as_str()));
    let is_ours = |t: &String| crate::trash::is_real_folder(t) && crate::temporary::is_owned_by_user(t);
    mounts
        .flat_map(|m| {
            let shared = Some(join(&m.path, ".Trash")).filter(|t| crate::trash::is_real_folder(t));
            let own = join(&m.path, &format!(".Trash-{user}"));
            [shared.map(|t| join(&t, &user.to_string())), Some(own)].into_iter().flatten()
        })
        .filter(is_ours)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_partition_is_part_of_the_startup_disk() {
        let mount = |path: &str| Mount { path: path.into(), format: "ext4".into(), is_local: true, ..Mount::default() };
        let table = MountTable(["/", "/home", "/media/me/Backup"].map(mount).into());
        let held = |home: &str| -> Vec<bool> { table.mounts().iter().map(|m| holds_home(&table, m, home)).collect() };
        assert_eq!(held("/home/me"), [false, true, false]);
        assert_eq!(held("/root"), [true, false, false]);
    }
}
