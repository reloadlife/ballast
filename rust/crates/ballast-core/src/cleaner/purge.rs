//! Big permanent deletes: renamed into a hidden folder on the same disk at
//! once, then deleted by one thread behind everything else, so a cleanup
//! never competes with what someone is doing.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::paths::{self, join};
use crate::platform;

/// Names being deleted by this process, across runs.
static IN_FLIGHT: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct State {
    waiting: Vec<(String, Option<String>)>,
    is_working: bool,
    /// By item: whether some of it couldn't be deleted.
    items: HashMap<String, bool>,
}

pub(super) struct Purge {
    root: String,
    state: Arc<(Mutex<State>, Condvar)>,
}

impl Purge {
    pub fn new(root: &str) -> Self {
        Self { root: root.to_owned(), state: Arc::default() }
    }

    /// False when it can't be moved aside (another disk, no permission); the
    /// caller then deletes it directly.
    pub fn stage(&self, path: &str, item: &str) -> bool {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if std::fs::create_dir_all(paths::native(&self.root)).is_err() {
            return false;
        }
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("{}-{}-{number}", std::process::id(), crate::sync::unix_now());
        let target = join(&self.root, &name);
        IN_FLIGHT.lock().unwrap().insert(name.clone());
        if platform::rename_without_replacing(path, &target).is_err() {
            IN_FLIGHT.lock().unwrap().remove(&name);
            return false;
        }
        self.state.0.lock().unwrap().items.entry(item.to_owned()).or_insert(false);
        self.enqueue(name, Some(item.to_owned()));
        true
    }

    /// Deletes what an earlier run didn't get to.
    pub fn sweep(&self) {
        for name in paths::names_in(&self.root) {
            if IN_FLIGHT.lock().unwrap().insert(name.clone()) {
                self.enqueue(name, None);
            }
        }
    }

    fn enqueue(&self, name: String, item: Option<String>) {
        let mut state = self.state.0.lock().unwrap();
        state.waiting.push((name, item));
        if std::mem::replace(&mut state.is_working, true) {
            return;
        }
        let (root, shared) = (self.root.clone(), self.state.clone());
        std::thread::spawn(move || {
            platform::run_thread_in_background();
            loop {
                let mut state = shared.0.lock().unwrap();
                let Some((name, item)) = state.waiting.pop() else {
                    state.is_working = false;
                    shared.1.notify_all();
                    return;
                };
                drop(state);
                let gone = crate::trash::remove(&paths::native(&join(&root, &name)));
                let failed = gone.is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound);
                IN_FLIGHT.lock().unwrap().remove(&name);
                if let Some(item) = item.filter(|_| failed) {
                    shared.0.lock().unwrap().items.insert(item, true);
                }
            }
        });
    }

    /// Whether everything was deleted within `limit`; None waits for it.
    pub fn wait(&self, limit: Option<Duration>) -> bool {
        let deadline = limit.map(|l| Instant::now() + l);
        let mut state = self.state.0.lock().unwrap();
        while state.is_working {
            let left = deadline.map_or(Duration::from_secs(60), |d| d.saturating_duration_since(Instant::now()));
            if left.is_zero() {
                return false;
            }
            state = self.state.1.wait_timeout(state, left).unwrap().0;
        }
        true
    }

    /// None when nothing of `item` was moved aside; else whether some of it
    /// couldn't be deleted.
    pub fn outcome(&self, item: &str) -> Option<bool> {
        self.state.0.lock().unwrap().items.get(item).copied()
    }
}
