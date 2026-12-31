use ballast_core::files::{FileKind, LARGE_FILE_THRESHOLD};
use ballast_core::{Error, Result, dates, format};
use serde::Serialize;

use super::drive::Which;
use crate::output::{Output, date, scanned, size};

#[derive(clap::Args)]
pub struct Options {
    /// Leave out anything smaller, in megabytes
    #[arg(long, value_name = "MB", default_value_t = 0)]
    min: u32,
    /// Only files of this kind
    #[arg(long)]
    kind: Option<Kind>,
    /// How many to show
    #[arg(long, value_name = "N", default_value_t = 50)]
    limit: usize,
    #[command(flatten)]
    which: Which,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Kind {
    Video,
    /// Disk images, archives and installers
    Archive,
    /// Disks of virtual machines and containers
    Vm,
    Other,
}

#[derive(Serialize)]
struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    scanned_at: Option<String>,
    found: usize,
    /// All of those found, not just the ones shown.
    bytes: i64,
    files: Vec<File>,
}

#[derive(Serialize)]
struct File {
    path: String,
    bytes: i64,
    size: String,
    kind: FileKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_changed: Option<String>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let (reader, _) = options.which.open()?;
    let at = reader.scanned_at();
    let mut files = reader.large_files(usize::MAX)?.ok_or_else(not_listed)?;
    let kind = options.kind.map(|kind| match kind {
        Kind::Video => FileKind::Video,
        Kind::Archive => FileKind::Archive,
        Kind::Vm => FileKind::VirtualMachine,
        Kind::Other => FileKind::Other,
    });
    files.retain(|f| {
        f.row.file.bytes >= i64::from(options.min) * 1_000_000 && kind.is_none_or(|k| FileKind::of(&f.path) == k)
    });
    let shown = files.iter().take(options.limit).map(|f| File {
        path: f.path.clone(),
        bytes: f.row.file.bytes,
        size: format::bytes(f.row.file.bytes),
        kind: FileKind::of(&f.path),
        last_changed: date(f.row.file.modified),
    });
    let answer = Answer {
        scanned_at: at.map(dates::to_iso),
        found: files.len(),
        bytes: files.iter().map(|f| f.row.file.bytes).sum(),
        files: shown.collect(),
    };
    output.show(&answer, |a| {
        for file in &a.files {
            println!("{}  {}", size(file.bytes), file.path);
        }
        println!(
            "{} of {} shown, {} in all. Files under {} aren't listed one by one. {}",
            a.files.len(),
            a.found,
            format::bytes(a.bytes),
            format::bytes(LARGE_FILE_THRESHOLD),
            scanned(at)
        );
    })
}

pub fn not_listed() -> Error {
    Error::other("Large files are listed by a full scan, and there hasn't been one yet. Run `ballast scan --full`.")
}
