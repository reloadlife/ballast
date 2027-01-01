//! What Home says about the disk, and where its parts lead.

use ballast_core::status::{Kind, Status};
use ballast_core::{format, paths, platform, trash};

use super::block::Part;
use super::cleanup::{Filter, View};
use super::engine::{CAN_SCAN_AS_ADMIN, Place};
use super::text::plural;

/// Few enough to read at a glance.
pub const SHORT_LIST: usize = 5;
pub const NOTHING: &str = "Nothing to do";
pub const BRING_BACK_HINT: &str = "Show again what you put off with Not Now";
pub const LATER_HINT: &str = "Not now: hides this for 30 days, or until it gets worse";

pub fn free_on(status: &Status) -> String {
    // Without a name of its own it's "This computer".
    format!("free on {}", status.volume_name.replacen("This", "this", 1))
}

pub fn used(status: &Status) -> String {
    format!("{} of {} used", format::bytes(status.used()), format::bytes(status.total_bytes))
}

/// Before anything is known about what can go.
pub fn not_yet(is_loading: bool) -> &'static str {
    if is_loading { "Looking for what can go…" } else { "What can go isn't known yet." }
}

pub fn nothing_note() -> String {
    format!("{} has room, and there's nothing worth cleaning.", platform::volume_name())
}

/// The button under a list that's longer than `SHORT_LIST`.
pub fn toggle(shows_all: bool, count: usize) -> String {
    if shows_all { "Show Fewer".into() } else { format!("Show All {count}") }
}

pub fn bring_back(hidden: usize) -> String {
    format!("Bring Back {hidden} Hidden")
}

/// What couldn't be measured, where no one can be asked for a password.
pub fn locked_note(locked: usize) -> Option<String> {
    (locked > 0 && !CAN_SCAN_AS_ADMIN).then(|| {
        let folders = plural(locked, "folder");
        format!(
            "{folders} belong to the system or another account and couldn't be measured. Their space is in System and other."
        )
    })
}

/// Where a part of the disk leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leads {
    ToFolder(Place),
    /// What can be cleaned right away.
    ToReady,
}

pub fn leads(part: Part) -> Leads {
    match part {
        Part::Kind(Kind::YourFiles) => Leads::ToFolder(Place::Path(paths::home().to_owned())),
        Part::Kind(Kind::Caches | Kind::BuildFiles) => Leads::ToReady,
        Part::Trash => Leads::ToFolder(Place::Path(trash::home())),
        Part::Kind(_) | Part::Free => Leads::ToFolder(Place::Top),
    }
}

/// Clean Up with only what can go right away.
pub fn ready() -> View {
    View { filter: Filter::Ready, ..View::default() }
}

/// Clean Up with only what waits for an app to quit.
pub fn waiting() -> View {
    View { filter: Filter::QuitFirst, ..View::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_cleaned_leads_to_clean_up_and_the_rest_to_its_folder() {
        assert_eq!(leads(Part::Kind(Kind::Caches)), Leads::ToReady);
        assert_eq!(leads(Part::Kind(Kind::BuildFiles)), Leads::ToReady);
        assert_eq!(leads(Part::Free), Leads::ToFolder(Place::Top));
        let Leads::ToFolder(Place::Path(home)) = leads(Part::Kind(Kind::YourFiles)) else { panic!("no folder") };
        assert_eq!(home, paths::home());
        assert_ne!(leads(Part::Trash), leads(Part::Kind(Kind::YourFiles)));
    }

    #[test]
    fn what_could_not_be_measured_is_said_where_nobody_can_be_asked() {
        assert_eq!(locked_note(0), None);
        assert_eq!(locked_note(3).is_some(), !CAN_SCAN_AS_ADMIN);
    }

    #[test]
    fn the_button_says_what_it_does_next() {
        assert_eq!((toggle(false, 7).as_str(), toggle(true, 7).as_str()), ("Show All 7", "Show Fewer"));
        assert_eq!(bring_back(2), "Bring Back 2 Hidden");
    }
}
