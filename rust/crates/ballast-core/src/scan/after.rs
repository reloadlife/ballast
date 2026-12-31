//! What to measure again once files moved, without another scan.

use super::{Job, remeasure};
use crate::cleaner::Outcome;
use crate::history::TrashMove;
use crate::preferences::Preferences;
use crate::{Error, paths, platform, trash, volumes};

/// After a cleanup. The index catches up later when this fails; the cleanup
/// still stands.
pub fn after_cleanup(outcomes: &[Outcome], preferences: &Preferences) -> Vec<Error> {
    again(cleaned(outcomes, platform::has_full_disk_access()), preferences)
}

/// After things came back from the Trash.
pub fn after_put_back(restored: &[TrashMove], preferences: &Preferences) -> Vec<Error> {
    again(put_back(restored, platform::has_full_disk_access()), preferences)
}

fn again(touched: Vec<String>, preferences: &Preferences) -> Vec<Error> {
    remeasure(&touched, &volumes::holding(&touched), preferences, &Job::default())
}

/// `full`: everything can be read. What macOS hides in a partly emptied
/// folder would be indexed as gone.
fn cleaned(outcomes: &[Outcome], full: bool) -> Vec<String> {
    let mut touched: Vec<String> = outcomes
        .iter()
        .filter(|o| (o.succeeded() || !o.moves.is_empty()) && (full || o.note.is_none()))
        .map(|o| o.item.path.clone())
        .collect();
    // An app's data was in other folders.
    let with_apps = outcomes.iter().filter(|o| o.item.action.is_always_trashed());
    touched.extend(with_apps.flat_map(|o| &o.moves).map(|m| m.from.clone()));
    if full && !touched.is_empty() {
        touched.push(trash::home());
        touched.extend(trash_folders(outcomes.iter().flat_map(|o| &o.moves)));
    }
    touched
}

/// The items themselves, not the folders around them: those may hold things
/// this process can't read.
fn put_back(restored: &[TrashMove], full: bool) -> Vec<String> {
    let mut touched: Vec<String> = restored.iter().map(|m| m.from.clone()).collect();
    if full && !touched.is_empty() {
        touched.push(trash::home());
        touched.extend(trash_folders(restored.iter()));
    }
    touched
}

/// Where things went on other drives, each of which has its own Trash.
fn trash_folders<'a>(moves: impl Iterator<Item = &'a TrashMove>) -> Vec<String> {
    let home = trash::home();
    let folders = moves.filter_map(|m| paths::parent(&m.to)).filter(|f| *f != home && !paths::is_inside(f, &home));
    folders.map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Inventory;
    use crate::catalog::CleanAction;
    use crate::cleaner::PlanItem;
    use crate::safety::Rules;

    fn outcome(path: &str, error: Option<&str>, note: Option<&str>, moves: Vec<TrashMove>) -> Outcome {
        let rules = Rules::current(Inventory::default(), &Preferences::default());
        let item = PlanItem::assess("x", path, 1, CleanAction::Remove, &rules);
        Outcome { item, error: error.map(Into::into), note: note.map(Into::into), moves }
    }

    #[test]
    fn what_moved_and_every_trash_it_went_to_are_measured() {
        let moved = TrashMove::new("/media/usb/b", "/media/usb/.Trash-1000/files/b");
        let outcomes = [
            outcome("/a", None, None, Vec::new()),
            outcome("/media/usb/b", Some("half"), None, vec![moved.clone()]),
            outcome("/kept", Some("in use"), None, Vec::new()),
            outcome("/hidden", None, Some("some was hidden"), Vec::new()),
        ];
        let other = "/media/usb/.Trash-1000/files".to_owned();
        let home = trash::home();
        assert_eq!(
            cleaned(&outcomes, true),
            ["/a", "/media/usb/b", "/hidden", &home, &other].map(str::to_owned).to_vec()
        );
        assert_eq!(cleaned(&outcomes, false), ["/a", "/media/usb/b"]);
        assert!(cleaned(&outcomes[2..3], true).is_empty(), "nothing moved, so nothing is measured");
        assert_eq!(put_back(&[moved], true), ["/media/usb/b".to_owned(), home, other]);
        assert!(put_back(&[], true).is_empty());
    }
}
