use ballast_core::installers::{self, Installer};
use ballast_core::reader::Reader;
use ballast_core::system::System;
use ballast_core::{Result, format, paths};
use serde::Serialize;

use super::{Session, clean};
use crate::output::{Output, date, size};

#[derive(clap::Args)]
pub struct Options {
    /// Ask about each one, at a terminal, and move it to the Trash
    #[arg(long)]
    review: bool,
}

#[derive(Serialize)]
struct Answer {
    bytes: i64,
    size: String,
    installers: Vec<Line>,
}

#[derive(Serialize)]
struct Line {
    path: String,
    bytes: i64,
    size: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    added: Option<String>,
    /// The app it's named after, when that is installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    installed_app: Option<String>,
    /// Missing when the system didn't say.
    #[serde(skip_serializing_if = "Option::is_none")]
    mounted: Option<bool>,
    verdict: &'static str,
    reason: String,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let session = Session::new()?;
    let apps: Vec<String> = session.rules.apps.installed.iter().map(|a| a.name.clone()).collect();
    let folders = installers::folders(paths::home());
    let found = installers::scan(&folders, &apps, System::CURRENT, Reader::startup().ok().as_ref());
    if options.review {
        return clean::decide(found.iter().map(|i| i.item(&session.rules)).collect(), false, &session, None);
    }
    let line = |installer: &Installer| {
        let safety = installer.item(&session.rules).safety;
        Line {
            path: installer.path.clone(),
            bytes: installer.bytes,
            size: format::bytes(installer.bytes),
            added: date(installer.added),
            installed_app: installer.installed_app.clone(),
            mounted: installer.mounted,
            verdict: safety.level.word(),
            reason: safety.reason,
        }
    };
    let bytes = found.iter().map(|i| i.bytes).sum();
    let answer = Answer { bytes, size: format::bytes(bytes), installers: found.iter().map(line).collect() };
    output.show(&answer, |a| {
        for line in &a.installers {
            let app = line.installed_app.as_ref().map_or(String::new(), |app| format!("  {app} is installed"));
            let mounted = if line.mounted == Some(true) { "  mounted: eject it first" } else { "" };
            println!("{}  {}{app}{mounted}", size(line.bytes), line.path);
        }
        match a.installers.len() {
            0 => println!("No installers in Downloads, Desktop or Documents."),
            1 => println!("--review asks whether to move it to the Trash."),
            count => println!("{} in {count} installers. --review asks about each.", a.size),
        }
    })
}
