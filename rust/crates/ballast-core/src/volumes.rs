//! Volumes other than the startup disk, each with an index of its own.

/// A mounted volume that Ballast can index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountedVolume {
    /// See [`crate::paths::canonical_volume_id`].
    pub id: String,
    pub name: String,
    /// Mount point.
    pub path: String,
    /// "APFS", "exFAT", "ext4"…
    pub format: String,
    pub is_read_only: bool,
    /// Keeps a change log that survives unplugging. Always false where the
    /// system has no such log.
    pub is_journaled: bool,
    pub is_removable: bool,
    pub total: i64,
    pub free: i64,
    pub device: u64,
}

/// The identifier of the volume holding `path`: what tells a drive from
/// another one mounted at the same place.
pub fn identifier(path: &str) -> Option<String> {
    crate::platform::volume_id(path).and_then(|id| crate::paths::canonical_volume_id(&id))
}
