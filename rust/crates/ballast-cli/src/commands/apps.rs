use ballast_core::apps::Locations;
use ballast_core::apps::unused::{self, App};
use ballast_core::reader::Reader;
use ballast_core::sync::unix_now;
use ballast_core::{Error, Result, dates, format, paths, platform};
use serde::Serialize;

use super::Session;
use crate::output::{Output, date, size};

#[derive(clap::Args)]
pub struct Options {
    /// Every app that can be removed, however recently it was opened
    #[arg(long)]
    all: bool,
    /// Not opened for this many months; Settings decides if left out
    #[arg(long, value_name = "N", conflicts_with = "all")]
    months: Option<u32>,
}

#[derive(Serialize)]
struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    months: Option<i64>,
    apps: Vec<Line>,
}

#[derive(Serialize)]
struct Line {
    name: String,
    path: String,
    id: String,
    /// With its data.
    bytes: i64,
    size: String,
    data_bytes: i64,
    /// Missing when the system has no record of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_opened: Option<String>,
    verdict: &'static str,
    reason: String,
}

/// Every app that could be uninstalled, without sizes.
pub(super) fn installed() -> Result<Vec<App>> {
    if !cfg!(target_os = "macos") {
        return Err(Error::other(
            "This only works on macOS. Here, your system's settings or package manager list and remove apps, and nothing records when one was last opened.",
        ));
    }
    Ok(unused::removable(&Locations::of(paths::home()), platform::has_full_disk_access()))
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let mut apps = installed()?;
    let session = Session::new()?;
    let months = (!options.all).then(|| options.months.map_or(session.preferences.stale_months, i64::from));
    if let Some(months) = months {
        let now = unix_now();
        apps.retain(|app| app.is_unused(months, now));
    }
    let reader = Reader::startup().ok();
    apps.iter_mut().for_each(|app| app.measure(reader.as_ref()));
    apps.sort_by_key(|app| std::cmp::Reverse(app.bytes + app.data_bytes));
    let line = |app: &App| {
        let item = app.item(&session.rules);
        Line {
            name: app.bundle.name.clone(),
            path: item.path,
            id: app.bundle.id.clone(),
            bytes: item.bytes,
            size: format::bytes(item.bytes),
            data_bytes: app.data_bytes,
            last_opened: app.last_used.and_then(date),
            verdict: item.safety.level.word(),
            reason: item.safety.reason,
        }
    };
    let answer = Answer { months, apps: apps.iter().map(line).collect() };
    output.show(&answer, |a| {
        for (line, app) in a.apps.iter().zip(&apps) {
            let opened =
                app.last_used.map_or("no record of being opened".into(), |at| format!("opened {}", dates::ago(at)));
            println!("{}  {}  {opened}", size(line.bytes), line.path);
            if line.verdict != "check_first" {
                println!("            {}", line.reason);
            }
        }
        match a.months {
            _ if !a.apps.is_empty() => println!("`ballast uninstall` moves one to the Trash with its data."),
            Some(months) => println!("You've opened every app in the last {months} months."),
            None => println!("No apps to remove."),
        }
    })
}
