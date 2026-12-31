use ballast_core::monitor::groups::Severity;
use ballast_core::monitor::history::{History, Range};
use ballast_core::monitor::text;
use ballast_core::preferences::Preferences;
use ballast_core::{Result, dates, sync};
use serde::Serialize;

use super::monitor::{range, rounded};
use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    /// How far back: 15m, 1h, 6h, 24h or 7d
    #[arg(long, value_name = "RANGE", default_value = "24h", value_parser = range)]
    range: Range,
    /// How many to show
    #[arg(long, value_name = "N", default_value_t = 40)]
    limit: usize,
}

#[derive(Serialize)]
struct Line {
    at: String,
    app: String,
    severity: Severity,
    summary: String,
    cpu_percent: f64,
    memory_bytes: i64,
    memory: String,
}

/// From the settings; missing where the alert is off.
#[derive(Serialize)]
struct Thresholds {
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_percent: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_percent: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_celsius: Option<i64>,
}

#[derive(Serialize)]
struct Answer {
    range: &'static str,
    /// What slowed the computer down, the newest first.
    events: Vec<Line>,
    alerts_at: Thresholds,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let preferences = Preferences::load()?;
    let events = History::default().events(options.range, options.limit, sync::unix_now())?;
    let times: Vec<i64> = events.iter().map(|e| e.at).collect();
    let answer = Answer {
        range: options.range.title(),
        events: events
            .into_iter()
            .map(|e| Line {
                at: dates::to_iso(e.at),
                app: e.app,
                severity: e.severity,
                summary: e.summary,
                cpu_percent: rounded(e.cpu),
                memory_bytes: e.memory,
                memory: text::memory(e.memory.max(0) as u64),
            })
            .collect(),
        alerts_at: Thresholds {
            cpu_percent: preferences.high_cpu_alert.then_some(preferences.high_cpu_threshold),
            memory_percent: preferences.high_memory_alert.then_some(preferences.high_memory_threshold),
            cpu_celsius: preferences.high_temp_alert.then_some(preferences.high_temp_threshold_c),
        },
    };
    output.show(&answer, |a| {
        for (event, at) in a.events.iter().zip(times) {
            let mark = if event.severity == Severity::Critical { "!" } else { " " };
            println!("{:>14} {mark} {}: {}", dates::ago(at), event.app, event.summary);
        }
        if a.events.is_empty() {
            println!("Nothing stood out in the last {}, while anything was watching.", a.range);
        }
        let of = |value: Option<i64>, unit: &str| value.map_or("off".into(), |v| format!("{v}{unit}"));
        let at = &a.alerts_at;
        println!(
            "Alerts: CPU {}, memory {}, temperature {}. They come from the app or `ballast monitor --watch` while it runs.",
            of(at.cpu_percent, "%"),
            of(at.memory_percent, "%"),
            of(at.cpu_celsius, " °C")
        );
    })
}
