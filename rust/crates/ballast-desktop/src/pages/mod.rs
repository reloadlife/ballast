//! The app's pages. A new one is a file with a `PAGE`, and its line here.

pub mod cleanup;
pub mod drives;
pub mod explorer;
pub mod history;
pub mod home;
pub mod settings;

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
pub const PAGES: &[Page] = &[home::PAGE, cleanup::PAGE, explorer::PAGE, drives::PAGE, history::PAGE, settings::PAGE];

pub fn page(id: PageId) -> &'static Page {
    PAGES.iter().find(|p| p.id == id).unwrap_or(&PAGES[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_have_their_own_ids_and_groups_stand_together() {
        for (i, page) in PAGES.iter().enumerate() {
            assert!(PAGES[..i].iter().all(|p| p.id != page.id));
            let seen = PAGES[..i].iter().position(|p| p.group == page.group);
            assert!(seen.is_none() || PAGES[i - 1].group == page.group, "{}", page.id);
        }
    }
}
