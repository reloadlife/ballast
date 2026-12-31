use std::ffi::{CStr, CString, c_char, c_void};

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::string::{CFString, CFStringRef};

use super::*;
use crate::platform;

const LOCAL: u32 = libc::MNT_LOCAL as u32;
const READ_ONLY: u32 = libc::MNT_RDONLY as u32;
/// Finder doesn't show it.
const HIDDEN: u32 = libc::MNT_DONTBROWSE as u32;

fn text(field: &[c_char]) -> String {
    // SAFETY: the kernel NUL-terminates these fields.
    unsafe { CStr::from_ptr(field.as_ptr()) }.to_string_lossy().into_owned()
}

fn table() -> Vec<libc::statfs> {
    // SAFETY: the first call only counts; the second is told the buffer's
    // size, and only what it filled in is kept.
    unsafe {
        let count = libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT);
        // Room for a mount or two appearing in between.
        let mut entries: Vec<libc::statfs> = Vec::with_capacity(count.max(0) as usize + 8);
        let size = (entries.capacity() * size_of::<libc::statfs>()) as i32;
        let filled = libc::getfsstat(entries.as_mut_ptr(), size, libc::MNT_NOWAIT);
        entries.set_len(filled.max(0) as usize);
        entries
    }
}

fn mount(fs: &libc::statfs) -> Mount {
    Mount {
        path: text(&fs.f_mntonname),
        source: text(&fs.f_mntfromname),
        format: text(&fs.f_fstypename),
        is_local: fs.f_flags & LOCAL != 0,
        is_read_only: fs.f_flags & READ_ONLY != 0,
    }
}

