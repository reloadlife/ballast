//! Whether the drives, their encryption, the firewall and updates are as
//! they should be. Only reads: no administrator rights, no repairs and no
//! self-tests, and what can't be read is said to be unknown, never fine.

mod linux;
mod macos;
#[cfg(test)]
mod tests;
mod windows;

use std::time::Duration;

use serde::Serialize;

use crate::command::{self, CommandError, Run, environment};
use crate::sync::{CancelFlag, few_at_a_time, unix_now};
use crate::system::System;
use crate::{Error, Result, format, status};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Passed,
    Attention,
    Unavailable,
    Information,
}

impl State {
    pub fn title(self) -> &'static str {
        match self {
            Self::Passed => "Passed",
            Self::Attention => "Needs attention",
            Self::Unavailable => "Unavailable",
            Self::Information => "Information",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub id: String,
    pub title: String,
    pub state: State,
    pub detail: String,
    /// The tool or file it was read from.
    pub source: String,
}

impl Check {
    pub fn new(id: &str, title: &str, state: State, detail: impl Into<String>, source: &str) -> Self {
        Self { id: id.into(), title: title.into(), state, detail: detail.into(), source: source.into() }
    }

    fn unavailable(id: &str, title: &str, error: &Error) -> Self {
        Self::new(id, title, State::Unavailable, error.to_string(), "Local check")
    }
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub storage: Vec<Check>,
    pub security: Vec<Check>,
    /// Unix seconds.
    pub date: i64,
}

enum Section {
    Storage,
    Security,
}

type Job = (Section, fn(&CancelFlag) -> Vec<Check>);

/// Every local check. `low_space` is what Settings warns below.
pub fn local(low_space: i64, cancel: &CancelFlag) -> Report {
    let jobs: &[Job] = match System::CURRENT {
        System::Mac => macos::JOBS,
        System::Linux => linux::JOBS,
        System::Windows => windows::JOBS,
    };
    let results = few_at_a_time(2, jobs, cancel, |(_, job)| job(cancel));
    let mut report = Report { date: unix_now(), ..Report::default() };
    for ((section, _), checks) in jobs.iter().zip(results) {
        let list = match section {
            Section::Storage => &mut report.storage,
            Section::Security => &mut report.security,
        };
        list.extend(checks.into_iter().flatten());
    }
    report.storage.push(capacity(low_space));
    report
}

fn capacity(low_space: i64) -> Check {
    let (id, title) = ("capacity", "Startup disk space");
    let Some(capacity) = status::capacity().filter(|c| c.total > 0) else {
        return Check::unavailable(id, title, &Error::other("Available capacity could not be read."));
    };
    let state = if capacity.free < low_space { State::Attention } else { State::Passed };
    let [free, total, low_space] = [capacity.free, capacity.total, low_space].map(format::bytes);
    let detail = format!("{free} available of {total}. Ballast warns below {low_space}; change that in Settings.");
    Check::new(id, title, state, detail, &format!("{} volume capacity", System::CURRENT.name()))
}

/// One of the system's own diagnostic tools, whatever it exits with.
fn run(program: &str, arguments: &[&str], cancel: &CancelFlag) -> Result<command::Output> {
    let run = Run::new(program, arguments.iter().copied())
        .environment(environment::diagnostics())
        .timeout(Duration::from_secs(15))
        .limit(16_000_000)
        .cancel(cancel)
        .background();
    let output = run.output().map_err(|e| {
        Error::other(match e {
            CommandError::TimedOut { .. } => "The check timed out. Try again later.",
            CommandError::Cancelled { .. } => "The check was cancelled.",
            CommandError::Launch { .. } => "The system tool for this check isn't available on this computer.",
        })
    })?;
    if output.truncated {
        return Err(Error::other("The diagnostic output exceeded the size limit."));
    }
    Ok(output)
}

fn succeeded(output: command::Output) -> Result<command::Output> {
    if output.succeeded() {
        return Ok(output);
    }
    let detail = output.tail();
    let detail = if detail.is_empty() { ".".into() } else { format!(": {detail}") };
    Err(Error::other(format!("The system tool could not complete this check (exit {}){detail}", output.status)))
}

/// A drive's own verdict on itself; None when it has none to give.
fn smart(id: &str, name: &str, failing: Option<bool>, unknown: &str, source: &str) -> Check {
    let (state, detail) = match failing {
        Some(false) => {
            (State::Passed, "The drive reports no SMART failure. This does not guarantee that it will not fail.")
        }
        Some(true) => {
            (State::Attention, "The drive reports a hardware failure. Back up your files and arrange a replacement.")
        }
        None => (State::Unavailable, unknown),
    };
    Check::new(&format!("{id}-smart"), &format!("{name} · SMART"), state, detail, source)
}

/// What some drives count besides. Missing values are never taken for zero.
#[derive(Debug, Default, Clone, Copy)]
struct Wear {
    percent_used: Option<i64>,
    spare: Option<i64>,
    spare_threshold: Option<i64>,
    media_errors: Option<u64>,
}

impl Wear {
    fn checks(&self, id: &str, source: &str) -> Vec<Check> {
        let state = |is_bad: bool| if is_bad { State::Attention } else { State::Information };
        let mut checks = Vec::new();
        if let Some(used) = self.percent_used.filter(|u| *u >= 0) {
            let detail = format!(
                "{used}% of the manufacturer's estimated write endurance has been used. This is not remaining lifespan."
            );
            checks.push(Check::new(&format!("{id}-wear"), "SSD endurance used", state(used >= 100), detail, source));
        }
        if let Some(spare) = self.spare.filter(|s| (0..=100).contains(s)) {
            let is_low = self.spare_threshold.is_some_and(|t| spare < t);
            let threshold = self
                .spare_threshold
                .map_or_else(|| "threshold unavailable".into(), |t| format!("manufacturer threshold {t}%"));
            let detail = format!("{spare}% · {threshold}");
            checks.push(Check::new(&format!("{id}-spare"), "Available spare capacity", state(is_low), detail, source));
        }
        if let Some(errors) = self.media_errors {
            let detail = format!("{errors} cumulative media errors reported by the drive.");
            checks.push(Check::new(&format!("{id}-errors"), "Media errors", state(errors > 0), detail, source));
        }
        checks
    }
}
