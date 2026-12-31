use ballast_core::{Result, dates};
use serde::Serialize;

use super::drive::Which;
use crate::output::{Folder, Output, scanned};

#[derive(clap::Args)]
pub struct Options {
    /// Part of a folder's name
    text: String,
    /// How many to show
    #[arg(long, value_name = "N", default_value_t = 50)]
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

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let (reader, _) = options.which.open()?;
    let at = reader.scanned_at();
    let folders = reader.search(&options.text, options.limit)?;
    let folders = folders.iter().map(|f| Folder::new(&f.path, &f.row)).collect();
    output.show(&Answer { scanned_at: at.map(dates::to_iso), folders }, |a| {
        a.folders.iter().for_each(Folder::print);
        println!("{} found. {}", a.folders.len(), scanned(at));
    })
}
