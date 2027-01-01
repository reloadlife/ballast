//! What the folders that grew say about themselves, from the sizes each
//! scan wrote down.

use std::collections::HashMap;

use ballast_core::apps::Inventory;
use ballast_core::catalog::CleanAction;
use ballast_core::cleaner::PlanItem;
use ballast_core::growth::{MINIMUM, Report, Row, Summary, name};
use ballast_core::preferences::Preferences;
use ballast_core::safety::Rules;
use ballast_core::{Result, dates, format, paths};

use super::text::plural;

pub const TITLE: &str = "What grew";
pub const READING: &str = "Reading the history…";

/// What the figures are compared with, and what went the other way.
pub fn note(summary: &Summary) -> String {
    let Some(Report { since, freed, .. }) = summary.report else {
        return "Each scan writes down how big your folders are, once a day.".into();
    };
    let shrank = if freed > 0 { format!(" Other folders shrank by {}.", format::bytes(freed)) } else { String::new() };
    format!("Compared with {}.{shrank}", dates::ago(since as i64))
}

/// Instead of a list: an icon, what it means, and why.
pub fn nothing(summary: &Summary) -> (&'static str, &'static str, String) {
    if summary.report.is_some() {
        let text = format!("No folder grew by more than {}.", format::bytes(MINIMUM));
        return ("circle-check", "Nothing grew much", text);
    }
    let days = plural(summary.days.max(1), "day");
    let text =
        format!("There's {days} of history so far. Scan again tomorrow, and the folders that grew are listed here.");
    ("trending-up", "Nothing to compare with yet", text)
}

pub fn figure(row: &Row) -> String {
    format!("+{}", format::bytes(row.bytes))
}

/// None for a folder that's gone, or too small by now to be written down.
pub fn now(row: &Row) -> Option<String> {
    row.size.map(|size| format!("now {}", format::bytes(size)))
}

/// What the figure leaves out, since it has rows of its own.
pub fn besides(row: &Row) -> Option<String> {
    let first = row.inside.first().map(|path| name(path))?;
    Some(match row.inside_count {
        1 => format!("Besides {first}, listed on its own"),
        n => format!("Besides {first} and {} listed on their own", plural(n - 1, "other folder")),
    })
}

/// Whether each may be cleaned, by path, as things are now.
pub fn judge(rows: &[Row]) -> Result<HashMap<String, PlanItem>> {
    let rules = Rules::current(Inventory::current(), &Preferences::load()?);
    let judge = |row: &Row| {
        let item = PlanItem::assess(paths::name(&row.path), &row.path, row.size?, CleanAction::Remove, &rules);
        Some((row.path.clone(), item))
    };
    Ok(rows.iter().filter_map(judge).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(inside: &[&str], inside_count: usize) -> Row {
        let inside = inside.iter().map(|path| (*path).to_owned()).collect();
        Row { path: "/h/code".into(), bytes: 2_000_000_000, change: 0, size: None, inside, inside_count }
    }

    #[test]
    fn what_a_figure_leaves_out_is_named() {
        assert_eq!(besides(&row(&[], 0)), None);
        assert_eq!(besides(&row(&["/h/code/a"], 1)).unwrap(), "Besides a, listed on its own");
        let many = besides(&row(&["/h/code/a", "/h/code/b"], 3)).unwrap();
        assert_eq!(many, "Besides a and 2 other folders listed on their own");
        assert_eq!((figure(&row(&[], 0)).as_str(), now(&row(&[], 0))), ("+2 GB", None));
    }

    #[test]
    fn an_empty_list_says_if_there_is_a_history() {
        let none = Summary::default();
        assert!(nothing(&none).2.contains("1 day of history") && note(&none).contains("once a day"));
        let quiet = Summary { report: Some(Report { since: 0., grew: Vec::new(), freed: 0 }), ..none };
        assert!(nothing(&quiet).2.contains("100 MB") && !note(&quiet).contains("shrank"));
        let shrank = Summary { report: Some(Report { since: 0., grew: Vec::new(), freed: 5_000_000 }), ..quiet };
        assert!(note(&shrank).ends_with("Other folders shrank by 5 MB."));
    }
}
