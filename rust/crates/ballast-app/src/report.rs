//! How a cleanup went, in words.

use ballast_core::cleaner::Outcome;
use ballast_core::format;

use super::engine::{CleanReport, PutBack};
use super::text::{TRASH, plural};

/// What the result page says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    pub title: &'static str,
    pub has_problem: bool,
    /// The page's large figure, and what it means.
    pub figure: Option<String>,
    pub meaning: String,
    /// "3 of 4 items cleaned".
    pub count: Option<String>,
    pub notes: Vec<String>,
    pub can_put_back: bool,
}

pub fn told(report: &CleanReport, put_back: Option<&PutBack>) -> Told {
    let all = &report.outcomes;
    let done: Vec<&Outcome> = all.iter().filter(|o| o.succeeded()).collect();
    let trashed: i64 = done.iter().filter(|o| !o.moves.is_empty()).map(|o| o.item.bytes).sum();
    let has_problem = done.len() < all.len() || report.problem.is_some();
    let title = match (has_problem, done.is_empty()) {
        _ if put_back.is_some() => "Put back",
        (true, true) => "Nothing was cleaned",
        (true, false) => "Cleaned, with problems",
        _ if trashed > 0 => "Moved",
        _ => "Done",
    };
    // Tools and permanent deletes give their space back at once.
    let at_once = Some(report.freed).filter(|b| *b >= 1_000_000).map(format::bytes);
    let (figure, meaning) = match at_once {
        _ if put_back.is_some() => (None, String::new()),
        Some(freed) if trashed > 0 => (
            Some(trashed),
            format!("moved to the {TRASH}, which gives the space back when it's emptied. {freed} came back at once."),
        ),
        _ if trashed > 0 => (Some(trashed), format!("moved to the {TRASH}. The space comes back when it's emptied.")),
        Some(_) => (Some(report.freed), "of space came back".into()),
        _ if done.is_empty() => (None, "Everything is still where it was.".into()),
        _ => (None, "The disk has as much room as before.".into()),
    };
    let mut notes: Vec<String> = report.problem.iter().cloned().collect();
    for note in all.iter().filter_map(|o| o.note.as_ref()) {
        if !notes.contains(note) {
            notes.push(note.clone());
        }
    }
    Told {
        title,
        has_problem,
        figure: figure.map(format::bytes),
        meaning,
        count: put_back.is_none().then(|| format!("{} of {} cleaned", done.len(), plural(all.len(), "item"))),
        notes,
        can_put_back: put_back.is_none() && report.record.is_some() && all.iter().any(|o| !o.moves.is_empty()),
    }
}

/// "3 items back where they were"
pub fn back(count: usize) -> String {
    format!("{} back where {}", plural(count, "item"), if count == 1 { "it was" } else { "they were" })
}

/// How Put Back went, in one line.
pub fn restored(put_back: &PutBack) -> String {
    match put_back.restored {
        0 => "Nothing was put back".into(),
        _ if put_back.problems.is_empty() => "Everything is back where it was".into(),
        n => format!("{}, but not everything", back(n)),
    }
}

#[cfg(test)]
mod tests {
    use ballast_core::catalog::CleanAction;
    use ballast_core::history::TrashMove;
    use ballast_core::safety::Safety;

    use super::super::cleanup::tests::item;
    use super::*;

    fn outcome(error: Option<&str>, is_moved: bool, note: Option<&str>) -> Outcome {
        let moved = || serde_json::from_str::<TrashMove>(r#"{"from": "/a", "to": "/trash/a"}"#).unwrap();
        Outcome {
            item: item("/a", CleanAction::Remove, Safety::safe("")),
            error: error.map(str::to_owned),
            note: note.map(str::to_owned),
            moves: is_moved.then(moved).into_iter().collect(),
        }
    }

    fn report(outcomes: Vec<Outcome>, freed: i64) -> CleanReport {
        CleanReport { outcomes, record: Some("1".into()), problem: None, freed }
    }

    #[test]
    fn what_was_moved_and_what_came_back_are_told_apart() {
        let moved = told(&report(vec![outcome(None, true, None), outcome(None, true, None)], 0), None);
        assert_eq!((moved.title, moved.figure.as_deref(), moved.can_put_back), ("Moved", Some("2 KB"), true));
        assert_eq!(moved.count.as_deref(), Some("2 of 2 items cleaned"));
        assert!(moved.meaning.contains("when it's emptied"));

        let deleted = told(&report(vec![outcome(None, false, None)], 5_000_000), None);
        assert_eq!((deleted.title, deleted.figure.as_deref(), deleted.can_put_back), ("Done", Some("5 MB"), false));
        let both = told(&report(vec![outcome(None, true, None)], 5_000_000), None);
        assert!(both.figure.as_deref() == Some("1 KB") && both.meaning.ends_with("5 MB came back at once."));
    }

    #[test]
    fn problems_are_said_first_and_notes_once() {
        let mut failed = report(vec![outcome(Some("In use"), false, None)], 0);
        assert_eq!(told(&failed, None).title, "Nothing was cleaned");
        failed.problem = Some("It stopped".into());
        failed.outcomes.extend([outcome(None, true, Some("Kept one")), outcome(None, true, Some("Kept one"))]);
        let told_so = told(&failed, None);
        assert!(told_so.has_problem && told_so.title == "Cleaned, with problems");
        assert_eq!(told_so.notes, ["It stopped", "Kept one"]);
    }

    #[test]
    fn put_back_says_how_much_is_back() {
        let all = report(vec![outcome(None, true, None)], 0);
        let back = PutBack { restored: 1, ..PutBack::default() };
        let after = told(&all, Some(&back));
        assert_eq!((after.title, after.figure, after.count, after.can_put_back), ("Put back", None, None, false));
        assert_eq!(restored(&back), "Everything is back where it was");
        assert_eq!(restored(&PutBack::default()), "Nothing was put back");
        let some = PutBack { restored: 2, problems: vec!["a".into()], ..PutBack::default() };
        assert_eq!(restored(&some), "2 items back where they were, but not everything");
        assert_eq!(restored(&PutBack { restored: 1, ..some }), "1 item back where it was, but not everything");
    }
}
