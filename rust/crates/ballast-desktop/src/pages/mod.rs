//! The app's pages. A new one is a file with a `PAGE`, and its line here.

pub mod apps;
pub mod cleanup;
pub mod drives;
pub mod duplicates;
pub mod explorer;
pub mod growth;
pub mod health;
pub mod history;
pub mod home;
pub mod homebrew;
pub mod media;
pub mod performance;
pub mod phone;
pub mod projects;
pub mod settings;
pub mod snapshots;
pub mod system_data;

use std::sync::LazyLock;

use gpui::{AnyView, App, Entity, Window};

use crate::state::Ballast;

pub type PageId = &'static str;

pub struct Page {
    pub id: PageId,
    pub title: &'static str,
    pub icon: &'static str,
    /// The sidebar's group; pages of one group stand together.
    pub group: &'static str,
    /// Has nothing to show before the first scan.
    pub needs_index: bool,
    /// A count beside its name; 0 shows none.
    pub badge: fn(&Ballast) -> usize,
    /// Made when it's first opened, and kept.
    pub open: fn(Entity<Ballast>, &mut Window, &mut App) -> AnyView,
}

/// In the sidebar's order.
const ALL: &[Page] = &[
    home::PAGE,
    cleanup::PAGE,
    explorer::PAGE,
    growth::PAGE,
    duplicates::PAGE,
    apps::PAGE,
    media::PAGE,
    system_data::PAGE,
    snapshots::PAGE,
    drives::PAGE,
    phone::PAGE,
    history::PAGE,
    projects::PAGE,
    homebrew::PAGE,
    performance::PAGE,
    health::PAGE,
    settings::PAGE,
];

/// Those with something to show on this computer.
pub fn pages() -> &'static [&'static Page] {
    static HERE: LazyLock<Vec<&Page>> = LazyLock::new(|| {
        let has_homebrew = crate::logic::tools::has_homebrew();
        ALL.iter().filter(|p| p.id != homebrew::PAGE.id || has_homebrew).collect()
    });
    &HERE
}

pub fn page(id: PageId) -> &'static Page {
    ALL.iter().find(|p| p.id == id).unwrap_or(&ALL[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_have_their_own_ids_and_groups_stand_together() {
        for (i, page) in ALL.iter().enumerate() {
            assert!(ALL[..i].iter().all(|p| p.id != page.id));
            let seen = ALL[..i].iter().position(|p| p.group == page.group);
            assert!(seen.is_none() || ALL[i - 1].group == page.group, "{}", page.id);
        }
    }
}
