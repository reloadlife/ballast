//! Which folders changed while Ballast wasn't looking.
//!
//! macOS keeps that log anyway (FSEvents). Linux keeps none, and Windows'
//! journal needs an administrator, so there an update is a full scan.

#[cfg(target_os = "macos")]
mod macos;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Change {
    pub path: String,
    /// The log merged too much and wants the whole subtree rechecked.
    pub recursive: bool,
}

/// How a replay ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Every distinct folder that changed, once each, sorted by path.
    Changes(Vec<Change>),
    /// More distinct folders than the limit: the replay stopped there.
    TooMany(usize),
    /// Dropped events, wrapped ids or a moved root.
    HistoryLost,
    TimedOut {
        events: usize,
    },
    /// There's no log to read, or it couldn't be opened.
    Unavailable,
}

type Normalize<'a> = Box<dyn Fn(&str) -> Option<String> + Send + Sync + 'a>;

/// Turns raw events into distinct folders as they arrive: drops what
/// `normalize` rejects, merges repeats, and skips folders inside one already
/// marked for a recursive recheck. An afternoon's history is 100k+ events
/// naming a few thousand folders.
pub struct Accumulator<'a> {
    normalize: Normalize<'a>,
    limit: usize,
    folders: HashMap<String, bool>,
    recursive: HashSet<String>,
    events: usize,
}

impl<'a> Accumulator<'a> {
    pub fn new(limit: usize, normalize: impl Fn(&str) -> Option<String> + Send + Sync + 'a) -> Self {
        Self { normalize: Box::new(normalize), limit, folders: HashMap::new(), recursive: HashSet::new(), events: 0 }
    }

    pub fn events(&self) -> usize {
        self.events
    }

    pub fn is_full(&self) -> bool {
        self.folders.len() > self.limit
    }

    pub fn len(&self) -> usize {
        self.folders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    pub fn add(&mut self, raw: &str, recursive: bool) {
        self.events += 1;
        let Some(path) = (self.normalize)(raw) else { return };
        if self.is_covered(&path) {
            return;
        }
        if recursive {
            self.recursive.insert(path.clone());
            self.folders.insert(path, true);
        } else {
            self.folders.entry(path).or_insert(false);
        }
    }

    fn is_covered(&self, path: &str) -> bool {
        !self.recursive.is_empty()
            && std::iter::successors(crate::paths::parent(path), |p| crate::paths::parent(p))
                .any(|p| self.recursive.contains(p))
    }

    pub fn into_changes(self) -> Vec<Change> {
        let mut changes: Vec<_> =
            self.folders.into_iter().map(|(path, recursive)| Change { path, recursive }).collect();
        changes.sort();
        changes
    }
}

/// Strips the trailing slash the log puts on folder paths.
pub fn trimmed(path: &str) -> &str {
    let cut = path.trim_end_matches('/');
    if cut.is_empty() && !path.is_empty() { "/" } else { cut }
}

/// How long a replay may take. History arrives in bursts, so the wait goes
/// on while events keep coming, up to `ceiling`.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub timeout: Duration,
    /// How long a pause still counts as "arriving".
    pub quiet: Duration,
    pub ceiling: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self { timeout: Duration::from_secs(60), quiet: Duration::from_secs(15), ceiling: Duration::from_secs(600) }
    }
}

/// What an update asks the log for.
pub struct Request<'a> {
    pub root: &'a str,
    /// Set for a drive that carries its own history from mount to mount.
    pub device: Option<u64>,
    pub since: u64,
    pub accumulator: Accumulator<'a>,
}

/// Replays the log. `progress` gets the number of raw events so far, a few
/// times a second, on the calling thread.
pub fn replay(request: Request, timing: Timing, progress: &mut dyn FnMut(usize)) -> Outcome {
    #[cfg(target_os = "macos")]
    {
        macos::replay(request, timing, progress)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (request, timing, progress);
        Outcome::Unavailable
    }
}

/// The log's position now.
pub fn current_event() -> u64 {
    #[cfg(target_os = "macos")]
    {
        macos::current_event()
    }
    #[cfg(not(target_os = "macos"))]
    {
        0
    }
}

/// Identifies a volume's log. Saved positions only mean something while it
/// stays the same. None where there's no log.
pub fn log_id(device: u64) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        macos::log_id(device)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = device;
        None
    }
}

/// Whether this system keeps a log at all.
pub const AVAILABLE: bool = cfg!(target_os = "macos");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_merge_and_recursive_wins() {
        let mut a = Accumulator::new(usize::MAX, |p| Some(trimmed(p).to_owned()));
        for (path, recursive) in [
            ("/a/", false),
            ("/a", false),
            ("/b", false),
            ("/b/", true),
            ("/b/c", false),
            ("/bc", false),
            ("/a", false),
        ] {
            a.add(path, recursive);
        }
        assert_eq!(a.events(), 7);
        let changes: Vec<_> = a.into_changes().into_iter().map(|c| (c.path, c.recursive)).collect();
        assert_eq!(changes, [("/a".to_owned(), false), ("/b".to_owned(), true), ("/bc".to_owned(), false)]);
    }

    #[test]
    fn stops_past_the_limit_and_drops_what_is_filtered() {
        let mut a = Accumulator::new(2, |p| p.starts_with("/in").then(|| p.to_owned()));
        for path in ["/out", "/in/1", "/in/2"] {
            a.add(path, false);
        }
        assert!(!a.is_full());
        a.add("/in/3", false);
        assert!(a.is_full());
    }
}
