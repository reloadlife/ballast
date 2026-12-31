use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Asks a running job to stop. Clones share the flag.
#[derive(Clone, Default, Debug)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Lets progress through a few times a second, from any thread.
pub struct Throttle {
    start: Instant,
    /// Milliseconds after `start` of the last report, plus one; 0 is never.
    last: AtomicU64,
    interval: u64,
}

impl Throttle {
    pub fn new(interval: Duration) -> Self {
        Self { start: Instant::now(), last: AtomicU64::new(0), interval: interval.as_millis() as u64 }
    }

    pub fn ready(&self) -> bool {
        let now = self.start.elapsed().as_millis() as u64 + 1;
        let last = self.last.load(Ordering::Relaxed);
        (last == 0 || now - last >= self.interval)
            && self.last.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
    }
}

impl Default for Throttle {
    fn default() -> Self {
        Self::new(Duration::from_millis(150))
    }
}

/// `work` on each item in order, `width` at a time, for work that mostly
/// waits for other programs. Nothing new starts once `cancel` is set.
pub fn few_at_a_time<T: Sync, R: Send>(
    width: usize,
    items: &[T],
    cancel: &CancelFlag,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<R>>> = Mutex::new(items.iter().map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..width.min(items.len()) {
            scope.spawn(|| {
                while !cancel.is_set() {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else { break };
                    let result = work(item);
                    results.lock().unwrap()[index] = Some(result);
                }
            });
        }
    });
    results.into_inner().unwrap()
}

/// Seconds since 1970.
pub fn unix_now() -> i64 {
    unix_now_f64() as i64
}

pub fn unix_now_f64() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}
