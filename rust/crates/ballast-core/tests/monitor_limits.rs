//! What watching the computer may cost it. Alone in its process, so the
//! figures are the monitor's own.
#![cfg(unix)]

use ballast_core::monitor::Monitor;
use ballast_core::monitor::history::History;

fn usage() -> libc::rusage {
    // SAFETY: plain data, filled in by the call.
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &mut usage), 0);
        usage
    }
}

fn peak_memory(usage: &libc::rusage) -> i64 {
    let unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
    usage.ru_maxrss * unit
}

fn seconds(usage: &libc::rusage) -> f64 {
    let of = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    of(usage.ru_utime) + of(usage.ru_stime)
}

/// Bytes this process has handed to `write`, where the system says.
fn written() -> i64 {
    let io = std::fs::read_to_string("/proc/self/io").unwrap_or_default();
    io.lines().find_map(|l| l.strip_prefix("wchar: ")).map_or(0, |n| n.parse().unwrap())
}

#[test]
fn watching_costs_next_to_nothing() {
    const SAMPLES: i32 = 200;
    let mut monitor = Monitor::new();
    let snapshot = (0..10).map(|_| monitor.sample()).last().unwrap();
    let (before, wrote) = (usage(), written());
    (0..SAMPLES).for_each(|_| drop(monitor.sample()));
    let (after, wrote) = (usage(), written() - wrote);
    let each = (seconds(&after) - seconds(&before)) / f64::from(SAMPLES);
    let grown = peak_memory(&after) - peak_memory(&before);
    println!("{:.2} ms a sample, {} KB of memory more", each * 1e3, grown / 1000);
    assert!(grown < 2_000_000, "{grown} bytes more after {SAMPLES} samples");
    assert_eq!(wrote, 0, "measuring writes nothing");
    // Generous, since other tests' machines are busy: 3% of one core at
    // the shortest interval there is.
    assert!(each < 0.03, "{each} seconds a sample");

    // An hour's history, at a sample a second.
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::at(dir.path().join("h.sqlite").to_str().unwrap());
    let wrote = written();
    for second in 0..3600 {
        let mut now = snapshot.clone();
        now.at += f64::from(second);
        history.record(&now).unwrap();
    }
    history.flush().unwrap();
    let wrote = written() - wrote;
    println!("{} KB written in an hour", wrote / 1000);
    assert!(wrote < 1_500_000, "{wrote} bytes written");
}
