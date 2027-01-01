//! What a piece of work says while it goes on.

use ballast_core::format;
use ballast_core::scan::ScanStatus;

#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub title: String,
    pub detail: String,
    pub fraction: Option<f32>,
}

impl Progress {
    /// `used` is how much a scan of the whole disk will find, when known.
    pub fn of(status: ScanStatus, used: Option<i64>) -> Self {
        let Some(walk) = status.walk else { return Self { title: status.title, ..Self::default() } };
        let folders = format::count(walk.dirs as i64);
        Self {
            title: status.title,
            detail: format!("{folders} folders · {}", format::bytes(walk.bytes)),
            // The disk holds more than a walk can see, so it never quite
            // gets there by itself.
            fraction: used.filter(|u| *u > 0).map(|u| (walk.bytes as f32 / u as f32).min(0.98)),
        }
    }
}
