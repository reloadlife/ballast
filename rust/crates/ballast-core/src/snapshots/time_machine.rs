//! Time Machine's local snapshots: copies of files macOS keeps between
//! backups. Asking it to drop them can't be undone, so only a person does.
//! Backups on a backup disk aren't touched. It never asks for more rights.

use std::time::Duration;

use crate::command::{CommandError, Run, environment};
use crate::system::{System, plural};
use crate::{Error, Result, format, status};

/// What thinning did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thinned {
    pub count: usize,
    pub freed: i64,
}

impl Thinned {
    pub fn message(&self) -> String {
        if self.count == 0 {
            return "macOS kept its local snapshots: none could be removed right now.".into();
        }
        let removed = format!("Removed {}.", plural(self.count, "local snapshot"));
        if self.freed < 1 << 20 {
            format!("{removed} macOS is still reclaiming the space.")
        } else {
            format!("{removed} {} came back.", format::bytes(self.freed))
        }
    }
}

/// Fails on systems without them.
pub fn supported() -> Result<()> {
    if System::CURRENT == System::Mac {
        return Ok(());
    }
    Err(Error::other("Only macOS has Time Machine's local snapshots. `ballast snapshots` lists what this system has."))
}

/// Asks macOS to drop as many as it can. Takes up to ten minutes.
pub fn thin() -> Result<Thinned> {
    supported()?;
    let free = || status::capacity().map_or(0, |c| c.free);
    let before = free();
    let run = Run::new("/usr/bin/tmutil", ["thinlocalsnapshots", "/", "999999999999", "4"])
        .timeout(Duration::from_secs(600))
        .environment(environment::diagnostics());
    let output = run.output().map_err(|e| match e {
        CommandError::Launch { .. } => Error::other("Couldn't run tmutil."),
        e => Error::other(e.to_string()),
    })?;
    let text = format!("{}\n{}", output.text(), output.errors());
    if !output.succeeded() {
        return Err(Error::other(failure(&text)));
    }
    // APFS hands the space back a moment after the snapshots go.
    std::thread::sleep(Duration::from_secs(2));
    Ok(Thinned { count: count(&text), freed: (free() - before).max(0) })
}

/// How many `tmutil` says it removed: a line with each one's date,
/// "2026-09-27-093012", or its whole name.
fn count(output: &str) -> usize {
    let is_date = |line: &str| {
        let date = line.strip_prefix("com.apple.TimeMachine.").unwrap_or(line);
        let date = date.strip_suffix(".local").unwrap_or(date);
        let parts: Vec<&str> = date.split('-').collect();
        let lengths: Vec<usize> = parts.iter().map(|p| p.len()).collect();
        lengths == [4, 2, 2, 6] && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
    };
    output.lines().filter(|l| is_date(l.trim())).count()
}

fn failure(output: &str) -> String {
    let lower = output.to_lowercase();
    if ["as root", "privilege", "not permitted", "administrator"].iter().any(|w| lower.contains(w)) {
        return "macOS needs an administrator to remove these snapshots. In Terminal, run: sudo tmutil thinlocalsnapshots / 999999999999 4".into();
    }
    match output.lines().map(str::trim).rfind(|l| !l.is_empty()) {
        Some(last) => format!("Time Machine couldn't remove the snapshots: {last}"),
        None => "Time Machine couldn't remove the snapshots.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_what_was_removed() {
        assert_eq!(count("Thinned local snapshots:\n2026-09-27-093012\n  2026-09-28-101510\n"), 2);
        assert_eq!(count("com.apple.TimeMachine.2026-09-28-101510.local\n"), 1);
        assert_eq!(count("Thinned local snapshots:\ncom.apple.os.update-MSUPrepareUpdate\n"), 0);
    }

    #[test]
    fn says_what_happened_in_plain_words() {
        assert!(failure("tmutil: thinlocalsnapshots requires root privileges.").contains("administrator"));
        assert!(failure("Something else\n").ends_with(": Something else"));
        assert!(Thinned { count: 0, freed: 0 }.message().contains("none could be removed"));
        assert!(Thinned { count: 2, freed: 3 << 30 }.message().starts_with("Removed 2 local snapshots. 3"));
        assert!(Thinned { count: 1, freed: 0 }.message().contains("still reclaiming"));
        assert_eq!(supported().is_ok(), cfg!(target_os = "macos"));
    }
}
