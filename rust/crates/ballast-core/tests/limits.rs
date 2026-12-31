//! What Ballast may cost the computer it runs on. These fail when a change
//! makes a scan use more memory or write more to the disk, not when a machine
//! is slow. Alone in their process, so its figures are theirs.
#![cfg(unix)]

use ballast_core::exclusions::Exclusions;
use ballast_core::index::{self, IndexDb, Mode};
use ballast_core::reader::Reader;
use ballast_core::scan::{self, IndexTarget, Job};
use ballast_core::walker;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const FOLDERS: i64 = 40_000;
/// Names of hard-linked files, as pnpm and Homebrew leave by the hundred thousand.
const LINKS: i64 = 80_000;

/// Most memory this process has used, in bytes.
fn peak_memory() -> i64 {
    // Linux's `getrusage` counts what this process was started from, too.
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        let peak = status.lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap();
        return peak.trim().trim_end_matches(" kB").parse::<i64>().unwrap() * 1024;
    }
    // SAFETY: `usage` is plain data, filled in by the call.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &mut usage), 0);
        usage
    };
    usage.ru_maxrss
}

/// Memory this process has now, in bytes.
fn memory_now() -> i64 {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: `info` is plain data of the kind asked for, filled in by the call.
        unsafe {
            let mut info: libc::rusage_info_v4 = std::mem::zeroed();
            let into = (&raw mut info).cast();
            assert_eq!(libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, into), 0);
            info.ri_resident_size as i64
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let now = status.lines().find_map(|l| l.strip_prefix("VmRSS:")).unwrap();
        now.trim().trim_end_matches(" kB").parse::<i64>().unwrap() * 1024
    }
}

/// Past the test runner, which hides what passing tests print: the figures
/// are worth reading before they reach the limit.
fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

/// Bytes this process has handed to `write`, where the system says.
fn written() -> i64 {
    let io = std::fs::read_to_string("/proc/self/io").unwrap_or_default();
    io.lines().find_map(|l| l.strip_prefix("wchar: ")).map_or(0, |n| n.parse().unwrap())
}

#[test]
fn a_scan_stays_within_its_limits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("disk");
    for outer in 0..FOLDERS / 200 {
        for inner in 0..199 {
            let folder = root.join(format!("project-{outer}/package-{inner}"));
            std::fs::create_dir_all(&folder).unwrap();
            for name in ["index.js", "readme.md"] {
                std::fs::write(folder.join(name), "x").unwrap();
            }
            for name in ["linked.js", "linked.d.ts"] {
                std::fs::hard_link(folder.join("index.js"), folder.join(name)).unwrap();
            }
        }
    }
    let target = IndexTarget {
        index: dir.path().join("x.sqlite").to_str().unwrap().to_owned(),
        root: root.to_str().unwrap().to_owned(),
        device: walker::device(root.to_str().unwrap()).unwrap(),
        volume: None,
        excluded: Exclusions::default(),
    };
    let (memory, before) = (peak_memory(), written());
    // The most memory while measuring, and while saving the index.
    let (phase, done, start) = (AtomicUsize::new(0), AtomicBool::new(false), memory_now());
    let mut most = [0; 2];
    let folders = std::thread::scope(|threads| {
        threads.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                let most = &mut most[phase.load(Ordering::Relaxed)];
                *most = (memory_now() - start).max(*most);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        let report = |status: scan::ScanStatus| {
            if status.title == "Saving index" {
                say(&format!("{} KB of memory between the two", (memory_now() - start) / 1000));
                phase.store(1, Ordering::Relaxed);
            }
        };
        let folders = scan::full_scan(&target, &Job { report: &report, ..Default::default() });
        done.store(true, Ordering::Relaxed);
        folders.unwrap() as i64
    });
    let (memory, wrote) = (peak_memory() - memory, written() - before);
    say(&format!("{} KB while measuring, {} KB while saving", most[0] / 1000, most[1] / 1000));
    say(&format!("{} KB kept afterwards", (memory_now() - start) / 1000));
    let size = std::fs::metadata(&target.index).unwrap().len() as i64;
    say(&format!(
        "{folders} folders: {} KB of memory, {} KB written, {} KB index",
        memory / 1000,
        wrote / 1000,
        size / 1000
    ));
    assert!(folders > FOLDERS * 9 / 10);
    // SQLite's cache and the threads' buffers, then a little for each folder
    // and each name of a linked file.
    assert!(memory < 5_000_000 + folders * 70 + LINKS * 30, "{memory} bytes of memory");
    assert!(size < folders * 160, "{size} bytes of index");
    // The index once, and its log at most once more.
    assert!(wrote < size * 5 / 2, "{wrote} bytes written for an index of {size}");

    // Asking questions writes nothing.
    let before = written();
    let reader = Reader::new(index::open_existing(&target.index).unwrap(), false);
    reader.overview().unwrap();
    reader.artifacts().unwrap();
    reader.hotspots(10, 1).unwrap();
    drop(reader);
    assert!(written() - before < 1000, "reading wrote {}", written() - before);

    // One changed folder: its row and those above it, not the index again.
    let changed = root.join("project-7/package-7");
    std::fs::write(changed.join("new.bin"), vec![1; 50_000]).unwrap();
    IndexDb::open(&target.index, Mode::Write).unwrap().close().unwrap();
    let before = written();
    let changed = [changed.to_str().unwrap().to_owned()];
    scan::rescan(&target, &changed, "Measuring", &Job::default()).unwrap();
    say(&format!("one folder rescanned: {} KB written", (written() - before) / 1000));
    assert!(written() - before < 200_000, "{} bytes written for one folder", written() - before);
}
