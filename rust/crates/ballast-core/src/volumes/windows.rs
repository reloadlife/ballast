use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows_sys::Win32::System::SystemServices::FILE_READ_ONLY_VOLUME;

use super::*;
use crate::platform;

const NO_ROOT: u32 = 1;
const REMOVABLE: u32 = 2;
const FIXED: u32 = 3;
const REMOTE: u32 = 4;

fn wide(text: &str) -> Vec<u16> {
    text.replace('/', "\\").encode_utf16().chain([0]).collect()
}

fn kind(root: &str) -> u32 {
    // SAFETY: NUL-terminated. Answers from the drive letter, not the drive.
    unsafe { GetDriveTypeW(wide(root).as_ptr()) }
}

/// The label, the format and whether it's read-only.
fn information(root: &str) -> Option<(String, String, bool)> {
    let (mut label, mut format, mut flags) = ([0u16; 64], [0u16; 32], 0u32);
    let root = wide(root);
    // SAFETY: NUL-terminated, and the lengths are the buffers'.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut flags,
            format.as_mut_ptr(),
            format.len() as u32,
        )
    };
    let text = |w: &[u16]| String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]);
    (ok != 0).then(|| (text(&label), text(&format), flags & FILE_READ_ONLY_VOLUME != 0))
}

pub(super) fn mounts() -> Vec<Mount> {
    // SAFETY: takes no arguments.
    let letters = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| letters & (1 << i) != 0)
        .map(|i| {
            let path = format!("{}:/", (b'A' + i) as char);
            let is_local = kind(&path) != REMOTE;
            // A share that's gone takes half a minute to say so.
            let (_, format, is_read_only) = is_local.then(|| information(&path)).flatten().unwrap_or_default();
            Mount { source: path.clone(), format, is_local, is_read_only, path }
        })
        .collect()
}

pub(super) fn drive(table: &MountTable, path: &str) -> Option<DriveFacts> {
    let root = format!("{}/", path.get(..2)?.to_uppercase());
    // The home folder's drive follows the home folder's rules.
    if [paths::volume_root(), paths::home()]
        .iter()
        .any(|own| own.get(..2).is_some_and(|d| d.eq_ignore_ascii_case(&root[..2])))
    {
        return None;
    }
    let Some(mount) = table.mounts().iter().find(|m| m.path == root) else {
        return Some(DriveFacts { is_connected: false, ..DriveFacts::new(&root, &root[..2]) });
    };
    let kind = kind(&root);
    let mut facts = DriveFacts::new(&root, &root[..2]);
    facts.is_local = mount.is_local;
    if !mount.is_local {
        return Some(facts);
    }
    let Some((label, _, is_read_only)) = information(&root).filter(|_| kind != NO_ROOT) else {
        facts.is_connected = false;
        return Some(facts);
    };
    if !label.is_empty() {
        facts.name = format!("{label} ({})", &root[..2]);
    }
    facts.is_read_only = is_read_only || !matches!(kind, FIXED | REMOVABLE);
    facts.holds_system = paths::exists(&join(&root, "Windows/System32")).then_some("Windows");
    Some(facts)
}

pub(super) fn mounted(table: &MountTable) -> (Vec<MountedVolume>, Vec<UnsupportedVolume>) {
    let (mut indexable, mut unsupported) = (Vec::new(), Vec::new());
    for mount in table.mounts().iter().filter(|m| m.path != paths::volume_root()) {
        let letter = mount.path[..2].to_owned();
        if !mount.is_local {
            unsupported.push(UnsupportedVolume {
                name: letter,
                path: mount.path.clone(),
                reason: "Network drives aren't supported yet.".into(),
            });
            continue;
        }
        let kind = kind(&mount.path);
        let Some((label, format, is_read_only)) =
            information(&mount.path).filter(|_| matches!(kind, FIXED | REMOVABLE))
        else {
            continue;
        };
        let Some(id) = identifier(&mount.path) else { continue };
        let capacity = platform::capacity(&mount.path).unwrap_or(platform::Capacity { free: 0, total: 0 });
        indexable.push(MountedVolume {
            id,
            name: if label.is_empty() { letter } else { label },
            path: mount.path.clone(),
            format: format_name(&format),
            is_read_only,
            is_journaled: false,
            is_removable: kind == REMOVABLE,
            total: capacity.total,
            free: capacity.free,
            device: crate::walker::device(&mount.path).unwrap_or(0),
        });
    }
    (indexable, unsupported)
}

pub(super) fn trashes(table: &MountTable) -> Vec<String> {
    let Some(user) = crate::trash::user_folder() else { return Vec::new() };
    let mounts = table.mounts().iter().filter(|m| m.is_local && !m.is_read_only && m.path != paths::volume_root());
    mounts.map(|m| format!("{}$Recycle.Bin/{user}", m.path)).filter(|t| paths::exists(t)).collect()
}
