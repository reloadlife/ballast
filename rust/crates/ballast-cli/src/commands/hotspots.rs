use ballast_core::{Result, dates, format};
use serde::Serialize;

use super::drive::Which;
use crate::output::{Folder, Output, scanned};

#[derive(clap::Args)]
pub struct Options {
    /// Leave out anything smaller, in megabytes; 1 GB if left out, less on a
    /// small drive
    #[arg(long, value_name = "MB")]
    min: Option<u32>,
    /// How many to show
    #[arg(long, value_name = "N", default_value_t = 10)]
    limit: usize,
    #[command(flatten)]
    which: Which,
}

#[derive(Serialize)]
struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    scanned_at: Option<String>,
    folders: Vec<Folder>,
}

/// Drives are often small: a folder counts as large from a twentieth of
/// what's on one, up to the startup disk's 1 GB.
pub fn floor(total: i64, is_startup: bool) -> i64 {
    const LARGE: i64 = 1 << 30;
    if is_startup { LARGE } else { (total / 20).clamp(1 << 20, LARGE) }
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let (reader, _) = options.which.open()?;
    let at = reader.scanned_at();
    let total = reader.db.root()?.map_or(0, |r| r.total);
    let floor = options.min.map_or_else(|| floor(total, reader.is_startup()), |mb| i64::from(mb) * 1_000_000);
    let folders = reader.hotspots(options.limit, floor)?;
    let folders = folders.iter().map(|f| Folder::new(&f.path, &f.row)).collect();
    output.show(&Answer { scanned_at: at.map(dates::to_iso), folders }, |a| {
        a.folders.iter().for_each(Folder::print);
        if a.folders.is_empty() {
            println!("No single folder holds {} or more by itself. {}", format::bytes(floor), scanned(at));
        } else {
            println!("The space is in these folders themselves, not in one further down. {}", scanned(at));
        }
    })
}
