//! Ballast's engine: the disk index, what is safe to remove, and removing it.
//!
//! The Swift app's engine (`Sources/Ballast/Engine`) is the reference. On
//! macOS both read and write the same files in the same formats, so either
//! can pick up where the other left off.

pub mod changelog;
pub mod error;
pub mod exclusions;
pub mod files;
pub mod index;
pub mod paths;
pub mod platform;
pub mod preferences;
pub mod scan;
pub mod storage;
pub mod sync;
pub mod volumes;
pub mod walker;

pub use error::{Error, FullScanReason, Result};
