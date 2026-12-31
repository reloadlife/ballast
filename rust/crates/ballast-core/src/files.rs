use serde::{Deserialize, Serialize};

/// Files this big or bigger are listed one by one; everything smaller stays
/// folded into its folder's size. Decimal, so it reads "50 MB".
pub const LARGE_FILE_THRESHOLD: i64 = 50_000_000;

/// A large file as the walker saw it, before it has a row in the index.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WalkFile {
    pub name: String,
    /// Allocated on disk, as folder sizes count it.
    pub bytes: i64,
    /// Logical size, which copies of the same file share.
    pub size: i64,
    /// Unix seconds.
    pub modified: i64,
    pub inode: u64,
}
