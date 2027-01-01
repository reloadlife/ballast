use ballast_core::catalog::Catalog;
use ballast_core::findings::{self, Action, Dismissals, Finding, Inputs, Rank};
use ballast_core::monitor::history::History;
use ballast_core::reader::Reader;
use ballast_core::sync::{CancelFlag, unix_now};
use ballast_core::system::System;
use ballast_core::text::plain;
use ballast_core::{Error, Result, catalog::shell_quote, health, paths, platform, status, trash};
use serde::Serialize;

use super::{Session, person};
use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    /// Hide one for 30 days, or until it's clearly worse; for you, at a terminal
    #[arg(long, value_name = "ID")]
    not_now: Option<String>,
    /// Show hidden ones too
    #[arg(long)]
    all: bool,
    /// Stop hiding what --not-now hid; for you, at a terminal
    #[arg(long, conflicts_with = "not_now")]
    bring_back: bool,
}

#[derive(Serialize)]
struct Row {
    id: String,
    rank: Rank,
    title: String,
    why: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    verdict: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frees_at_least: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frees_up_to: Option<i64>,
    /// The command that shows more, or does it once a person agrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<String>,
}

#[derive(Serialize)]
struct Answer {
    findings: Vec<Row>,
    hidden: usize,
    /// False when space on the disk couldn't be looked at.
    scanned: bool,
}

impl From<&Finding> for Row {
    fn from(finding: &Finding) -> Self {
        Self {
            id: finding.id(),
            rank: finding.rank,
            title: finding.title.clone(),
            why: finding.why.clone(),
            verdict: finding.level.map(|l| l.word()),
            frees_at_least: finding.reclaim.and_then(|r| r.at_least),
            frees_up_to: finding.reclaim.and_then(|r| r.up_to),
            command: command(&finding.action),
        }
    }
}

fn command(action: &Action) -> Option<String> {
    Some(match action {
        Action::ReviewReady => "ballast clean --safe".into(),
        Action::ReviewWaiting => "ballast list".into(),
        Action::EmptyTrash => format!("ballast clean --review {}", shell_quote(&trash::home())),
        Action::LargestFiles => "ballast folder".into(),
        Action::HealthChecks => "ballast health".into(),
        Action::RescanLocked => "ballast scan --full".into(),
        Action::Installers => "ballast installers".into(),
        Action::UnusedApps => "ballast apps".into(),
        Action::Growth => "ballast grew".into(),
        Action::AdminScan => "ballast admin-scan".into(),
        Action::Activity => "ballast top".into(),
        Action::StartApp(_) | Action::FullDiskAccess => return None,
    })
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if options.not_now.is_some() || options.bring_back {
        person::required()?;
        platform::check_account()?;
    }
    if options.bring_back {
        Dismissals::clear()?;
    }
    let session = Session::new()?;
    let low_space = session.preferences.low_space_threshold();
    let mut inputs = Inputs::new(System::CURRENT).capacity(status::capacity(), low_space);
    inputs.health = Some(health::local(low_space, &CancelFlag::new()));
    let reader = Reader::startup().ok();
    if let Some(reader) = &reader {
        let list = session.suggestions(reader, false)?;
        let apps = &session.rules.apps;
        inputs = inputs.disk(reader, &list, Catalog::current(), apps)?.left_behind(
            reader,
            paths::home(),
            session.preferences.stale_months,
            apps,
        );
    }
    // Only what a monitor saved; a history that can't be read says nothing.
    inputs.load = History::default().lasting(unix_now()).unwrap_or_default();
    let found = findings::all(&inputs);
    let now = unix_now();
    if let Some(id) = &options.not_now {
        let finding = found.iter().find(|f| f.id() == *id);
        let finding = finding.ok_or_else(|| Error::other("There's no such finding now."))?;
        if !finding.can_dismiss() {
            return Err(Error::other("What's at risk can't be hidden."));
        }
        Dismissals::save(finding, now)?;
        println!("Hidden for 30 days, or until it's clearly worse.");
        return Ok(());
    }
    let dismissals = Dismissals::load();
    let shown: Vec<&Finding> = found.iter().filter(|f| options.all || !dismissals.hides(f, now)).collect();
    let answer = Answer {
        findings: shown.iter().map(|f| Row::from(*f)).collect(),
        hidden: found.len() - shown.len(),
        scanned: reader.is_some(),
    };
    output.show(&answer, |a| {
        for row in &a.findings {
            println!("{}\n  {}", plain(&row.title), plain(&row.why));
            println!(
                "  {}[{}]",
                row.command.as_ref().map_or(String::new(), |c| format!("{} ", plain(c))),
                plain(&row.id)
            );
        }
        if a.findings.is_empty() {
            println!("Nothing needs doing.");
        }
        if a.hidden > 0 {
            println!("{} hidden with --not-now; --all shows them, --bring-back stops hiding them.", a.hidden);
        }
        if !a.scanned {
            println!("The disk hasn't been scanned, so space isn't looked at. Run `ballast scan`.");
        }
    })
}
