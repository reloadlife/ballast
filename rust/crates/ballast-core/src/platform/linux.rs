use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub use super::mountinfo::{Mount, mount_of};
pub(super) use super::unix::{capacity, local_offset};

pub fn mounts() -> Vec<Mount> {
    super::mountinfo::parse_mounts(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())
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
