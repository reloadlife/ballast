//! Deleted files that a running program still has open: their space comes
//! back when it closes them or quits. Ballast only says who; it never stops
//! anything.

use serde::Serialize;

/// A program holding less isn't worth a row.
pub const FLOOR: i64 = 50 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Holder {
    pub pid: u32,
    pub name: String,
    pub bytes: i64,
    pub files: usize,
}

/// Who holds at least `floor` bytes, biggest first. Other accounts' programs
/// can't be looked into. Windows doesn't let an open file be deleted.
pub fn scan(floor: i64) -> Vec<Holder> {
    #[cfg(target_os = "macos")]
    {
        use crate::command::{Run, environment};
        // It ends with an error when it couldn't look into some program, so
        // what it printed is what counts.
        let run = Run::new("/usr/sbin/lsof", ["-nP", "+L1", "-F", "pcnfDsik"])
            .timeout(std::time::Duration::from_secs(10))
            .environment(environment::diagnostics());
        run.output().map(|output| parse(&output.text(), floor)).unwrap_or_default()
    }
    #[cfg(target_os = "linux")]
    {
        linux(floor)
    }
    #[cfg(windows)]
    {
        let _ = floor;
        Vec::new()
    }
}

fn worth_listing(mut holders: Vec<Holder>, floor: i64) -> Vec<Holder> {
    holders.retain(|h| h.bytes >= floor);
    for holder in &mut holders {
        if holder.name.is_empty() {
            holder.name = format!("PID {}", holder.pid);
        }
    }
    holders.sort_by_key(|h| (std::cmp::Reverse(h.bytes), h.pid));
    holders
}

/// `lsof -F` output: a letter and a value on each line; "p" starts a
/// program and "f" a file.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse(output: &str, floor: i64) -> Vec<Holder> {
    #[derive(Default)]
    struct File<'a> {
        device: &'a str,
        inode: &'a str,
        bytes: i64,
        links: i64,
    }
    let mut holders: Vec<Holder> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut file = File::default();
    // An empty "f" at the end finishes the last file.
    for line in output.lines().chain(["f"]) {
        let Some(value) = line.get(1..) else { continue };
        match line.as_bytes()[0] {
            b'D' => file.device = value,
            b'i' => file.inode = value,
            b's' => file.bytes = value.parse().unwrap_or(0),
            b'k' => file.links = value.parse().unwrap_or(0),
            b'c' => {
                if let Some(holder) = holders.last_mut() {
                    holder.name = value.to_owned();
                }
            }
            b'p' | b'f' => {
                let done = std::mem::take(&mut file);
                // Open twice, or in two programs, it's still one file.
                let is_known = !done.device.is_empty() && !done.inode.is_empty();
                if done.bytes > 0
                    && done.links <= 0
                    && let Some(holder) = holders.last_mut()
                    && (!is_known || seen.insert((done.device, done.inode)))
                {
                    holder.bytes += done.bytes;
                    holder.files += 1;
                }
                if line.starts_with('p') {
                    let pid = value.parse().unwrap_or(0);
                    holders.push(Holder { pid, name: String::new(), bytes: 0, files: 0 });
                }
            }
            _ => {}
        }
    }
    worth_listing(holders, floor)
}

#[cfg(target_os = "linux")]
fn linux(floor: i64) -> Vec<Holder> {
    use std::os::unix::fs::MetadataExt;

    let mut holders = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for process in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = process.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        let (mut bytes, mut files) = (0, 0);
        for file in std::fs::read_dir(process.path().join("fd")).into_iter().flatten().flatten() {
            let path = file.path();
            let is_deleted =
                std::fs::read_link(&path).is_ok_and(|to| to.as_os_str().as_encoded_bytes().ends_with(b" (deleted)"));
            if !is_deleted {
                continue;
            }
            // Through the link: the open file itself, not its old name.
            let Ok(info) = std::fs::metadata(&path) else { continue };
            let counts = info.is_file() && info.nlink() == 0 && info.blocks() > 0;
            if counts && !is_in_memory(&path) && seen.insert((info.dev(), info.ino())) {
                bytes += info.blocks() as i64 * 512;
                files += 1;
            }
        }
        if files > 0 {
            let name = std::fs::read_to_string(process.path().join("comm")).unwrap_or_default();
            holders.push(Holder { pid, name: name.trim().to_owned(), bytes, files });
        }
    }
    worth_listing(holders, floor)
}

/// Shared memory and /tmp in memory take no disk space.
#[allow(clippy::unnecessary_cast)] // types differ between processors
#[cfg(target_os = "linux")]
fn is_in_memory(path: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `path` is NUL-terminated; `fs` is read only once filled in.
    let kind = unsafe {
        if libc::statfs(path.as_ptr(), fs.as_mut_ptr()) != 0 {
            return false;
        }
        fs.assume_init().f_type
    };
    [libc::TMPFS_MAGIC as i64, libc::HUGETLBFS_MAGIC as i64].contains(&(kind as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_deleted_file_counts_once() {
        let output = "p101\ncChrome Helper\nf14\nD0x1000004\ni999111\ns400000000\nk0\nn/tmp/deleted\n\
            f15\nD0x1000004\ni999111\ns400000000\nk0\nn/tmp/deleted\n\
            f16\nD0x1000004\ni999222\ns100000000\nk1\nn/tmp/still-linked\n\
            p202\nclogd\nf4\nD0x1000004\ni888111\ns200000000\nk0\nn/private/var/log/rotated.log\n\
            p303\nf4\nD0x1000004\ni777\ns1000\nk0\n";
        let holder = |pid, name: &str, bytes| Holder { pid, name: name.into(), bytes, files: 1 };
        let expected = [holder(101, "Chrome Helper", 400_000_000), holder(202, "logd", 200_000_000)];
        assert_eq!(parse(output, 50_000_000), expected);
        assert_eq!(parse(output, 1)[2], holder(303, "PID 303", 1000));
        assert!(parse("", 0).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn finds_a_deleted_file_this_process_holds() {
        use std::io::Write;
        use std::os::unix::fs::MetadataExt;
        // Not /tmp, which can be in memory.
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")).unwrap();
        let path = dir.path().join("deleted");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&vec![7; 300_000]).unwrap();
        file.sync_all().unwrap();
        let own = || scan(1).into_iter().find(|h| h.pid == std::process::id());
        assert!(own().is_none_or(|h| h.bytes < 300_000));
        std::fs::remove_file(&path).unwrap();
        if !is_in_memory(dir.path()) {
            assert!(own().expect("held open").bytes >= file.metadata().unwrap().blocks() as i64 * 512);
        }
    }
}
