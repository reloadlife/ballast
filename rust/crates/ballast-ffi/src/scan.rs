//! Building an index and keeping it current.

use std::ffi::c_char;

use ballast_core::Result;
use ballast_core::exclusions::Exclusions;
use ballast_core::scan::{self, IndexTarget, Job};
use ballast_core::volumes::MountedVolume;
use ballast_core::walker::WalkNode;
use serde::Deserialize;

use crate::boundary::{call, json, put, text};
use crate::job::{BallastJob, with_job};

#[derive(Deserialize)]
struct Target {
    index: String,
    root: String,
    /// `st_dev`, sign and all.
    device: i64,
    /// Index paths.
    excluded: Vec<String>,
    volume: Option<Volume>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Volume {
    id: String,
    name: String,
    path: String,
    format: String,
    is_read_only: bool,
    is_journaled: bool,
    is_removable: bool,
    total: i64,
    free: i64,
}

impl From<Target> for IndexTarget {
    fn from(target: Target) -> Self {
        let device = target.device as u64;
        Self {
            index: target.index,
            root: target.root,
            device,
            excluded: Exclusions::from_fingerprint(&target.excluded.join("\n")),
            volume: target.volume.map(|v| MountedVolume {
                id: v.id,
                name: v.name,
                path: v.path,
                format: v.format,
                is_read_only: v.is_read_only,
                is_journaled: v.is_journaled,
                is_removable: v.is_removable,
                total: v.total,
                free: v.free,
                device,
            }),
        }
    }
}

#[derive(Deserialize)]
struct Measured {
    path: String,
    nodes: Vec<WalkNode>,
}

/// # Safety
/// As the header says of every call.
unsafe fn counted(
    target: *const c_char,
    job: *const BallastJob,
    folders: *mut i64,
    error: *mut *mut c_char,
    run: fn(&IndexTarget, &Job) -> Result<usize>,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        call(error, || {
            let target = json::<Target>(target, "target")?.into();
            let count = with_job(job, |job| run(&target, job))?;
            put(folders, count as i64);
            Ok(())
        })
    }
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_full_scan(
    target: *const c_char,
    job: *const BallastJob,
    folders: *mut i64,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe { counted(target, job, folders, error, scan::full_scan) }
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_update(
    target: *const c_char,
    job: *const BallastJob,
    folders: *mut i64,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe { counted(target, job, folders, error, scan::update) }
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_rescan(
    target: *const c_char,
    folders: *const c_char,
    title: *const c_char,
    job: *const BallastJob,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        call(error, || {
            let target = json::<Target>(target, "target")?.into();
            let folders: Vec<String> = json(folders, "folders")?;
            let title = text(title, "title")?;
            Ok(with_job(job, |job| scan::rescan(&target, &folders, title, job))?)
        })
    }
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_graft(
    target: *const c_char,
    results: *const c_char,
    job: *const BallastJob,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        call(error, || {
            let target = json::<Target>(target, "target")?.into();
            let results: Vec<Measured> = json(results, "results")?;
            let results: Vec<_> = results.into_iter().map(|r| (r.path, r.nodes)).collect();
            Ok(with_job(job, |job| scan::graft(&target, &results, job))?)
        })
    }
}
