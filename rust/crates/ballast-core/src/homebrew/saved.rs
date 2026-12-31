//! What Ballast remembers about Homebrew between runs, in the app's files.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{CleanupPreview, Package};
use crate::locks::FileLock;
use crate::{Error, Result, paths, storage};

/// Of both files.
pub(super) const VERSION: i64 = 1;

pub(super) fn inventory_file() -> String {
    paths::join(paths::support_dir(), "homebrew-inventory.json")
}
pub(super) fn extras_file() -> String {
    paths::join(paths::support_dir(), "homebrew-extras.json")
}

/// homebrew-inventory.json.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    version: i64,
    prefix: String,
    /// Says whether the packages still are what's installed.
    pub fingerprint: String,
    pub packages: Vec<Package>,
}

impl Saved {
    pub fn new(prefix: &str, fingerprint: String, packages: Vec<Package>) -> Self {
        Self { version: VERSION, prefix: prefix.into(), fingerprint, packages }
    }
    pub fn load(prefix: &str, path: &str) -> Option<Self> {
        read::<Self>(path).filter(|s| s.version == VERSION && s.prefix == prefix)
    }
    pub fn save(&self, path: &str) -> Result<()> {
        write(self, path)
    }
}

/// homebrew-extras.json: what `autoremove` and `cleanup` said they'd take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extras {
    pub(super) version: i64,
    pub(super) prefix: String,
    /// Unix seconds.
    #[serde(with = "crate::dates::since_2001")]
    pub date: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphans: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_versions: Option<CleanupPreview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_cleanup: Option<CleanupPreview>,
}

impl Extras {
    pub fn load(prefix: &str, path: &str) -> Option<Self> {
        read::<Self>(path).filter(|s| s.version == VERSION && s.prefix == prefix)
    }
    pub fn save(&self, path: &str) -> Result<()> {
        write(self, path)
    }
}

fn read<T: serde::de::DeserializeOwned>(path: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(paths::native(path)).ok()?).ok()
}

fn write<T: Serialize>(value: &T, path: &str) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|e| Error::other(e.to_string()))?;
    let _lock = FileLock::acquire(path)?;
    storage::write_if_changed(path, &bytes)
}

/// What a cleanup said would go is gone, and only Homebrew can say what's
/// left.
pub fn forget_previews(path: &str) -> Result<()> {
    if !paths::exists(path) {
        return Ok(());
    }
    let _lock = FileLock::acquire(path)?;
    let Some(Value::Object(mut saved)) = read::<Value>(path) else { return Ok(()) };
    saved.remove("oldVersions");
    saved.remove("fullCleanup");
    storage::write_if_changed(path, Value::Object(saved).to_string().as_bytes())
}
