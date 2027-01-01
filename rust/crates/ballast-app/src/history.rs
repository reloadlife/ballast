//! The last cleanups, in words, and how putting them back went.

use ballast_core::history::{CleanupRecord, Origin};
use ballast_core::{dates, format};

use super::engine::{Past, PutBack};
use super::text::{self, TRASH, plural};

pub const TITLE: &str = "Cleanup history";
pub const LIMITS: &str = "The last 20 cleanups are kept. What was deleted permanently, or cleaned by a tool's own command, can't be put back.";
pub const NOTHING: &str = "No cleanups yet";

/// How many things of one cleanup are listed.
pub const ITEMS: usize = 200;
/// And how many of them name it.
const NAMES: usize = 3;

pub fn note() -> String {
    format!("Put Back returns what a cleanup moved to the {TRASH}, for as long as it's still there.")
}

pub fn nothing_note() -> String {
    format!("Each cleanup is listed here, with a way to put things back while they're in the {TRASH}.")
}

/// A cleanup as its row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub icon: &'static str,
    pub title: String,
    /// The first few things, so a cleanup can be recognized.
    pub names: String,
    /// "and 4 more" than those.
    pub more: Option<String>,
    pub state: String,
    pub size: String,
}

pub fn row(past: &Past) -> Row {
    let record = &past.record;
    let icon = match record.origin() {
        Origin::Auto => "sparkles",
        Origin::Agent => "terminal",
        Origin::Person if past.trashed > 0 => "trash-2",
        Origin::Person => "flame",
    };
    let first: Vec<String> = record.items.iter().take(NAMES).map(|i| text::path(i.title())).collect();
    let more = record.items.len() - first.len();
    Row {
        icon,
        title: title(record),
        names: first.join(", "),
        more: more_than(more),
        state: state(past),
        size: format::bytes(record.bytes()),
    }
}

fn title(record: &CleanupRecord) -> String {
    let (who, what) = match record.origin() {
        Origin::Auto => ("Auto-clean: ", "build folder"),
        Origin::Agent => ("Command line or agent: ", "item"),
        Origin::Person => ("", "item"),
    };
    format!("{who}{} · {}", plural(record.items.len(), what), dates::ago(record.unix_date()))
}

fn state(past: &Past) -> String {
    match (past.trashed, past.pending) {
        (0, _) if past.record.permanent => "Deleted permanently".into(),
        (0, _) => "Cleaned by its own tool, or emptied".into(),
        (all, left) if all == left => format!("In the {TRASH}"),
        (all, left) if left > 0 => format!("{left} of {all} still in the {TRASH}"),
        _ if past.record.was_put_back() => "Put back".into(),
        _ => format!("No longer in the {TRASH}"),
    }
}

/// "and 4 more"
fn more_than(count: usize) -> Option<String> {
    (count > 0).then(|| format!("and {} more", format::count(count as i64)))
}

/// What a cleanup took, with sizes, and "and 4 more" when there's more.
pub fn items(record: &CleanupRecord) -> (impl ExactSizeIterator<Item = (String, String)>, Option<String>) {
    let items = record.items.iter().take(ITEMS).map(|i| (text::path(i.title()), format::bytes(i.bytes)));
    (items, more_than(record.items.len().saturating_sub(ITEMS)))
}

/// How Put Back went for each cleanup it was asked for. Each answer belongs
/// to its own cleanup, and to no other one that's on the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Returned(Vec<PutBack>);

impl Returned {
    pub fn of(&self, record: &str) -> Option<&PutBack> {
        self.0.iter().find(|put_back| put_back.id == record)
    }

    pub fn add(&mut self, put_back: PutBack) {
        self.forget(&put_back.id);
        self.0.push(put_back);
    }

    /// Before it's tried again.
    pub fn forget(&mut self, record: &str) {
        self.0.retain(|put_back| put_back.id != record);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn past(head: &str, items: &str, (trashed, pending): (usize, usize)) -> Past {
        let json = format!(r#"{{"id": "1", "date": 0, {head} "items": [{items}]}}"#);
        Past { record: serde_json::from_str(&json).unwrap(), trashed, pending }
    }

    const THREE: &str =
        r#"{"name": "a", "path": "/x/a", "bytes": 1000}, {"path": "/x/b", "bytes": 1000}, {"name": "c", "path": "/c"}"#;

    #[test]
    fn a_row_says_what_went_and_where_it_is() {
        let shown = row(&past("", THREE, (3, 3)));
        assert_eq!((shown.icon, shown.names.as_str(), shown.size.as_str()), ("trash-2", "a, b, c", "2 KB"));
        assert!(shown.title.starts_with("3 items · "), "{}", shown.title);
        assert_eq!(shown.state, format!("In the {TRASH}"));
        let four = format!(r#"{THREE}, {{"name": "d", "path": "/d"}}"#);
        let long = row(&past("", &four, (4, 1)));
        assert_eq!((long.names.as_str(), long.more.as_deref(), shown.more), ("a, b, c", Some("and 1 more"), None));
        assert_eq!(row(&past("", &four, (4, 1))).state, format!("1 of 4 still in the {TRASH}"));
        assert_eq!(row(&past("", &four, (4, 0))).state, format!("No longer in the {TRASH}"));
        let back = r#"{"path": "/a", "moves": [{"from": "/a", "to": "/t/a", "restored": true}]}"#;
        assert_eq!(row(&past("", back, (1, 0))).state, "Put back");
    }

    #[test]
    fn who_cleaned_is_told_apart() {
        let auto = row(&past(r#""auto": true,"#, THREE, (3, 0)));
        assert!(auto.icon == "sparkles" && auto.title.starts_with("Auto-clean: 3 build folders · "));
        let agent = row(&past(r#""agent": true,"#, r#"{"path": "/a"}"#, (0, 0)));
        assert!(agent.icon == "terminal" && agent.title.starts_with("Command line or agent: 1 item · "));
        assert_eq!(agent.state, "Cleaned by its own tool, or emptied");
        let gone = row(&past(r#""permanent": true,"#, THREE, (0, 0)));
        assert_eq!((gone.icon, gone.state.as_str()), ("flame", "Deleted permanently"));
    }

    #[test]
    fn a_long_list_ends_with_how_many_more_there_are() {
        let many = vec![r#"{"path": "/a", "bytes": 2000}"#; ITEMS + 1200].join(",");
        let past = past("", &many, (0, 0));
        let (items, more) = items(&past.record);
        assert_eq!((items.len(), more.as_deref()), (ITEMS, Some("and 1,200 more")));
    }

    #[test]
    fn each_answer_belongs_to_its_own_cleanup() {
        let mut returned = Returned::default();
        returned.add(PutBack { id: "1".into(), restored: 1, problems: Vec::new() });
        returned.add(PutBack { id: "2".into(), restored: 0, problems: vec!["a".into()] });
        returned.add(PutBack { id: "2".into(), restored: 3, problems: Vec::new() });
        assert_eq!([returned.of("1"), returned.of("2")].map(|p| p.unwrap().restored), [1, 3]);
        returned.forget("1");
        assert!(returned.of("1").is_none() && returned.of("2").is_some());
    }
}
