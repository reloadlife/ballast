use ballast_core::{Result, dates, format, paths};
use serde::Serialize;

use super::drive::Which;
use crate::output::{Folder, Output, scanned};

#[derive(clap::Args)]
pub struct Options {
    /// How many folders to show at each level
    #[arg(long, value_name = "N", default_value_t = 12)]
    limit: usize,
    #[command(flatten)]
    which: Which,
}

#[derive(Serialize)]
struct Answer {
    path: String,
    bytes: i64,
    size: String,
    files: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    scanned_at: Option<String>,
    folders: Vec<Folder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    home: Option<Folder>,
    home_folders: Vec<Folder>,
    /// Folders only an administrator can read.
    locked_by_permissions: usize,
    /// Folders that need Full Disk Access.
    locked_by_privacy: usize,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let (reader, _) = options.which.open()?;
    let overview = reader.overview()?;
    let root = if reader.is_startup() { paths::display(&overview.root.name) } else { overview.root.name.clone() };
    let inside = |folder: &str, rows: &[ballast_core::index::DirRow]| {
        rows.iter().take(options.limit).map(|r| Folder::new(&paths::join(folder, &r.name), r)).collect()
    };
    let answer = Answer {
        bytes: overview.root.total,
        size: format::bytes(overview.root.total),
        files: overview.root.files,
        scanned_at: overview.scanned_at.map(dates::to_iso),
        folders: inside(&root, &overview.top),
        home: overview.home.as_ref().map(|h| Folder::new(paths::home(), h)),
        home_folders: inside(paths::home(), &overview.home_children),
        locked_by_permissions: overview.locked_by_permissions,
        locked_by_privacy: overview.locked_by_privacy,
        path: root,
    };
    output.show(&answer, |a| {
        println!("{}: {} in {} files. {}", a.path, a.size, format::count(a.files), scanned(overview.scanned_at));
        a.folders.iter().for_each(Folder::print);
        if let Some(home) = &a.home {
            println!("\n{}: {}", home.path, home.size);
            a.home_folders.iter().for_each(Folder::print);
        }
        let locked = a.locked_by_permissions + a.locked_by_privacy;
        if locked > 0 {
            println!("\n{} folders couldn't be read, so they count as empty.", format::count(locked as i64));
        }
    })
}
