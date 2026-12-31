//! settings.json, shared with the app.

use serde::{Deserialize, Serialize};

use crate::exclusions::Exclusions;
use crate::locks::FileLock;
use crate::{Error, Result, paths, storage};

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

/// The settings a person can change one by one, and what each does. The
/// folder lists are changed a folder at a time.
pub const SETTINGS: [(&str, &str); 12] = [
    ("stale-months", "Suggest big folders untouched for this many months"),
    ("delete-permanently-by-default", "The app's Clean Up page starts at Delete instead of Move to Trash"),
    ("low-space-alert", "Warn when free space runs low, checked every hour"),
    ("low-space-threshold-gb", "Warn below this many gigabytes"),
    ("high-cpu-alert", "The app notifies when the processor stays busy"),
    ("high-cpu-threshold", "Percent"),
    ("high-memory-alert", "The app notifies when memory runs short"),
    ("high-memory-threshold", "Percent"),
    ("high-temp-alert", "The app notifies when the processor stays hot"),
    ("high-temp-threshold-c", "Degrees Celsius"),
    ("vulnerability-alert", "Notify when a security check finds vulnerable packages"),
    ("show-removable-drives", "The app lists USB drives, SD cards and disk images"),
];

enum Field<'a> {
    Switch(&'a mut bool),
    /// A number, and the ones the app offers.
    Choice(&'a mut i64, &'static [i64]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderList {
    /// Never cleaned, nor anything inside.
    Protected,
    /// Never looked into.
    Excluded,
}

impl Preferences {
    pub fn path() -> String {
        paths::join(&paths::settings_dir(), "settings.json")
    }

    /// The saved settings, or the defaults when there are none yet. A file
    /// that's there but can't be read is an error, never the defaults: they
    /// would forget which folders must not be cleaned.
    pub fn load() -> Result<Self> {
        let mut own = Self::load_from(&Self::path())?;
        // Somewhere else for its data doesn't lift anyone's protection.
        let usual = paths::account_settings_dir().map(|dir| paths::join(&dir, "settings.json"));
        if let Some(usual) = usual.filter(|usual| *usual != Self::path()) {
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

    /// Changes the saved settings, whatever another process just did to
    /// them. Nothing is saved when `edit` fails.
    pub fn change(edit: impl FnOnce(&mut Self) -> Result<()>) -> Result<Self> {
        Self::change_in(&Self::path(), edit)
    }

    pub fn change_in(path: &str, edit: impl FnOnce(&mut Self) -> Result<()>) -> Result<Self> {
        let _lock = FileLock::acquire(path)?;
        let mut preferences = Self::load_from(path)?;
        edit(&mut preferences)?;
        preferences.save_to(path)?;
        Ok(preferences)
    }

    fn field(&mut self, name: &str) -> Option<Field<'_>> {
        const PERCENT: &[i64] = &[80, 85, 90, 95];
        Some(match name {
            "stale-months" => Field::Choice(&mut self.stale_months, &[3, 6, 12, 24]),
            "delete-permanently-by-default" => Field::Switch(&mut self.delete_permanently_by_default),
            "low-space-alert" => Field::Switch(&mut self.low_space_alert),
            "low-space-threshold-gb" => Field::Choice(&mut self.low_space_threshold_gb, &[5, 10, 20, 50, 100]),
            "high-cpu-alert" => Field::Switch(&mut self.high_cpu_alert),
            "high-cpu-threshold" => Field::Choice(&mut self.high_cpu_threshold, PERCENT),
            "high-memory-alert" => Field::Switch(&mut self.high_memory_alert),
            "high-memory-threshold" => Field::Choice(&mut self.high_memory_threshold, PERCENT),
            "high-temp-alert" => Field::Switch(&mut self.high_temp_alert),
            "high-temp-threshold-c" => Field::Choice(&mut self.high_temp_threshold_c, &[85, 90, 92, 95, 100]),
            "vulnerability-alert" => Field::Switch(&mut self.vulnerability_alert),
            "show-removable-drives" => Field::Switch(&mut self.show_removable_drives),
            _ => return None,
        })
    }

    /// A setting's value: true, false or a number.
    pub fn value(&self, name: &str) -> Option<serde_json::Value> {
        Some(match self.clone().field(name)? {
            Field::Switch(on) => (*on).into(),
            Field::Choice(number, _) => (*number).into(),
        })
    }

    /// Takes "on" and "off", or one of the numbers the app offers.
    pub fn set(&mut self, name: &str, value: &str) -> Result<()> {
        let names = || SETTINGS.map(|(name, _)| name).join(", ");
        let field = self.field(name);
        match field.ok_or_else(|| Error::other(format!("There's no setting {name}. There are: {}.", names())))? {
            Field::Switch(on) => {
                *on = match value {
                    "on" | "true" | "yes" => true,
                    "off" | "false" | "no" => false,
                    _ => return Err(Error::other(format!("{name} is on or off."))),
                }
            }
            Field::Choice(number, choices) => {
                let chosen = value.parse().ok().filter(|n| choices.contains(n));
                *number = chosen.ok_or_else(|| {
                    let choices: Vec<String> = choices.iter().map(i64::to_string).collect();
                    Error::other(format!("{name} is one of {}.", choices.join(", ")))
                })?;
            }
        }
        Ok(())
    }

    pub fn folders(&mut self, list: FolderList) -> &mut Vec<String> {
        match list {
            FolderList::Protected => &mut self.protected_folders,
            FolderList::Excluded => &mut self.excluded_folders,
        }
    }

    /// Adds an existing folder in its stored form. A whole disk is refused.
    pub fn add_folder(&mut self, list: FolderList, path: &str) -> Result<()> {
        if !paths::native(path).is_dir() {
            return Err(Error::other(format!("There's no folder at {path}.")));
        }
        let path = paths::display(&Self::normalized(path));
        if paths::parent(&path).is_none() || !paths::is_exact(&path) {
            return Err(Error::other(format!("{path} can't be on this list. Choose a folder inside it.")));
        }
        let folders = self.folders(list);
        if !folders.contains(&path) {
            folders.push(path);
            folders.sort_by_cached_key(|f| (f.to_lowercase(), f.clone()));
        }
        Ok(())
    }

    /// Takes a folder off, by how it's listed or where it leads.
    pub fn remove_folder(&mut self, list: FolderList, path: &str) -> Result<()> {
        let forms = [path.to_owned(), paths::display(&Self::normalized(path))];
        let folders = self.folders(list);
        let count = folders.len();
        folders.retain(|f| !forms.contains(f));
        if folders.len() == count { Err(Error::other(format!("{path} isn't on the list."))) } else { Ok(()) }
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

    #[test]
    fn settings_take_only_what_the_app_offers() {
        let mut preferences = Preferences::default();
        for (name, _) in SETTINGS {
            assert!(preferences.value(name).is_some(), "{name}");
            assert!(preferences.set(name, "7").is_err(), "{name}");
        }
        preferences.set("stale-months", "12").unwrap();
        preferences.set("low-space-alert", "off").unwrap();
        assert_eq!((preferences.stale_months, preferences.low_space_alert), (12, false));
        assert_eq!(preferences.value("stale-months"), Some(12.into()));
        assert!(preferences.set("protected-folders", "on").unwrap_err().to_string().contains("stale-months"));
    }

    #[test]
    fn folders_are_listed_once_in_one_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let root = Preferences::normalized(&paths::from_native(dir.path()).unwrap());
        let root = paths::display(&root);
        for name in ["b", "A"] {
            std::fs::create_dir(paths::native(&paths::join(&root, name))).unwrap();
        }
        let at = |name: &str| paths::join(&root, name);
        let mut preferences = Preferences::default();
        let list = FolderList::Protected;
        for path in [at("b"), at("b/"), at("A"), at("b")] {
            preferences.add_folder(list, &path).unwrap();
        }
        assert_eq!(preferences.protected_folders, [at("A"), at("b")]);
        let top = if cfg!(windows) { "C:/" } else { "/" };
        for bad in [at("missing"), top.to_owned()] {
            assert!(preferences.add_folder(list, &bad).is_err(), "{bad}");
        }
        // Gone from the disk, but still on the list.
        std::fs::remove_dir(paths::native(&at("b"))).unwrap();
        preferences.remove_folder(list, &at("b")).unwrap();
        assert!(preferences.remove_folder(list, &at("b")).is_err());
        assert_eq!(preferences.protected_folders, [at("A")]);
    }

    #[test]
    fn a_change_that_fails_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = paths::from_native(&dir.path().join("settings.json")).unwrap();
        assert!(Preferences::change_in(&path, |p| p.set("stale-months", "5")).is_err());
        assert!(!paths::exists(&path));
        let saved = Preferences::change_in(&path, |p| p.set("stale-months", "3")).unwrap();
        assert_eq!(Preferences::load_from(&path).unwrap(), saved);
    }
}
