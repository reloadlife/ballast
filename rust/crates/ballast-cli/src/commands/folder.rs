use ballast_core::{Error, Result, dates, format, paths};
use serde::Serialize;

use super::{absolute, drive::Which};
use crate::output::{Output, date, scanned, size};

#[derive(clap::Args)]
pub struct Options {
    /// The folder; your home folder, or the whole drive, if left out
    path: Option<String>,
    #[command(flatten)]
    which: Which,
    /// How many folders and files to show
    #[arg(long, value_name = "N", default_value_t = 20)]
    limit: usize,
}

#[derive(Serialize)]
struct Answer {
    path: String,
    bytes: i64,
    size: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    scanned_at: Option<String>,
    folders: Vec<Entry>,
    large_files: Vec<Entry>,
}

#[derive(Serialize)]
struct Entry {
    path: String,
    bytes: i64,
    size: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_changed: Option<String>,
}

fn entry(folder: &str, name: &str, bytes: i64, changed: i64) -> Entry {
    Entry { path: paths::join(folder, name), bytes, size: format::bytes(bytes), last_changed: date(changed) }
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let (reader, disk) = options.which.open()?;
    let path = match (&disk, options.path.as_deref()) {
        (Some(disk), None) => disk.path.clone(),
        // Not a full path: a folder on the drive.
        (Some(disk), Some(path)) if !std::path::Path::new(path).is_absolute() => {
            absolute(&paths::join(&disk.path, path))?
        }
        (_, path) => paths::display(&absolute(path.unwrap_or("~"))?),
    };
    let row = reader.folder(&path)?.ok_or_else(|| {
        Error::other(format!(
            "{path} isn't a folder in Ballast's index. It may be new, a file, or excluded in Settings."
        ))
    })?;
    let files = if reader.has_large_files() { reader.db.large_files_in(row.id)? } else { Vec::new() };
    let at = reader.scanned_at();
    let folders = reader.db.children(row.id)?;
    let answer = Answer {
        bytes: row.total,
        size: format::bytes(row.total),
        scanned_at: at.map(dates::to_iso),
        folders: folders.iter().take(options.limit).map(|r| entry(&path, &r.name, r.total, r.newest)).collect(),
        large_files: files
            .iter()
            .take(options.limit)
            .map(|f| entry(&path, &f.file.name, f.file.bytes, f.file.modified))
            .collect(),
        path,
    };
    output.show(&answer, |a| {
        println!("{}: {}. {}", a.path, a.size, scanned(at));
        for entry in a.folders.iter().chain(&a.large_files) {
            println!("{}  {}", size(entry.bytes), entry.path);
        }
    })
}
