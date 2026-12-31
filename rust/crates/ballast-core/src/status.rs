//! status.json: the disk at a glance, for the app's menu bar and widget and
//! for anyone who asks without wanting to wait.

use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, Category, CleanAction};
use crate::platform::{self, Capacity};
use crate::reader::{Overview, Reader};
use crate::reclaim::Reclaim;
use crate::suggestions::{self, Suggestion};
use crate::sync::unix_now;
use crate::system::System;
use crate::{Error, Result, dates, paths, readings, storage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Applications,
    YourFiles,
    Caches,
    BuildFiles,
    System,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Applications => "Applications",
            Self::YourFiles => "Your files",
            Self::Caches => "Caches",
            Self::BuildFiles => "Build files",
            Self::System => "System Data",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub kind: Kind,
    pub bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(with = "dates::iso")]
    pub date: i64,
    pub volume_name: String,
    pub total_bytes: i64,
    pub free_bytes: i64,
    /// What fills the used space; empty until the disk has been scanned.
    pub segments: Vec<Segment>,
    /// What cleaning everything safe gives back for certain.
    pub safe_to_clean: i64,
    /// The most it can give back: some of it may be shared, or was never
    /// measured. Missing in what the app wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe_to_clean_up_to: Option<i64>,
    pub freed_last_week: i64,
    #[serde(default, with = "dates::iso_option", skip_serializing_if = "Option::is_none")]
    pub scanned_at: Option<i64>,
}

fn file() -> String {
    paths::join(paths::support_dir(), "status.json")
}

pub fn capacity() -> Option<Capacity> {
    // Where people's files are: on Linux, /home can be a partition of its own.
    platform::capacity(if cfg!(target_os = "macos") { "/" } else { paths::home() })
}

impl Status {
    pub fn load() -> Option<Self> {
        serde_json::from_slice(&std::fs::read(paths::native(&file())).ok()?).ok()
    }

    pub fn save(&self) -> Result<()> {
        let mut text = serde_json::to_vec_pretty(self).map_err(|e| Error::other(e.to_string()))?;
        text.push(b'\n');
        storage::write_atomic(&file(), &text)
    }

    /// None before the first scan.
    pub fn safe(&self) -> Option<Reclaim> {
        let up_to = self.safe_to_clean_up_to.unwrap_or(self.safe_to_clean);
        self.scanned_at.map(|_| Reclaim::new(Some(self.safe_to_clean), Some(up_to)))
    }

    pub fn used(&self) -> i64 {
        (self.total_bytes - self.free_bytes).max(0)
    }

    /// A new free-space reading. System Data is everything the other
    /// segments aren't, so it moves with it and the parts still add up.
    pub fn updated(mut self, capacity: &Capacity) -> Self {
        (self.date, self.free_bytes, self.total_bytes) = (unix_now(), capacity.free, capacity.total);
        let others: i64 = self.segments.iter().filter(|s| s.kind != Kind::System).map(|s| s.bytes).sum();
        let system = (self.used() - others).max(0);
        for segment in self.segments.iter_mut().filter(|s| s.kind == Kind::System) {
            segment.bytes = system;
        }
        self
    }
}

/// Free space only, on top of the last figures. Reads nothing else.
pub fn refresh_capacity() -> Result<Status> {
    let capacity = capacity().ok_or_else(|| Error::other("Couldn't read the disk's free space."))?;
    let last = Status::load().unwrap_or_else(|| Status {
        date: 0,
        volume_name: platform::volume_name(),
        total_bytes: 0,
        free_bytes: 0,
        segments: Vec::new(),
        safe_to_clean: 0,
        safe_to_clean_up_to: None,
        freed_last_week: readings::freed(&readings::load(), 7),
        scanned_at: None,
    });
    let status = last.updated(&capacity);
    status.save()?;
    Ok(status)
}

/// Every figure again, from the index and what can be cleaned.
pub fn rebuild(reader: &Reader, list: &[Suggestion]) -> Result<Status> {
    let status = measure(&reader.overview()?, list)?;
    status.save()?;
    Ok(status)
}

