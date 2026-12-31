use ballast_core::history::{CleanupRecord, Origin, TrashLog};
use ballast_core::{Result, dates, format};
use serde::Serialize;

use crate::output::{Output, size};

#[derive(Serialize)]
struct Item {
    name: String,
    path: String,
    bytes: i64,
    size: String,
}

#[derive(Serialize)]
struct Cleanup {
    id: String,
    cleaned_at: String,
    /// person, auto_clean or agent.
    by: &'static str,
    bytes: i64,
    size: String,
    /// Deleted outright, rather than moved to the Trash.
    permanent: bool,
    can_put_back: bool,
    was_put_back: bool,
    items: Vec<Item>,
}

#[derive(Serialize)]
struct Answer {
    cleanups: Vec<Cleanup>,
}

/// Enough of an identifier to type.
pub fn short(record: &CleanupRecord) -> &str {
    record.id.get(..8).unwrap_or(&record.id)
}

pub fn title(record: &CleanupRecord) -> String {
    let names: Vec<&str> = record.items.iter().take(3).map(|i| i.title()).collect();
    match record.items.len() - names.len() {
        0 => names.join(", "),
        more => format!("{} and {more} more", names.join(", ")),
    }
}

fn row(record: &CleanupRecord) -> Cleanup {
    let item = |i: &ballast_core::history::CleanedItem| Item {
        name: i.title().to_owned(),
        path: i.path.clone(),
        bytes: i.bytes,
        size: format::bytes(i.bytes),
    };
    Cleanup {
        id: record.id.clone(),
        cleaned_at: dates::to_iso(record.unix_date()),
        by: match record.origin() {
            Origin::Person => "person",
            Origin::Auto => "auto_clean",
            Origin::Agent => "agent",
        },
        bytes: record.bytes(),
        size: format::bytes(record.bytes()),
        permanent: record.permanent,
        can_put_back: record.can_put_back(),
        was_put_back: record.was_put_back(),
        items: record.items.iter().map(item).collect(),
    }
}

pub fn run(output: &Output) -> Result<()> {
    let records = TrashLog::default().load();
    let cleanups = records.iter().rev().map(row).collect();
    output.show(&Answer { cleanups }, |a| {
        if a.cleanups.is_empty() {
            println!("Nothing has been cleaned yet.");
        }
        for (cleanup, record) in a.cleanups.iter().zip(records.iter().rev()) {
            let by = match record.origin() {
                Origin::Person => "you",
                Origin::Auto => "auto-clean",
                Origin::Agent => "command line or agent",
            };
            let state = match cleanup {
                c if c.can_put_back => "can be put back",
                c if c.was_put_back => "put back",
                c if c.permanent => "deleted",
                _ => "no longer in the Trash",
            };
            let when = dates::ago(record.unix_date());
            println!("{}  {}  {when}, by {by}: {} ({state})", short(record), size(cleanup.bytes), title(record));
        }
        if a.cleanups.iter().any(|c| c.can_put_back) {
            println!("`ballast put-back <id>` returns one from the Trash.");
        }
    })
}

#[cfg(test)]
mod tests {
    use ballast_core::history::CleanedItem;

    use super::*;

    #[test]
    fn a_cleanup_is_named_by_what_was_in_it() {
        let mut record = CleanupRecord::new(false, Origin::Auto);
        assert_eq!((title(&record).as_str(), short(&record).len()), ("", 8));
        for path in ["/a/one", "/a/two", "/a/three", "/a/four", "/a/five"] {
            let item = CleanedItem { name: String::new(), path: path.into(), bytes: 1, moves: Vec::new() };
            record.items.push(item);
        }
        assert_eq!(title(&record), "one, two, three and 2 more");
        assert_eq!(row(&record).by, "auto_clean");
    }
}
