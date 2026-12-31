use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub(super) use super::unix::{capacity, local_offset};

/// A line of /proc/self/mountinfo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub path: String,
    pub fs_type: String,
    /// "/dev/nvme0n1p2", or whatever the file system calls its source.
    pub source: String,
    pub read_only: bool,
}

pub fn mounts() -> Vec<Mount> {
    parse_mounts(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())
}

pub(crate) fn parse_mounts(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (before, after) = line.split_once(" - ")?;
            let mut before = before.split(' ').skip(4);
            let (path, options) = (before.next()?, before.next()?);
            let mut after = after.split(' ');
            let (fs_type, source) = (after.next()?, after.next()?);
            Some(Mount {
                path: unescaped(path),
                fs_type: fs_type.to_owned(),
                source: unescaped(source),
                read_only: options.split(',').any(|o| o == "ro"),
            })
        })
        .collect()
}

/// Spaces, tabs, newlines and backslashes are written as octal: `\040`.
fn unescaped(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'\\').then(|| text.get(at + 1..at + 4)).flatten();
        if let Some(byte) = code.and_then(|c| u8::from_str_radix(c, 8).ok()) {
            out.push(byte);
            at += 4;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The mount holding `path`: the deepest one, and of those stacked on one
/// folder the last, which hides the others.
pub fn mount_of<'a>(path: &str, mounts: &'a [Mount]) -> Option<&'a Mount> {
    mounts.iter().filter(|m| m.path == path || crate::paths::is_inside(path, &m.path)).max_by_key(|m| m.path.len())
}

pub(super) fn is_rotational(path: &str) -> Option<bool> {
    let device = std::fs::symlink_metadata(path).ok()?.dev();
    let mut block = block_folder(device);
    if block.is_none() {
        // Btrfs and ZFS report a made-up device; ask about the real one.
        let mounts = mounts();
        let source = &mount_of(&crate::paths::canonical(path), &mounts)?.source;
        block = block_folder(std::fs::metadata(source).ok()?.rdev());
    }
    let block = block?;
    // A partition's queue is its disk's.
    [block.join("queue/rotational"), block.join("../queue/rotational")]
        .iter()
        .find_map(|file| std::fs::read_to_string(file).ok())
        .map(|text| text.trim() == "1")
}

pub(super) fn volume_id(path: &str) -> Option<String> {
    let mounts = mounts();
    let source = std::fs::canonicalize(&mount_of(&crate::paths::canonical(path), &mounts)?.source).ok()?;
    std::fs::read_dir("/dev/disk/by-uuid").ok()?.flatten().find_map(|entry| {
        let same = std::fs::canonicalize(entry.path()).ok()? == source;
        same.then(|| entry.file_name().to_string_lossy().into_owned())
    })
}

fn block_folder(device: u64) -> Option<PathBuf> {
    let link = format!("/sys/dev/block/{}:{}", libc::major(device), libc::minor(device));
    std::fs::canonicalize(Path::new(&link)).ok()
}

pub(super) fn run_in_background() {
    const WHO_PROCESS: i32 = 1;
    const IDLE: i32 = 3 << 13;
    // SAFETY: plain numbers; failing leaves the priority as it was.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 19);
        libc::syscall(libc::SYS_ioprio_set, WHO_PROCESS, 0, IDLE);
    }
}

/// Linux keeps both priorities per thread, so this is the same call.
pub(super) fn run_thread_in_background() {
    run_in_background();
}

pub(super) fn rename_without_replacing(from: &Path, to: &Path) -> std::io::Result<()> {
    super::unix::rename_without_replacing(from, to, |from, to| {
        // SAFETY: both are NUL-terminated. Called by number: musl and older
        // C libraries have no function for it.
        unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            ) as i32
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_mount_table() {
        let text = "22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/nvme0n1p2 rw,ssd\n\
                    90 22 8:1 / /media/My\\040Drive ro,nosuid shared:2 master:1 - ext4 /dev/sda1 ro\n\
                    nonsense\n";
        let mounts = parse_mounts(text);
        assert_eq!(mounts.len(), 2);
        assert_eq!((mounts[1].path.as_str(), mounts[1].read_only), ("/media/My Drive", true));
        assert_eq!(mount_of("/media/My Drive/x", &mounts).unwrap().fs_type, "ext4");
        assert_eq!(mount_of("/media/My Drives", &mounts).unwrap().fs_type, "btrfs");
    }
}
