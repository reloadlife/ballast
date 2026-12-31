use std::time::{Duration, Instant};

use ballast_core::catalog::Catalog;
use ballast_core::scan::ScanStatus;
use ballast_core::sync::{CancelFlag, unix_now_f64};
use ballast_core::unshared::{self, Request, UnsharedStore};
use ballast_core::{Error, Result, format, platform};
use serde::Serialize;

use super::drive::{self, Which, path_on};
use super::{Session, scan::refresh_status};
use crate::output::{Output, size};

/// Figures this new aren't measured again.
const FRESH: f64 = 3600.0;
const SAVE_EVERY: Duration = Duration::from_secs(30);

#[derive(clap::Args)]
pub struct Options {
    #[command(flatten)]
    which: Which,
    /// Paths as `list` shows them; everything on the list if left out
    paths: Vec<String>,
    /// Also what was measured in the last hour
    #[arg(long)]
    again: bool,
    /// Leave the computer to whoever is using it: slower, at idle priority
    #[arg(long)]
    background: bool,
}

#[derive(Serialize)]
struct Answer {
    items: Vec<Line>,
}

#[derive(Serialize)]
struct Line {
    path: String,
    bytes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    frees_at_least: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frees_up_to: Option<i64>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if options.background {
        platform::run_in_background();
    }
    let session = Session::new()?;
    let (reader, disk) = options.which.open()?;
    let mut list = drive::suggestions(&session, &reader, disk.as_ref(), false)?;
    let asked: Vec<String> = options.paths.iter().map(|p| path_on(disk.as_ref(), p)).collect::<Result<_>>()?;
    if let Some(unknown) = asked.iter().find(|a| !list.iter().any(|s| s.item.path == **a)) {
        return Err(Error::other(format!("Not on Ballast's list: {unknown}")));
    }
    list.retain(|s| asked.is_empty() || asked.contains(&s.item.path));
    let requests: Vec<Request> = list.iter().filter_map(|s| Request::of(&s.found)).collect();
    list.retain(|s| requests.iter().any(|r| r.path == s.item.path));

    let mut store = UnsharedStore::load();
    let due = |r: &&Request| options.again || !store.is_fresh(&r.path, &r.action, FRESH, unix_now_f64());
    let due: Vec<&Request> = requests.iter().filter(due).collect();
    let mut saved = Instant::now();
    for (i, request) in due.iter().enumerate() {
        output.progress(&ScanStatus {
            title: format!("Measuring {} of {}: {}", i + 1, due.len(), request.path),
            walk: None,
        });
        if let Some(bytes) = unshared::measure(request, Catalog::current(), &CancelFlag::new()) {
            store.set(bytes, &request.path, &request.action, unix_now_f64());
        }
        // So stopping a long run halfway doesn't lose it.
        if saved.elapsed() >= SAVE_EVERY {
            store.save(unix_now_f64())?;
            saved = Instant::now();
        }
    }
    output.end_progress();
    store.save(unix_now_f64())?;
    if !due.is_empty() && disk.is_none() {
        refresh_status(&session)?;
    }
    store.attach(&mut list);
    let items = list.into_iter().map(|s| Line {
        path: s.item.path,
        bytes: s.item.bytes,
        frees_at_least: s.item.reclaim.at_least,
        frees_up_to: s.item.reclaim.up_to,
    });
    output.show(&Answer { items: items.collect() }, |a| {
        for item in &a.items {
            let sure = match item.frees_at_least {
                None => "couldn't be measured".into(),
                Some(sure) if Some(sure) == item.frees_up_to => "all of it".into(),
                Some(sure) => format!("at least {}", format::bytes(sure)),
            };
            println!("{}  {}: {sure}", size(item.bytes), item.path);
        }
        println!("What cleaning each gives back even if everything else stays. Good for a day.");
    })
}
