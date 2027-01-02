//! Ballast's engine: the disk index, what is safe to remove, and removing it.
//!
//! The Swift app's engine (`Sources/Ballast/Engine`) is the reference. On
//! macOS both read and write the same files in the same formats, so either
//! can pick up where the other left off.

pub mod admin_scan;
pub mod apps;
pub mod artifacts;
pub mod autoclean;
pub mod catalog;
pub mod changelog;
pub mod cleaner;
pub mod command;
pub mod compaction;
pub mod dates;
pub mod disk_images;
pub mod docker;
pub mod duplicates;
pub mod error;
pub mod exclusions;
pub mod export;
pub mod files;
pub mod findings;
pub mod format;
pub mod growth;
pub mod health;
pub mod history;
pub mod homebrew;
pub mod index;
pub mod installers;
pub mod knowledge;
pub mod lfs;
pub mod locks;
pub mod low_space;
pub mod media;
pub mod monitor;
pub mod notify;
pub mod open_deleted;
mod pages;
pub mod paths;
pub mod phone;
pub mod platform;
pub mod preferences;
pub mod programs;
pub mod projects;
pub mod reader;
pub mod readings;
pub mod reclaim;
pub mod safety;
pub mod scan;
pub mod schedule;
pub mod sharing;
pub mod snapshots;
#[cfg(all(test, unix))]
mod stand_in;
pub mod status;
pub mod storage;
pub mod suggestions;
pub mod sync;
pub mod system;
pub mod system_data;
pub mod temporary;
pub mod text;
pub mod trash;
pub mod unshared;
pub mod volumes;
pub mod vulnerabilities;
pub mod walker;
pub mod worktrees;

pub use error::{Error, FullScanReason, Result};
