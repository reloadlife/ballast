//! What an auto-clean started by hand asks, and says when it's done.

use ballast_core::autoclean::Run;
use ballast_core::format;

use super::text::{TRASH, path, plural};

#[derive(Debug, PartialEq)]
pub struct Asked {
    pub title: String,
    pub lines: Vec<String>,
    pub confirm: String,
    /// Some rule deletes for good.
    pub is_irreversible: bool,
}

/// Longer lists are cut short, and say so.
const LISTED: usize = 8;

/// None when nothing is due.
pub fn question(run: &Run) -> Option<Asked> {
    let folders: Vec<_> = run.cleaned().collect();
    if folders.is_empty() {
        return None;
    }
    let forever = folders.iter().filter(|e| e.permanent).count();
    let count = plural(folders.len(), "folder");
    let size = format::bytes(run.cleaned_bytes());
    let mut lines: Vec<String> =
        folders.iter().take(LISTED).map(|e| format!("{} · {}", path(&e.path), format::bytes(e.bytes))).collect();
    if folders.len() > LISTED {
        lines.push(format!("and {} more", folders.len() - LISTED));
    }
    lines.push(match forever {
        0 => format!("They go to the {TRASH}, and Put Back returns them until it's emptied."),
        n if n == folders.len() => "By your rules they're deleted, not moved. That can't be undone.".into(),
        n => format!("By your rules {n} of them are deleted, not moved. That can't be undone."),
    });
    let (title, confirm) = match forever {
        0 => (format!("Move {count} ({size}) to the {TRASH}?"), format!("Move to {TRASH}")),
        n if n == folders.len() => (format!("Delete {count} ({size}) permanently?"), "Delete".into()),
        _ => (format!("Clean {count} ({size})?"), "Clean".into()),
    };
    Some(Asked { title, lines, confirm, is_irreversible: forever > 0 })
}

pub fn result(run: &Run) -> String {
    let failed = run.entries.iter().filter(|e| e.error.is_some()).count();
    let done = format!("Cleaned {}, {}.", plural(run.cleaned().count(), "folder"), format::bytes(run.cleaned_bytes()));
    if failed == 0 { done } else { format!("{done} {} stayed.", plural(failed, "folder")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ballast_core::artifacts::ArtifactKind;
    use ballast_core::autoclean::Entry;

    fn run(kinds: &[ArtifactKind]) -> Run {
        let entry = |(i, kind): (usize, &ArtifactKind)| Entry {
            path: format!("/h/p{i}/x"),
            kind: *kind,
            bytes: 1_000_000_000,
            error: None,
            permanent: false,
        };
        let entries = kinds.iter().enumerate().map(entry).collect();
        Run { date: 0, dry_run: true, entries, skipped: 0, freed: 0 }
    }

    #[test]
    fn a_rule_that_deletes_says_so_and_takes_the_tick() {
        let mut run = run(&[ArtifactKind::RustTarget, ArtifactKind::NodeModules]);
        let asked = question(&run).unwrap();
        assert!(!asked.is_irreversible && asked.title.starts_with("Move 2 folders (2 GB)"));
        run.entries[1].permanent = true;
        let asked = question(&run).unwrap();
        assert!(asked.is_irreversible && asked.title.starts_with("Clean 2") && asked.lines[2].contains("1 of them"));
        run.entries[0].permanent = true;
        assert!(question(&run).unwrap().title.starts_with("Delete 2 folders"));
    }

    #[test]
    fn nothing_due_asks_nothing_and_long_lists_are_cut() {
        assert_eq!(question(&run(&[])), None);
        let lines = question(&run(&[ArtifactKind::RustTarget; 12])).unwrap().lines;
        assert_eq!((lines.len(), lines[8].as_str()), (10, "and 4 more"));
    }

    #[test]
    fn what_stayed_is_counted() {
        let mut run = run(&[ArtifactKind::RustTarget; 2]);
        assert_eq!(result(&run), "Cleaned 2 folders, 2 GB.");
        run.entries[0].error = Some("in use".into());
        assert_eq!(result(&run), "Cleaned 1 folder, 1 GB. 1 folder stayed.");
    }
}
