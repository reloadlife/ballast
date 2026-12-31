use ballast_core::growth::{self, GrowthStore, Period, Summary};
use ballast_core::sync::unix_now_f64;
use ballast_core::{Error, Result, dates, format, paths};
use serde::Serialize;

use crate::output::{Output, size};

#[derive(clap::Args)]
pub struct Options {
    /// How far back to look; the shortest there's history for if left out
    #[arg(long)]
    since: Option<Since>,
    /// How many folders to show
    #[arg(long, value_name = "N", default_value_t = 8)]
    limit: usize,
}

#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
enum Since {
    /// When the Ballast app was last opened
    LastOpen,
    Day,
    Week,
    Month,
}

const PERIODS: [(Since, Period, &str); 4] = [
    (Since::LastOpen, Period::LastOpen, "last-open"),
    (Since::Day, Period::Day, "day"),
    (Since::Week, Period::Week, "week"),
    (Since::Month, Period::Month, "month"),
];

fn word(period: Period) -> &'static str {
    PERIODS.iter().find(|p| p.1 == period).map_or("", |p| p.2)
}

#[derive(Serialize)]
struct Answer {
    /// What `--since` can be answered for now.
    periods: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    period: Option<&'static str>,
    /// When the sizes compared with were recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    since: Option<String>,
    grew: Vec<Row>,
    freed_bytes: i64,
    freed: String,
    /// The whole disk, since yesterday's last scan.
    #[serde(skip_serializing_if = "Option::is_none")]
    today_bytes: Option<i64>,
    days_recorded: usize,
}

#[derive(Serialize)]
struct Row {
    path: String,
    /// Without what the listed folders inside it already show.
    bytes: i64,
    size: String,
    change_bytes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    now_bytes: Option<i64>,
    inside: Vec<String>,
    inside_count: usize,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let asked = options.since.and_then(|since| PERIODS.iter().find(|p| p.0 == since)).map(|p| p.1);
    let root = paths::display(paths::volume_root());
    let summary = match GrowthStore::existing(&paths::growth())? {
        Some(store) => growth::summary(&store, &root, asked, options.limit, unix_now_f64())?,
        None => Summary::default(),
    };
    if let Some(asked) = asked.filter(|a| !summary.periods.contains(a)) {
        let known: Vec<&str> = summary.periods.iter().map(|p| word(*p)).collect();
        let known = if known.is_empty() { "nothing yet".into() } else { known.join(", ") };
        return Err(Error::other(format!(
            "No sizes were recorded around then, so {} can't be answered. There is history for: {known}. Every scan records some.",
            word(asked)
        )));
    }
    let since = summary.report.as_ref().map(|r| r.since as i64);
    let freed = summary.report.as_ref().map_or(0, |r| r.freed);
    let rows = summary.report.map(|r| r.grew).unwrap_or_default().into_iter().map(|r| Row {
        size: format::bytes(r.bytes),
        path: r.path,
        bytes: r.bytes,
        change_bytes: r.change,
        now_bytes: r.size,
        inside: r.inside,
        inside_count: r.inside_count,
    });
    let answer = Answer {
        periods: summary.periods.iter().map(|p| word(*p)).collect(),
        period: summary.period.map(word),
        since: since.map(dates::to_iso),
        grew: rows.collect(),
        freed_bytes: freed,
        freed: format::bytes(freed),
        today_bytes: summary.today,
        days_recorded: summary.days,
    };
    output.show(&answer, |a| {
        let (Some(period), Some(since)) = (summary.period, since) else {
            println!("Nothing to compare with yet. Every `ballast scan` records the day's folder sizes.");
            return;
        };
        println!("{}, compared with {}:", period.title(), dates::ago(since));
        for row in &a.grew {
            let more =
                if row.inside_count > 0 { format!(" (besides {})", row.inside.join(", ")) } else { String::new() };
            println!("{}  {}{more}", size(row.bytes), row.path);
        }
        if a.grew.is_empty() {
            println!("No folder grew by {} or more.", format::bytes(growth::MINIMUM));
        }
        if a.freed_bytes > 0 {
            println!("{} went from other folders.", a.freed);
        }
    })
}