/// The figures `rebuild` saves, without saving them.
pub fn measure(overview: &Overview, list: &[Suggestion]) -> Result<Status> {
    let capacity = capacity().ok_or_else(|| Error::other("Couldn't read the disk's free space."))?;
    let safe = safe_to_clean(list, Catalog::current());
    Ok(Status {
        date: unix_now(),
        volume_name: platform::volume_name(),
        total_bytes: capacity.total,
        free_bytes: capacity.free,
        segments: segments(overview, list, (capacity.total - capacity.free).max(0), System::CURRENT, paths::home()),
        safe_to_clean: safe.certain(),
        safe_to_clean_up_to: safe.up_to,
        freed_last_week: readings::freed(&readings::load(), 7),
        scanned_at: overview.scanned_at,
    })
}

/// What cleaning everything safe at once gives back.
pub fn safe_to_clean(list: &[Suggestion], catalog: &Catalog) -> Reclaim {
    Reclaim::total(suggestions::safe(list, catalog).iter().map(|s| s.item.reclaim))
}

/// What the folders programs are installed in hold.
pub(crate) fn applications_size(overview: &Overview, system: System) -> i64 {
    let folders: &[&str] = match system {
        System::Mac => &["Applications"],
        System::Linux => &["opt", "snap"],
        System::Windows => &["Program Files", "Program Files (x86)"],
    };
    overview.top.iter().filter(|r| folders.contains(&r.name.as_str())).map(|r| r.total).sum()
}

/// Applications, the home folder split into caches, build files and the
/// rest, and everything else that's used.
pub fn segments(overview: &Overview, list: &[Suggestion], used: i64, system: System, home: &str) -> Vec<Segment> {
    let apps = applications_size(overview, system);
    let catalog = Catalog::new(system, home);
    let in_home = |category: Category| {
        let mut rows: Vec<&Suggestion> = list
            .iter()
            .filter(|s| s.found.target.category == category && s.item.action != CleanAction::EmptyTrash)
            .filter(|s| paths::is_inside(&s.item.path, home))
            .collect();
        rows.sort_by(|a, b| a.item.path.cmp(&b.item.path));
        let mut kept: Vec<&Suggestion> = Vec::new();
        for row in rows {
            if !kept.iter().any(|k| catalog.covers(&k.item.path, &k.item.action, &row.item.path)) {
                kept.push(row);
            }
        }
        kept.iter().map(|s| s.item.bytes).sum::<i64>()
    };
    let total = overview.home.as_ref().map_or(0, |h| h.total);
    let caches = in_home(Category::Caches).min(total);
    let builds = in_home(Category::Artifacts).min(total - caches);
    let parts = [
        (Kind::Applications, apps),
        (Kind::YourFiles, total - caches - builds),
        (Kind::Caches, caches),
        (Kind::BuildFiles, builds),
        (Kind::System, (used - apps - total).max(0)),
    ];
    parts.into_iter().filter(|(_, bytes)| *bytes > 0).map(|(kind, bytes)| Segment { kind, bytes }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_what_the_app_does_and_still_adds_up() {
        let text = r#"{"date":"2026-12-31T10:00:00Z","freeBytes":40,"freedLastWeek":0,"safeToClean":3,"scannedAt":"2026-12-30T00:00:00Z",
            "segments":[{"bytes":20,"kind":"yourFiles"},{"bytes":40,"kind":"system"}],"totalBytes":100,"volumeName":"Disk"}"#;
        let status: Status = serde_json::from_str(text).unwrap();
        assert_eq!((status.date, status.scanned_at), (1_798_711_200, Some(1_798_588_800)));
        assert!(serde_json::to_string(&status).unwrap().contains(r#""scannedAt":"2026-12-30T00:00:00Z""#));
        let after = status.updated(&Capacity { free: 30, total: 100 });
        assert_eq!((after.used(), after.segments[1].bytes), (70, 50));
        assert_eq!(after.safe(), Some(Reclaim::exactly(3)), "the app gives one figure");
    }

    #[test]
    fn a_disk_never_scanned_round_trips() {
        let text = r#"{"date":"2026-12-31T10:00:00Z","freeBytes":40,"freedLastWeek":0,"safeToClean":0,"segments":[],"totalBytes":100,"volumeName":"Disk"}"#;
        let status: Status = serde_json::from_str(text).unwrap();
        assert_eq!((status.scanned_at, status.segments.len()), (None, 0));
        assert!(!serde_json::to_string(&status).unwrap().contains("scannedAt"));
    }
}
