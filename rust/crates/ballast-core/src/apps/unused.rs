//! Apps nobody has opened in a while, with everything uninstalling them
//! would move to the Trash.

use super::{AppBundle, Locations, bundles, data_folders};
use crate::catalog::CleanAction;
use crate::cleaner::PlanItem;
use crate::reader::Reader;
use crate::safety::Rules;
use crate::{paths, walker};

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub bundle: AppBundle,
    /// When the system saw it opened last, in Unix seconds; None without a
    /// record.
    pub last_used: Option<i64>,
    /// Its data, see `data_folders`.
    pub data: Vec<String>,
    pub bytes: i64,
    pub data_bytes: i64,
}

impl App {
    /// "Uninstall Foo": always to the Trash.
    pub fn item(&self, rules: &Rules) -> PlanItem {
        let action = CleanAction::Uninstall { bundle_id: self.bundle.id.clone(), data: self.data.clone() };
        let name = format!("Uninstall {}", self.bundle.name);
        PlanItem::assess(&name, &self.bundle.path, self.bytes + self.data_bytes, action, rules)
    }

    /// Sizes from the index; what it doesn't hold (settings files) is
    /// measured.
    pub fn measure(&mut self, reader: Option<&Reader>) {
        let size = |paths: &[String]| -> i64 {
            let one = |path: &String| reader.and_then(|r| r.size(path)).or_else(|| walker::measure(path));
            paths.iter().filter_map(one).sum()
        };
        (self.bytes, self.data_bytes) = (size(std::slice::from_ref(&self.bundle.path)), size(&self.data));
    }
}

/// Every app someone put there and can remove again, with its data.
pub fn removable(locations: &Locations, read_containers: bool) -> Vec<App> {
    let all = bundles(&locations.roots, true);
    let device = walker::device(paths::volume_root());
    all.iter()
        .filter(|app| is_removable(app, device))
        .map(|app| App {
            data: data_folders(app, &all, locations, read_containers),
            last_used: last_used(&app.path),
            bundle: app.clone(),
            bytes: 0,
            data_bytes: 0,
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn last_used(path: &str) -> Option<i64> {
    super::last_used(path)
}
#[cfg(not(target_os = "macos"))]
fn last_used(_path: &str) -> Option<i64> {
    None
}

/// On the disk's own volume (not the sealed system), not part of macOS, and
/// not Ballast.
pub fn is_removable(app: &AppBundle, device: Option<u64>) -> bool {
    device.is_some()
        && walker::device(&app.path) == device
        && app.id != "dev.mamad.Ballast"
        // Apple's App Store apps (Keynote, Xcode) are yours to remove.
        && (!app.id.starts_with("com.apple.") || app.from_app_store())
}

impl App {
    /// Not opened in `months`.
    pub fn is_unused(&self, months: i64, now: i64) -> bool {
        let info = std::fs::metadata(paths::native(&self.bundle.path)).ok();
        #[cfg(unix)]
        let installed = info.as_ref().map(|i| {
            // An app keeps the dates it was built with; this one is from
            // when it was put here, or later.
            std::os::unix::fs::MetadataExt::ctime(i)
        });
        #[cfg(not(unix))]
        let installed = None;
        let accessed = info.and_then(|i| i.accessed().ok());
        let accessed = accessed.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|t| t.as_secs() as i64);
        is_unused(self.last_used, accessed, installed, months, now)
    }
}

/// Last opened before the cutoff. Without a record, only an app put there
/// before it that nothing has read since: when it was read is never shown
/// as "opened".
pub fn is_unused(last_used: Option<i64>, accessed: Option<i64>, installed: Option<i64>, months: i64, now: i64) -> bool {
    // An archive's placeholder date isn't a record: nothing ran on a Mac
    // before 2001.
    const SINCE_2001: i64 = 978_307_200;
    let cutoff = now - (months as f64 * 30.44 * 86_400.0) as i64;
    match (last_used.filter(|t| *t > SINCE_2001), installed) {
        (Some(used), _) => used < cutoff,
        (None, Some(installed)) => installed < cutoff && accessed.is_none_or(|a| a < cutoff),
        (None, None) => false,
    }
}
