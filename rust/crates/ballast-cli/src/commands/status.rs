use ballast_core::reclaim::Reclaim;
use ballast_core::status::{self, Status};
use ballast_core::{Error, Result, dates, format, platform};
use serde::Serialize;

use crate::output::{Output, scanned, size};

#[derive(Serialize)]
struct Answer {
    disk: String,
    free_bytes: i64,
    total_bytes: i64,
    /// For certain, whatever else stays.
    safe_to_clean_bytes: i64,
    /// At the most: some of it may be shared, or wasn't measured yet.
    safe_to_clean_up_to_bytes: i64,
    free: String,
    total: String,
    safe_to_clean: String,
    freed_last_week_bytes: i64,
    /// Missing before the first scan.
    #[serde(skip_serializing_if = "Option::is_none")]
    scanned_at: Option<String>,
    fills: Vec<Part>,
    full_disk_access: bool,
}

#[derive(Serialize)]
struct Part {
    name: &'static str,
    bytes: i64,
    size: String,
}

pub fn run(output: &Output) -> Result<()> {
    let capacity = status::capacity().ok_or_else(|| Error::other("Couldn't read the disk's free space."))?;
    // The rest is from the last scan or cleanup: asking costs nothing.
    let saved = Status::load().map(|s| s.updated(&capacity));
    let safe = saved.as_ref().and_then(Status::safe).unwrap_or(Reclaim::exactly(0));
    let at = saved.as_ref().and_then(|s| s.scanned_at);
    let answer = Answer {
        disk: platform::volume_name(),
        free_bytes: capacity.free,
        total_bytes: capacity.total,
        safe_to_clean_bytes: safe.certain(),
        safe_to_clean_up_to_bytes: safe.most(),
        free: format::bytes(capacity.free),
        total: format::bytes(capacity.total),
        safe_to_clean: safe.phrase().unwrap_or_default(),
        freed_last_week_bytes: saved.as_ref().map_or(0, |s| s.freed_last_week),
        scanned_at: at.map(dates::to_iso),
        fills: saved
            .iter()
            .flat_map(|s| &s.segments)
            .map(|s| Part { name: s.kind.title(), bytes: s.bytes, size: format::bytes(s.bytes) })
            .collect(),
        full_disk_access: platform::has_full_disk_access(),
    };
    output.show(&answer, |a| {
        println!("{}: {} free of {}", a.disk, a.free, a.total);
        println!("Safe to clean: {}. {}", a.safe_to_clean, scanned(at));
        for part in &a.fills {
            println!("{}  {}", size(part.bytes), part.name);
        }
    })
}