pub(super) fn mounts() -> Vec<Mount> {
    table().iter().map(mount).collect()
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOBSDNameMatching(port: u32, options: u32, name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;
}

/// APFS roles of the volume behind "/dev/disk5s1": ["Backup"] for a Time
/// Machine disk, ["System"] or ["Data"] for a macOS install.
fn roles(device: &str) -> Vec<String> {
    let name = device.strip_prefix("/dev/").unwrap_or(device);
    let Some(name) = Some(name).filter(|n| n.starts_with("disk")).and_then(|n| CString::new(n).ok()) else {
        return Vec::new();
    };
    let key = CFString::from_static_string("Role");
    // SAFETY: the lookup consumes the matching dictionary, the service is
    // released, and the property is ours to release, which `CFType` does.
    let property = unsafe {
        let matching = IOBSDNameMatching(0, 0, name.as_ptr());
        if matching.is_null() {
            return Vec::new();
        }
        let service = IOServiceGetMatchingService(0, matching);
        if service == 0 {
            return Vec::new();
        }
        let property = IORegistryEntryCreateCFProperty(service, key.as_concrete_TypeRef(), std::ptr::null(), 0);
        IOObjectRelease(service);
        if property.is_null() {
            return Vec::new();
        }
        CFType::wrap_under_create_rule(property)
    };
    let Some(roles) = property.downcast::<CFArray>() else { return Vec::new() };
    // SAFETY: an array's items are Core Foundation objects.
    roles
        .iter()
        .filter_map(|r| unsafe { CFType::wrap_under_get_rule(*r) }.downcast::<CFString>())
        .map(|r| r.to_string())
        .collect()
}

pub(super) fn drive(table: &MountTable, path: &str) -> Option<DriveFacts> {
    let rest = path.strip_prefix("/Volumes/")?;
    let mount = table.of(path)?;
    if !mount.path.starts_with("/Volumes/") {
        let name = rest.split('/').next().unwrap_or(rest);
        // "/Volumes/Macintosh HD" is a link to "/": the startup disk.
        // Anything else there without a mount is a drive that's gone.
        let there = std::fs::symlink_metadata(join("/Volumes", name)).is_ok();
        return (!there).then(|| DriveFacts { is_connected: false, ..DriveFacts::new(&join("/Volumes", name), name) });
    }
    let mut facts = DriveFacts::new(&mount.path, paths::name(&mount.path));
    facts.is_read_only = mount.is_read_only;
    // A share is never cleaned, so nothing more is asked of it: every
    // question goes over the network and hangs while it's unreachable.
    facts.is_local = mount.is_local;
    if !mount.is_local {
        return Some(facts);
    }
    let roles = roles(&mount.source);
    let role = |name: &str| roles.iter().any(|r| r == name);
    let has = |file: &str| paths::exists(&join(&mount.path, file));
    facts.is_backup = mount.path.starts_with("/Volumes/.timemachine") || role("Backup") || has("Backups.backupdb");
    let holds_macos = role("System")
        || role("Data")
        || has("System/Library/CoreServices/SystemVersion.plist")
        || ["Users", "Library", "private"].iter().all(|f| has(f));
    facts.holds_system = holds_macos.then_some("macOS");
    Some(facts)
}

/// APFS roles macOS uses for its own plumbing.
const SYSTEM_ROLES: [&str; 11] = [
    "Preboot",
    "Recovery",
    "VM",
    "Update",
    "Hardware",
    "xART",
    "Baseband",
    "Prelinked",
    "Enterprise",
    "Installer",
    "Backup",
];

pub(super) fn mounted(_: &MountTable) -> (Vec<MountedVolume>, Vec<UnsupportedVolume>) {
    let startup = crate::walker::device(paths::volume_root());
    let (mut indexable, mut unsupported) = (Vec::new(), Vec::new());
    for fs in table() {
        let mount = mount(&fs);
        if fs.f_flags & HIDDEN != 0
            || mount.path == "/"
            || mount.path.starts_with("/System/Volumes/")
            || mount.path.starts_with("/Volumes/.timemachine")
        {
            continue;
        }
        let name = paths::name(&mount.path).to_owned();
        if !mount.is_local {
            unsupported.push(UnsupportedVolume {
                name,
                path: mount.path,
                reason: "Network drives aren't supported yet.".into(),
            });
            continue;
        }
        let device = crate::walker::device(&mount.path);
        let has = |file: &str| paths::exists(&join(&mount.path, file));
        if device.is_none()
            || device == startup
            || roles(&mount.source).iter().any(|r| SYSTEM_ROLES.contains(&r.as_str()))
            || has("Backups.backupdb")
            || has(".com.apple.timemachine.donotpresent")
        {
            continue;
        }
        let Some(id) = identifier(&mount.path) else {
            let reason = "This drive has no identifier, so Ballast can't keep an index for it.".into();
            unsupported.push(UnsupportedVolume { name, path: mount.path, reason });
            continue;
        };
        let capacity = platform::capacity(&mount.path).unwrap_or(platform::Capacity { free: 0, total: 0 });
        indexable.push(MountedVolume {
            id,
            name,
            format: format_name(&mount.format),
            is_read_only: mount.is_read_only,
            // The formats that keep their change history across unplugging.
            is_journaled: matches!(mount.format.as_str(), "apfs" | "hfs"),
            is_removable: mount.path.starts_with("/Volumes/"),
            total: capacity.total,
            free: capacity.free,
            device: device.unwrap_or(0),
            path: mount.path,
        });
    }
    (indexable, unsupported)
}

/// "/Volumes/Drive/.Trashes/501", where Move to Trash puts items from that
/// drive.
pub(super) fn trashes(table: &MountTable) -> Vec<String> {
    // SAFETY: takes no arguments and can't fail.
    let user = unsafe { libc::getuid() };
    let mounts = table.mounts().iter().filter(|m| m.path.starts_with("/Volumes/") && m.is_local && !m.is_read_only);
    mounts
        .filter(|m| crate::trash::is_real_folder(&join(&m.path, ".Trashes")))
        .map(|m| join(&m.path, &format!(".Trashes/{user}")))
        .filter(|t| crate::trash::is_real_folder(t))
        .collect()
}
