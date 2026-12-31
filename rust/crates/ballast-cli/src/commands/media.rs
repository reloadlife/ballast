use ballast_core::catalog::Catalog;
use ballast_core::media::{self, Location};
use ballast_core::reader::Reader;
use ballast_core::{Result, format};
use serde::Serialize;

use super::{Session, clean};
use crate::output::{Output, size};

#[derive(clap::Args)]
pub struct Options {
    /// Ask about each one that can be cleaned from here, at a terminal
    #[arg(long)]
    review: bool,
}

#[derive(Serialize)]
struct Answer {
    places: Vec<Line>,
}

#[derive(Serialize)]
struct Line {
    name: &'static str,
    path: String,
    /// All of it. `own_bytes` leaves out what has a line of its own.
    bytes: i64,
    own_bytes: i64,
    size: String,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    app: Option<String>,
    verdict: &'static str,
    reason: String,
    when_removed: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    guidance: Option<&'static str>,
    /// Ballast has a way to clean it, once a person says so.
    reviewable: bool,
    /// Cleaning this one on the list cleans it too.
    #[serde(skip_serializing_if = "Option::is_none")]
    covered_by: Option<String>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let session = Session::new()?;
    let found = media::locations(&Reader::startup()?, &session.rules, Catalog::current(), media::FLOOR);
    if options.review {
        return clean::decide(found.iter().filter_map(|l| l.item(&session.rules)).collect(), false, &session, None);
    }
    let line = |location: Location| Line {
        name: &location.entry.name,
        path: location.path,
        bytes: location.bytes,
        own_bytes: location.own_bytes,
        size: format::bytes(location.own_bytes),
        kind: location.entry.kind.title(),
        app: location.app,
        verdict: location.safety.level.word(),
        reason: location.safety.reason,
        when_removed: &location.entry.regenerates,
        guidance: location.entry.guidance.as_deref(),
        reviewable: location.action.is_some(),
        covered_by: location.covered_by,
    };
    let answer = Answer { places: found.into_iter().map(line).collect() };
    output.show(&answer, |a| {
        for line in &a.places {
            println!("{}  {}\n            {}", size(line.own_bytes), line.name, line.path);
            if let Some(guidance) = line.guidance.filter(|_| !line.reviewable) {
                println!("            {guidance}");
            }
        }
        if a.places.is_empty() {
            println!("No music or media app keeps anything big here.");
        } else {
            println!("--review asks about each one that can be cleaned from here.");
        }
    })
}
