use std::io::BufWriter;

use ballast_core::export::{self, ExportRow, Format};
use ballast_core::{Error, Result, paths};
use serde::Serialize;

use super::drive::{Which, path_on};
use super::{absolute, hotspots};
use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    /// List what's in this folder; the whole disk if left out
    #[arg(conflicts_with = "largest")]
    path: Option<String>,
    /// List the disk's largest folders, wherever they are
    #[arg(long)]
    largest: bool,
    /// CSV unless --json is given
    #[arg(long)]
    format: Option<Kind>,
    /// A new file to write; printed if left out
    #[arg(long, value_name = "FILE")]
    output: Option<String>,
    #[command(flatten)]
    which: Which,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Kind {
    Csv,
    Json,
}

#[derive(Serialize)]
struct Answer {
    file: String,
    folders: usize,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let (reader, disk) = options.which.open()?;
    let empty = || Error::other("The index is empty. Run `ballast scan --full`.");
    let root = reader.db.root()?.ok_or_else(empty)?;
    let rows: Vec<ExportRow> = if options.largest {
        let folders = reader.hotspots(10, hotspots::floor(root.total, reader.is_startup()))?;
        folders.iter().map(|f| ExportRow::new(&f.path, &f.row, root.total)).collect()
    } else {
        let path = match (&options.path, disk) {
            (Some(path), disk) => paths::display(&path_on(disk.as_ref(), path)?),
            (None, Some(disk)) => disk.path,
            (None, None) => paths::display(paths::volume_root()),
        };
        let row = reader.folder(&path)?;
        let row = row.ok_or_else(|| Error::other(format!("{path} isn't a folder in Ballast's index.")))?;
        let inside = reader.db.children(row.id)?;
        inside.iter().map(|r| ExportRow::new(&paths::join(&path, &r.name), r, row.total)).collect()
    };
    let format = match options.format {
        Some(Kind::Json) => Format::Json,
        None if output.json => Format::Json,
        _ => Format::Csv,
    };
    let Some(file) = &options.output else { return export::write(&rows, format, BufWriter::new(std::io::stdout())) };
    let file = absolute(file)?;
    // Never over a file that's there: it may be the only copy of something.
    let new = std::fs::OpenOptions::new().write(true).create_new(true).open(paths::native(&file));
    let new = new.map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => Error::other(format!("{file} exists already. Choose another name.")),
        _ => e.into(),
    })?;
    export::write(&rows, format, BufWriter::new(new))?;
    output.show(&Answer { file, folders: rows.len() }, |a| println!("{} folders written to {}.", a.folders, a.file))
}
