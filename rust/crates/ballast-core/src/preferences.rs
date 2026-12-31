//! settings.json, shared with the app.

use serde::{Deserialize, Serialize};

use crate::exclusions::Exclusions;
use crate::{Result, paths, storage};

/// Missing keys fall back to defaults, and keys this version doesn't know
/// are kept, so an older or newer Ballast loses nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    /// Display paths the scanner skips entirely.
    pub excluded_folders: Vec<String>,
    /// Display paths that are never cleaned, nor anything inside them.
    pub protected_folders: Vec<String>,
    /// Big folders unchanged for this long are suggested for review.
    pub stale_months: i64,
    pub delete_permanently_by_default: bool,
    pub low_space_alert: bool,
    /// Decimal gigabytes.
    #[serde(rename = "lowSpaceThresholdGB")]
    pub low_space_threshold_gb: i64,
    #[serde(rename = "highCPUAlert")]
    pub high_cpu_alert: bool,
    #[serde(rename = "highCPUThreshold")]
    pub high_cpu_threshold: i64,
    pub high_memory_alert: bool,
    pub high_memory_threshold: i64,
    pub high_temp_alert: bool,
    #[serde(rename = "highTempThresholdC")]
    pub high_temp_threshold_c: i64,
    pub vulnerability_alert: bool,
    pub show_removable_drives: bool,
    /// The app's own settings (menu bar and so on), untouched.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            excluded_folders: Vec::new(),
            protected_folders: Vec::new(),
            stale_months: 6,
            delete_permanently_by_default: false,
            low_space_alert: true,
            low_space_threshold_gb: 20,
            high_cpu_alert: true,
            high_cpu_threshold: 90,
            high_memory_alert: true,
            high_memory_threshold: 90,
            high_temp_alert: true,
            high_temp_threshold_c: 92,
            vulnerability_alert: true,
            show_removable_drives: true,
            other: serde_json::Map::new(),
        }
    }
}

impl Preferences {
    pub fn path() -> String {
        paths::join(paths::support_dir(), "settings.json")
    }

    /// The saved settings, or the defaults when there are none yet. A file
    /// that's there but can't be read is an error, never the defaults: they
    /// would forget which folders must not be cleaned.
    pub fn load() -> Result<Self> {
        let mut own = Self::load_from(&Self::path())?;
        // Somewhere else for its data doesn't lift anyone's protection.
        let usual = paths::join(&paths::default_support_dir(), "settings.json");
        if usual != Self::path() {
            for folder in Self::load_from(&usual)?.protected_folders {
                if !own.protected_folders.contains(&folder) {
                    own.protected_folders.push(folder);
                }
            }
        }
        Ok(own)
    }

    pub fn load_from(path: &str) -> Result<Self> {
        match std::fs::read(paths::native(path)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| crate::Error::other(format!("Ballast's settings can't be read ({path}): {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path())
    }

    pub fn save_to(&self, path: &str) -> Result<()> {
        // Through `Value`, whose maps are sorted: the app sorts its keys too.
        let value = serde_json::to_value(self).map_err(|e| crate::Error::other(e.to_string()))?;
        let text = serde_json::to_string_pretty(&value).map_err(|e| crate::Error::other(e.to_string()))?;
        storage::write_if_changed(path, text.as_bytes())
    }

    pub fn low_space_threshold(&self) -> i64 {
        self.low_space_threshold_gb * 1_000_000_000
    }

    pub fn exclusions(&self) -> Exclusions {
        Exclusions::new(&self.excluded_folders)
    }

    /// The form folders are stored in: links resolved, no trailing slash.
    pub fn normalized(path: &str) -> String {
        let path = paths::normalize_separators(path);
        let resolved = std::fs::canonicalize(paths::native(&path)).ok().and_then(|p| paths::from_native(&p));
        let resolved = resolved.unwrap_or_else(|| path.into_owned());
        crate::changelog::trimmed(&resolved).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_it_does_not_know_and_fills_in_what_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = paths::from_native(&dir.path().join("settings.json")).unwrap();
        assert_eq!(Preferences::load_from(&path).unwrap(), Preferences::default());
        std::fs::write(&path, r#"{"menuBarShowsCPU": false, "protectedFolders": ["/x"], "lowSpaceThresholdGB": 50}"#)
            .unwrap();
        let mut loaded = Preferences::load_from(&path).unwrap();
        assert_eq!((loaded.low_space_threshold_gb, loaded.stale_months), (50, 6));
        loaded.stale_months = 12;
        loaded.save_to(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""menuBarShowsCPU": false"#) && text.contains(r#""highCPUThreshold": 90"#));
        assert_eq!(Preferences::load_from(&path).unwrap(), loaded);
    }

    #[test]
    fn a_damaged_file_is_not_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = paths::from_native(&dir.path().join("settings.json")).unwrap();
        std::fs::write(&path, "{").unwrap();
        assert!(Preferences::load_from(&path).is_err());
    }
}
