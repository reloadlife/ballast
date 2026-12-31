//! Where a full scan's time and memory go:
//!
//!     cargo run --release -p ballast-core --example scan_speed -- <folder> [threads…]
//!
//! Walks `folder` with each number of threads, then scans it into an index
//! that is thrown away. Changes nothing in the folder.

use std::sync::Mutex;
use std::time::Instant;

use ballast_core::exclusions::Exclusions;
use ballast_core::scan::{self, IndexTarget, Job};
use ballast_core::walker::{self, Threads, WalkOptions};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let root = arguments.next().expect("which folder?");
    let root = std::fs::canonicalize(root).unwrap().to_str().unwrap().to_owned();
    for threads in arguments.map(|n| n.parse().expect("a number of threads")) {
        let options = WalkOptions { threads: Threads::Exactly(threads), ..Default::default() };
        let (start, mut folders, mut files, mut bytes) = (Instant::now(), 0, 0, 0);
        let listed = Mutex::new(start);
        let progress = |_| *listed.lock().unwrap() = Instant::now();
        walker::walk(&root, &WalkOptions { progress: &progress, ..options }, |node| {
            folders += 1;
            files += node.own_files;
            bytes += node.own;
            Ok(())
        })
        .unwrap();
        // The last report comes when every folder has been listed.
        let listed = listed.lock().unwrap().duration_since(start);
        println!(
            "{threads} threads: {folders} folders, {files} files, {bytes} bytes, listed in {listed:.2?}, put in order by {:.2?}",
            start.elapsed()
        );
    }

    let folder = std::env::temp_dir().join(format!("ballast-speed-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let index = folder.join("x.sqlite");
    let target = IndexTarget {
        index: index.to_str().unwrap().to_owned(),
        device: walker::device(&root).unwrap(),
        root,
        volume: None,
        excluded: Exclusions::default(),
    };
    let start = Instant::now();
    let (listed, saving) = (Mutex::new(start), Mutex::new(start));
    let report = |status: scan::ScanStatus| {
        *if status.walk.is_some() { &listed } else { &saving }.lock().unwrap() = Instant::now();
    };
    let folders = scan::full_scan(&target, &Job { report: &report, ..Default::default() }).unwrap();
    let since = |at: &Mutex<Instant>| at.lock().unwrap().duration_since(start);
    println!(
        "full scan: {folders} folders, listed in {:.2?}, rows written by {:.2?}, done in {:.2?}, {} KB index",
        since(&listed),
        since(&saving),
        start.elapsed(),
        std::fs::metadata(&index).unwrap().len() / 1000
    );
    std::fs::remove_dir_all(&folder).unwrap();
}
