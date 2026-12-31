use serde::{Deserialize, Serialize};

use crate::paths;

/// Files this big or bigger are listed one by one; everything smaller stays
/// folded into its folder's size. Decimal, so it reads "50 MB".
pub const LARGE_FILE_THRESHOLD: i64 = 50_000_000;

/// A large file as the walker saw it, before it has a row in the index.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WalkFile {
    pub name: String,
    /// Allocated on disk, as folder sizes count it.
    pub bytes: i64,
    /// Logical size, which copies of the same file share.
    pub size: i64,
    /// Unix seconds.
    pub modified: i64,
    pub inode: u64,
}

/// What a large file is, for filtering the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Video,
    Archive,
    VirtualMachine,
    Other,
}

const VIDEOS: [&str; 20] = [
    "mov", "mp4", "m4v", "mkv", "avi", "webm", "wmv", "flv", "mpg", "mpeg", "mts", "m2ts", "3gp", "vob", "ogv", "mxf",
    "braw", "r3d", "insv", "lrv",
];
const ARCHIVES: [&str; 30] = [
    "dmg",
    "iso",
    "img",
    "sparseimage",
    "cdr",
    "toast",
    "zip",
    "tar",
    "gz",
    "tgz",
    "bz2",
    "tbz",
    "xz",
    "txz",
    "zst",
    "lz4",
    "7z",
    "rar",
    "cpio",
    "pkg",
    "mpkg",
    "xip",
    "ipa",
    "apk",
    "aab",
    "msi",
    "msix",
    "deb",
    "rpm",
    "appimage",
];
/// Virtual disks, and the memory and state files kept beside them.
const VIRTUAL_DISKS: [&str; 14] =
    ["vmdk", "qcow2", "qcow", "vdi", "vhd", "vhdx", "hds", "hdd", "vmem", "vmsn", "vmss", "sav", "utm", "pvm"];
/// Folders that hold a VM or container engine's disks, whatever the files
/// inside are called.
const VM_FOLDERS: [&str; 6] = [".orbstack", ".lima", ".colima", ".tart", "com.docker.docker", "podman"];
const VM_BUNDLES: [&str; 4] = ["utm", "pvm", "vmwarevm", "avd"];

impl FileKind {
    pub fn of(path: &str) -> Self {
        let (name, extension) = (paths::name(path), paths::extension(path));
        let extension = extension.as_str();
        let folders: Vec<&str> = paths::parent(path).unwrap_or("").split('/').collect();
        let bundles: Vec<String> = folders.iter().map(|f| paths::extension(f)).collect();
        if VIRTUAL_DISKS.contains(&extension)
            || name == "Docker.raw"
            || bundles.iter().any(|b| VM_BUNDLES.contains(&b.as_str()))
            || folders.iter().any(|f| VM_FOLDERS.contains(f))
        {
            Self::VirtualMachine
        } else if ARCHIVES.contains(&extension) || bundles.iter().any(|b| b == "sparsebundle") {
            Self::Archive
        } else if VIDEOS.contains(&extension) {
            Self::Video
        } else {
            Self::Other
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Video => "Videos",
            Self::Archive => "Disk Images & Archives",
            Self::VirtualMachine => "VMs & Containers",
            Self::Other => "Other",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_come_from_name_and_place() {
        use FileKind::{Archive, Other, Video, VirtualMachine};
        for (path, kind) in [
            ("/Users/me/Movies/trip.MOV", Video),
            ("/Users/me/Downloads/Xcode_27.xip", Archive),
            ("/Users/me/Downloads/ubuntu.iso", Archive),
            ("/Users/me/backup.tar.gz", Archive),
            ("/Users/me/Backups/Mac.sparsebundle/bands/1f", Archive),
            ("/Users/me/Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw", VirtualMachine),
            ("/Users/me/VMs/Linux.utm/Data/efi_vars.fd", VirtualMachine),
            ("/Users/me/VMs/win.vmdk", VirtualMachine),
            ("/Users/me/.orbstack/data/data.img", VirtualMachine),
            ("/Users/me/.android/avd/Pixel.avd/userdata-qemu.img", VirtualMachine),
            ("C:/Users/me/AppData/Local/wsl/{1}/ext4.vhdx", VirtualMachine),
            ("/Users/me/models/llama.gguf", Other),
            ("/Users/me/data.sqlite", Other),
        ] {
            assert_eq!(FileKind::of(path), kind, "{path}");
        }
    }
}
