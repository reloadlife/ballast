use ballast_core::catalog::Category;
use ballast_core::suggestions::Suggestion;
use ballast_core::{Result, dates, format};
use serde::Serialize;

use super::Session;
use super::drive::{self, Which};
use crate::output::{Output, date, scanned, size};

#[derive(clap::Args)]
pub struct Options {
    /// Leave out anything smaller, in megabytes
    #[arg(long, value_name = "MB", default_value_t = 0)]
    min: u32,
    /// How many to show
    #[arg(long, value_name = "N", default_value_t = 50)]
    limit: usize,
    #[command(flatten)]
    which: Which,
    /// Also ask Docker, Ollama and other tools that are running
    #[arg(long)]
    live: bool,
}

#[derive(Serialize)]
pub struct Item {
    pub name: String,
    pub path: String,
    pub bytes: i64,
    pub size: String,
    pub category: Category,
    pub verdict: &'static str,
    pub reason: String,
    pub action: String,
    /// `clean` accepts it. Everything else is for a person.
    pub can_clean: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frees_at_least: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frees_up_to: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_changed: Option<String>,
}

impl Item {
    pub fn new(suggestion: &Suggestion) -> Self {
        let (found, item) = (&suggestion.found, &suggestion.item);
        Self {
            name: item.name.clone(),
            path: item.path.clone(),
            bytes: item.bytes,
            size: format::bytes(item.bytes),
            category: found.target.category,
            verdict: item.safety.level.word(),
            reason: item.safety.reason.clone(),
            action: item.action.summary(),
            can_clean: suggestion.can_clean(),
            frees_at_least: item.reclaim.at_least,
            frees_up_to: item.reclaim.up_to,
            last_changed: date(found.newest.max(found.project_newest)),
        }
    }
}

#[derive(Serialize)]
struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    scanned_at: Option<String>,
    found: usize,
    items: Vec<Item>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let session = Session::new()?;
    let (reader, disk) = options.which.open()?;
    let mut list = drive::suggestions(&session, &reader, disk.as_ref(), options.live)?;
    let is_connected = disk.as_ref().is_none_or(|d| d.mounted.is_some());
    list.retain(|s| s.item.bytes >= i64::from(options.min) * 1_000_000);
    let at = reader.scanned_at();
    let answer = Answer {
        scanned_at: at.map(dates::to_iso),
        found: list.len(),
        items: list
            .iter()
            .take(options.limit)
            // Nothing can go from a drive that isn't there.
            .map(|s| Item { can_clean: is_connected && s.can_clean(), ..Item::new(s) })
            .collect(),
    };
    output.show(&answer, |a| {
        for item in &a.items {
            println!("{}  {}  {}", size(item.bytes), if item.can_clean { "safe" } else { "you " }, item.path);
            if !item.can_clean {
                println!("                  {}", if item.verdict == "safe" { &item.action } else { &item.reason });
            }
        }
        let how = match &disk {
            Some(disk) if !is_connected => format!("{} isn't connected, so nothing on it can be cleaned.", disk.name),
            Some(_) => "\"safe\" can go with `ballast clean --drive`; \"you\" needs a person to decide.".into(),
            None => "\"safe\" can go with `ballast clean`; \"you\" needs a person to decide.".into(),
        };
        println!("{} of {} shown. {how} {}", a.items.len(), a.found, scanned(at));
    })
}
