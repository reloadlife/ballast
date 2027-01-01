//! What the Media page says, for both apps.

use ballast_core::format;
use ballast_core::safety::Level;

use super::text;
use super::tools::{MEDIA_APPS, Media};

pub const TITLE: &str = "Media";
pub const READING: &str = "Looking at what apps keep…";
pub const NOTHING: &str = "Nothing big here";

/// What the page is for, and what it doesn't know.
pub fn note() -> String {
    format!("What music and media apps keep. On this system Ballast only knows {MEDIA_APPS} so far.")
}

pub fn nothing_note() -> String {
    format!("{MEDIA_APPS} keeps less than 50 MB here. Ballast doesn't know other media apps on this system yet.")
}

/// A place as people read it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub level: Level,
    pub name: String,
    /// The app, when it's here, and the path.
    pub at: String,
    /// What it means to clean it, how its app does where only that can, and
    /// what's in it but has a row of its own.
    pub notes: Vec<String>,
    /// Without what has a row of its own, so that rows add up.
    pub size: String,
}

pub fn row(one: &Media) -> Row {
    let place = &one.place;
    let app = place.app.as_ref().map_or(String::new(), |app| format!("{app} · "));
    let guidance = place.entry.guidance.clone().filter(|_| one.item.is_none());
    let inside = place.bytes - place.own_bytes;
    let inside = (inside > 0).then(|| format!("{} more is listed on its own.", format::bytes(inside)));
    Row {
        level: place.safety.level,
        name: place.entry.name.clone(),
        at: format!("{app}{}", text::path(&place.path)),
        notes: [Some(place.safety.reason.replace('`', "")), guidance, inside].into_iter().flatten().collect(),
        size: format::bytes(place.own_bytes),
    }
}

#[cfg(test)]
mod tests {
    use ballast_core::apps::Inventory;
    use ballast_core::catalog::CleanAction;
    use ballast_core::cleaner::PlanItem;
    use ballast_core::media::{Location, entries};
    use ballast_core::preferences::Preferences;
    use ballast_core::safety::{Rules, Safety};
    use ballast_core::system::System;

    use super::*;

    #[test]
    fn a_place_says_how_it_can_be_cleaned() {
        let entry = entries(System::Mac).find(|entry| entry.guidance.is_some()).unwrap();
        let guidance = entry.guidance.clone().unwrap();
        let place = Location {
            entry,
            path: "/h/Music/App".into(),
            bytes: 900_000_000,
            own_bytes: 300_000_000,
            safety: Safety::caution("`App` gets it again."),
            app: Some("App".into()),
            action: Some(CleanAction::Remove),
            covered_by: None,
        };
        let by_app = row(&Media { place: place.clone(), item: None });
        assert_eq!(by_app.notes, ["App gets it again.".into(), guidance, "600 MB more is listed on its own.".into()]);
        assert_eq!((by_app.size.as_str(), by_app.level), ("300 MB", Level::Caution));
        assert_eq!(by_app.at, format!("App · {}", text::path("/h/Music/App")));

        // What can be cleaned here needs no directions, and a place that's
        // all its own doesn't speak of others.
        let rules = Rules::current(Inventory::default(), &Preferences::default());
        let item = Some(PlanItem::assess(&entry.name, &place.path, place.bytes, CleanAction::Remove, &rules));
        let here = row(&Media { place: Location { own_bytes: 900_000_000, app: None, ..place }, item });
        assert_eq!(here.notes, ["App gets it again."]);
        assert_eq!(here.at, text::path("/h/Music/App"));
    }
}
