//! Shared by the tests that scan for real.

use std::path::{Path, PathBuf};

/// Every folder on this computer that neither holds `home` nor is in it: as
/// excluded folders, they leave a scan nothing but the test's own files.
pub fn everything_but(home: &Path) -> Vec<PathBuf> {
    let home = home.canonicalize().unwrap();
    let mut others = Vec::new();
    for folder in home.ancestors().skip(1) {
        let entries = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path());
        others.extend(entries.filter(|p| p.is_dir() && !home.starts_with(p)));
    }
    others
}

/// Saves that in the settings of a home folder whose data is in `data`.
#[allow(dead_code)]
pub fn scan_only(home: &Path) {
    let settings = serde_json::json!({"excludedFolders": everything_but(home)});
    std::fs::create_dir_all(home.join("data")).unwrap();
    std::fs::write(home.join("data/settings.json"), settings.to_string()).unwrap();
}
