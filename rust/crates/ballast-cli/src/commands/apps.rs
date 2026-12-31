use ballast_core::apps::Locations;
use ballast_core::apps::unused::{self, App};
use ballast_core::preferences::Preferences;
use ballast_core::programs::{Program, Programs};
use ballast_core::reader::Reader;
use ballast_core::sync::unix_now;
use ballast_core::text::plain;
use ballast_core::{Result, dates, format, paths, platform};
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

/// Every app on macOS that could be uninstalled, without sizes.
pub(super) fn installed() -> Vec<App> {
    unused::removable(&Locations::of(paths::home()), platform::has_full_disk_access())
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return programs(options, output);
    }
    let mut apps = installed();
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

#[derive(Serialize)]
struct Listed {
    #[serde(skip_serializing_if = "Option::is_none")]
    months: Option<i64>,
    apps: Vec<Row>,
    /// Apps that may be in use or not: nothing here would know.
    without_record: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    problems: Vec<String>,
}

/// An app on Linux or Windows.
#[derive(Serialize)]
struct Row {
    name: String,
    /// Other apps in the same package.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    with: Vec<String>,
    id: String,
    source: &'static str,
    package: String,
    version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    path: String,
    /// What its installer says it takes, without its data.
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<String>,
    /// Or last updated.
    #[serde(skip_serializing_if = "Option::is_none")]
    installed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_opened: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_opened_from: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data_path: Option<String>,
    open: bool,
    verdict: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

impl Row {
    fn new(program: Program) -> Self {
        let (verdict, reason) = match (program.refusal, program.is_open) {
            (Some(refusal), _) => ("blocked", Some(refusal)),
            (None, true) => ("quit_app_first", Some(format!("{} is open.", program.name))),
            (None, false) => ("check_first", None),
        };
        Self {
            with: program.others,
            id: program.id,
            source: program.source.word(),
            package: program.package,
            version: program.version,
            path: program.path,
            bytes: program.bytes,
            size: program.bytes.map(format::bytes),
            installed: program.installed.and_then(date),
            last_opened: program.last_opened.as_ref().and_then(|o| date(o.at)),
            last_opened_from: program.last_opened.map(|o| o.from),
            data_path: program.data,
            open: program.is_open,
            verdict,
            reason,
            name: program.name,
        }
    }

    fn print(&self) {
        let known_as = if self.package == self.name { String::new() } else { format!(" {}", self.package) };
        let opened = self.last_opened.as_deref().and_then(dates::from_iso);
        let opened =
            opened.map_or("no record of being opened".into(), |at| format!("last seen open {}", dates::ago(at)));
        let line = format!("{} ({}{known_as})  {opened}", self.name, self.source);
        println!("{}  {}", self.bytes.map_or_else(|| " ".repeat(10), size), plain(&line));
        if !self.with.is_empty() {
            println!("            with {}", plain(&self.with.join(", ")));
        }
        if let Some(reason) = &self.reason {
            println!("            {}", plain(reason));
        }
    }
}

/// On Linux and Windows, where a package manager or an uninstaller removes
/// apps, and few have a record of being opened.
fn programs(options: &Options, output: &Output) -> Result<()> {
    let preferences = Preferences::load()?;
    let listing = Programs::current().list(Reader::startup().ok().as_ref());
    let months = (!options.all).then(|| options.months.map_or(preferences.stale_months, i64::from));
    let mut apps = listing.programs;
    let without_record = apps.iter().filter(|p| !p.last_opened.as_ref().is_some_and(|o| o.is_complete)).count();
    if let Some(months) = months {
        let now = unix_now();
        apps.retain(|app| app.is_unused(months, now));
    }
    apps.sort_by_key(|app| std::cmp::Reverse(app.bytes));
    let apps = apps.into_iter().map(Row::new).collect();
    let answer = Listed { months, apps, without_record, problems: listing.problems };
    output.show(&answer, |a| {
        a.apps.iter().for_each(Row::print);
        if let Some(from) = a.apps.iter().find_map(|r| r.last_opened_from) {
            println!("When apps were open is from {from}.");
        }
        match a.months {
            _ if !a.apps.is_empty() => println!("`ballast uninstall` shows what removing one takes with it, and asks."),
            Some(months) => println!("No app here is known to be unopened for {months} months."),
            None => println!("No apps to remove."),
        }
        if a.months.is_some() && a.without_record > 0 {
            println!(
                "{} more: nothing records well enough when they were opened. `--all` lists them.",
                a.without_record
            );
        }
        a.problems.iter().for_each(|p| println!("{}", plain(p)));
    })
}
