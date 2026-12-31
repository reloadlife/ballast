use ballast_core::reader::Reader;
use ballast_core::{Result, format, paths, walker};
use serde::Serialize;

use super::{Session, absolute};
use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    /// A file or folder
    path: String,
}

#[derive(Serialize)]
struct Answer {
    path: String,
    exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    what_it_is: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    when_removed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    guidance: Option<String>,
    verdict: &'static str,
    reason: String,
    /// `clean` accepts it: it's on the list, and safe.
    can_clean: bool,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let path = absolute(&options.path)?;
    let session = Session::new()?;
    let info = std::fs::symlink_metadata(paths::native(&path)).ok();
    let is_directory = info.as_ref().is_some_and(|i| i.is_dir());
    // Files are measured; folders come from the index, not from a walk.
    let mut bytes = if info.is_some() && !is_directory { walker::measure(&path) } else { None };
    let mut listed = None;
    if let Ok(reader) = Reader::startup() {
        if is_directory {
            bytes = reader.folder(&path)?.map(|r| r.total);
        }
        listed = session.suggestions(&reader, false)?.into_iter().find(|s| s.item.path == path);
    }
    // On the list, its verdict there counts: it knows how it would be cleaned.
    let can_clean = listed.as_ref().is_some_and(|s| s.can_clean());
    let safety = listed.map_or_else(|| session.rules.assess(&path, is_directory), |s| s.item.safety);
    let known = session.rules.known(&path);
    let entry = known.as_ref().map(|k| k.entry);
    let answer = Answer {
        exists: info.is_some(),
        size: bytes.map(format::bytes),
        bytes,
        what_it_is: known
            .as_ref()
            .map(|k| if k.is_inside { format!("Inside {}", k.entry.name) } else { k.entry.name.to_string() }),
        kind: entry.map(|e| e.kind.title()),
        when_removed: entry.map(|e| e.regenerates.to_string()),
        guidance: entry.and_then(|e| e.guidance.as_ref()).map(|g| g.to_string()),
        verdict: safety.level.word(),
        reason: safety.reason,
        can_clean,
        path,
    };
    output.show(&answer, |a| {
        println!("{}{}", a.path, a.size.as_ref().map_or(String::new(), |s| format!(": {s}")));
        for line in [&a.what_it_is, &a.when_removed, &a.guidance].into_iter().flatten() {
            println!("{line}");
        }
        println!("Verdict: {}. {}", a.verdict, a.reason);
        if !a.can_clean {
            println!("Not something `clean` takes: this one is yours to decide.");
        }
    })
}
