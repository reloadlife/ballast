//! What Drives says about the disks other than the one Ballast runs on.

use ballast_core::volumes::Disk;
use ballast_core::{dates, format};

use super::engine::{DiskId, Drives};
use super::text;

pub const TITLE: &str = "Other drives";
pub const NOTE: &str = "Ballast keeps one index for each. Protected folders count on them too.";
pub const NOTHING: &str = "No other drives";
pub const NOTHING_NOTE: &str = "Connect a drive, then look again. Ballast scans it only when you ask.";
pub const UNSUPPORTED: &str = "Can't be scanned";
pub const LOOKING_THROUGH: &str = "Looking for build folders";
pub const NOTHING_TO_CLEAN: &str = "There are no build folders to clean on this drive.";
pub const FORGET_HINT: &str = "Deletes Ballast's index of this drive, and nothing on the drive";

/// Before the list is there.
pub fn not_yet(is_looking: bool) -> &'static str {
    if is_looking { "Looking for drives…" } else { "The list of drives couldn't be read." }
}

/// A drive as its row shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub icon: &'static str,
    /// "ext4, read-only · connected · scanned 3 days ago".
    pub state: String,
    /// "40 GB free of 500 GB · /media/usb".
    pub space: String,
    /// How full it is, while it's connected.
    pub used: Option<f32>,
    pub is_scanned: bool,
    pub can_scan: bool,
    pub can_clean: bool,
    pub clean_hint: &'static str,
}

pub fn row(disk: &Disk, is_scanning: bool) -> Row {
    let (is_connected, is_scanned) = (disk.mounted.is_some(), disk.scanned_at.is_some());
    let kind = if disk.is_read_only { format!("{}, read-only", disk.format) } else { disk.format.clone() };
    let connected = if is_connected { "connected" } else { "not connected" };
    let scanned = match disk.scanned_at {
        _ if is_scanning => "being scanned".to_owned(),
        Some(at) => format!("scanned {}", dates::ago(at)),
        None => "not scanned".to_owned(),
    };
    let space = match disk.free {
        Some(free) => format!("{} free of {}", format::bytes(free), format::bytes(disk.total)),
        None => format::bytes(disk.total),
    };
    Row {
        icon: if disk.is_removable { "usb" } else { "hard-drive" },
        state: format!("{kind} · {connected} · {scanned}"),
        space: format!("{space} · {}", text::path(&disk.path)),
        used: disk.free.filter(|_| disk.total > 0).map(|free| (1. - free as f32 / disk.total as f32).clamp(0., 1.)),
        is_scanned,
        can_scan: is_connected,
        can_clean: is_connected && !disk.is_read_only,
        clean_hint: match () {
            _ if !is_connected => "Connect the drive to clean it",
            _ if disk.is_read_only => "Nothing can be cleaned on a read-only drive",
            _ => "Lists its build folders in Clean Up, with nothing ticked",
        },
    }
}

/// The question before a drive's index goes, and what it means.
pub fn forget(name: &str) -> (String, &'static str) {
    const TEXT: &str =
        "Ballast deletes its index of this drive. Nothing on the drive is touched; scan it again to see it here.";
    (format!("Forget {name}?"), TEXT)
}

impl Drives {
    pub fn find(&self, id: &str) -> Option<&Disk> {
        self.disks.iter().find(|disk| disk.id == id)
    }

    /// The name of a disk that isn't the one Ballast runs on.
    pub fn name(&self, disk: &DiskId) -> Option<&str> {
        let DiskId::Drive(id) = disk else { return None };
        self.find(id).map(|disk| disk.name.as_str())
    }

    /// How much a scan of it will find.
    pub fn used(&self, id: &str) -> Option<i64> {
        self.find(id).and_then(|disk| Some(disk.total - disk.free?))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use ballast_core::volumes::{MountedVolume, disks};

    const GB: i64 = 1_000_000_000;

    fn drive(is_read_only: bool) -> Disk {
        let volume = MountedVolume {
            id: "one".into(),
            name: "USB".into(),
            path: "/m/usb".into(),
            format: "exFAT".into(),
            is_read_only,
            is_journaled: false,
            is_removable: true,
            total: 100 * GB,
            free: 25 * GB,
            device: 1,
        };
        disks(vec![volume], Vec::new()).remove(0)
    }

    #[test]
    fn a_row_says_what_can_be_done_and_why_not() {
        let new = row(&drive(false), false);
        assert_eq!(new.state, "exFAT · connected · not scanned");
        // Paths are shown the way the system writes them.
        let path = if cfg!(windows) { r"\m\usb" } else { "/m/usb" };
        assert_eq!((new.space, new.used), (format!("25 GB free of 100 GB · {path}"), Some(0.75)));
        assert!(new.can_scan && new.can_clean && !new.is_scanned && new.icon == "usb");
        assert!(row(&drive(false), true).state.ends_with("being scanned"));

        let locked = row(&drive(true), false);
        assert!(locked.state.starts_with("exFAT, read-only") && locked.can_scan && !locked.can_clean);
        let gone = Disk { mounted: None, free: None, scanned_at: Some(0), is_removable: false, ..drive(false) };
        let gone = row(&gone, false);
        assert!(gone.state.contains("not connected") && gone.space.starts_with("100 GB ·"));
        assert!(gone.is_scanned && !gone.can_scan && !gone.can_clean && gone.used.is_none());
        assert_ne!(gone.clean_hint, locked.clean_hint);
    }

    #[test]
    fn a_drive_is_found_by_its_identifier() {
        let drives = Drives { disks: vec![drive(false)], unsupported: Vec::new() };
        assert_eq!(drives.used("one"), Some(75 * GB));
        assert_eq!(drives.name(&DiskId::Drive("one".into())), Some("USB"));
        assert!(drives.name(&DiskId::Startup).is_none() && drives.used("two").is_none());
    }
}
