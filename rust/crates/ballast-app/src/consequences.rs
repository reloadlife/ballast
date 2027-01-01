//! What pressing Clean will do to these items, in words. The confirmation
//! says exactly this.

use ballast_core::catalog::CleanAction;
use ballast_core::cleaner::PlanItem;
use ballast_core::format;
use ballast_core::reclaim::Reclaim;

use super::text::{TRASH, plural};

#[derive(Debug, Clone, PartialEq)]
pub struct Consequences {
    pub count: usize,
    pub reclaim: Reclaim,
    pub trashed: usize,
    pub deleted: usize,
    pub deleted_bytes: i64,
    /// Cleaned by a tool's own command, or compacted.
    pub in_place: usize,
    pub empties_trash: bool,
    has_uninstalls: bool,
}

impl Consequences {
    pub fn of(items: &[PlanItem], permanently: bool) -> Self {
        let is_gone = |item: &&PlanItem| {
            item.action == CleanAction::EmptyTrash
                || (permanently && !item.action.is_always_trashed() && !item.action.is_always_permanent())
        };
        let gone: Vec<&PlanItem> = items.iter().filter(is_gone).collect();
        let in_place = |i: &&PlanItem| matches!(i.action, CleanAction::Command(_) | CleanAction::Vacuum { .. });
        let in_place = items.iter().filter(in_place).count();
        Self {
            count: items.len(),
            reclaim: Reclaim::total(items.iter().map(|i| i.reclaim)),
            trashed: items.len() - gone.len() - in_place,
            deleted: gone.len(),
            deleted_bytes: gone.iter().map(|i| i.bytes).sum(),
            in_place,
            empties_trash: items.iter().any(|i| i.action == CleanAction::EmptyTrash),
            has_uninstalls: items.iter().any(|i| i.action.is_always_trashed()),
        }
    }

    /// Something is deleted for good: that takes a confirmation of its own.
    pub fn is_irreversible(&self) -> bool {
        self.deleted > 0
    }

    fn is_mixed(&self) -> bool {
        [self.trashed, self.deleted, self.in_place].iter().filter(|n| **n > 0).count() > 1
    }

    /// What it gives back: words before a figure, and the figure. Either can
    /// be missing.
    pub fn figure(&self) -> (&'static str, Option<String>) {
        let words = match self.reclaim {
            r if r.is_exact() => "",
            r if r.up_to.is_none() => "size not known",
            _ => "up to",
        };
        (words, self.reclaim.up_to.map(format::bytes))
    }

    /// "3 to the Trash · 2 cleaned by their tools".
    pub fn summary(&self) -> String {
        self.parts().join(" · ")
    }

    /// "2 items to the Trash", "1 cleaned by its tool".
    fn parts(&self) -> Vec<String> {
        let mut parts = Vec::new();
        let count = |count: usize, is_first: bool| if is_first { plural(count, "item") } else { count.to_string() };
        if self.trashed > 0 {
            parts.push(format!("{} to the {TRASH}", count(self.trashed, true)));
        }
        if self.deleted > 0 {
            let bytes = format::bytes(self.deleted_bytes);
            parts.push(format!("{} deleted permanently ({bytes})", count(self.deleted, parts.is_empty())));
        }
        if self.in_place > 0 {
            let tools = if self.in_place == 1 { "its tool" } else { "their tools" };
            parts.push(format!("{} cleaned by {tools}", count(self.in_place, parts.is_empty())));
        }
        parts
    }

    /// The summary, when the question alone doesn't say it.
    pub fn details(&self) -> Option<String> {
        (self.parts().len() > 1).then(|| format!("{}.", self.summary()))
    }

    /// What it means for getting things back.
    pub fn undo(&self) -> String {
        if self.empties_trash {
            let warning = format!(
                "Emptying the {TRASH} permanently deletes everything already in it, including on connected drives."
            );
            return if self.trashed > 0 {
                format!("{warning} The other items move to the {TRASH} afterwards, so Put Back still works for them.")
            } else {
                warning
            };
        }
        if self.is_irreversible() {
            let apps = if self.has_uninstalls { format!(" Apps still go to the {TRASH}.") } else { String::new() };
            return format!("Deleting can't be undone.{apps}");
        }
        match (self.in_place > 0, self.trashed > 0) {
            (true, true) => {
                format!("Put Back returns what went to the {TRASH}. What a tool cleans is gone at once.")
            }
            (true, false) => "Each tool cleans up after itself, right away.".into(),
            _ => format!("Put Back returns everything until you empty the {TRASH}."),
        }
    }

    pub fn question(&self) -> String {
        let size = self.reclaim.phrase().map_or(String::new(), |p| format!(" ({p})"));
        let items = plural(self.count, "item");
        if self.is_mixed() || (self.in_place > 0 && !self.is_irreversible()) {
            format!("Clean {items}{size}?")
        } else if self.empties_trash {
            format!("Empty the {TRASH} permanently?")
        } else if self.is_irreversible() {
            format!("Delete {items} ({}) permanently?", format::bytes(self.deleted_bytes))
        } else {
            format!("Move {items}{size} to the {TRASH}?")
        }
    }

    pub fn confirm(&self) -> String {
        if self.is_mixed() {
            if self.is_irreversible() { "Clean and Delete Permanently".into() } else { "Clean".into() }
        } else if self.empties_trash {
            format!("Empty {TRASH} Permanently")
        } else if self.is_irreversible() {
            "Delete Permanently".into()
        } else if self.in_place > 0 {
            "Clean".into()
        } else {
            format!("Move to {TRASH}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::cleanup::tests::item;
    use super::*;
    use ballast_core::safety::Safety;

    fn of(actions: &[CleanAction], permanently: bool) -> Consequences {
        let items: Vec<PlanItem> = actions.iter().map(|a| item("/x", a.clone(), Safety::safe(""))).collect();
        Consequences::of(&items, permanently)
    }

    #[test]
    fn says_what_goes_where() {
        let npm = CleanAction::Command("npm cache clean --force".into());
        let (remove, empty) = (CleanAction::Remove, CleanAction::EmptyTrash);
        let trash = of(&[remove.clone(), CleanAction::Contents], false);
        assert!(!trash.is_irreversible());
        assert_eq!(trash.summary(), format!("2 items to the {TRASH}"));
        assert_eq!(trash.question(), format!("Move 2 items (up to 2 KB) to the {TRASH}?"));
        assert_eq!(trash.confirm(), format!("Move to {TRASH}"));

        let deleted = of(&[remove.clone(), remove.clone()], true);
        assert!(deleted.is_irreversible());
        assert_eq!((deleted.confirm().as_str(), deleted.deleted_bytes), ("Delete Permanently", 2000));
        assert_eq!(deleted.question(), "Delete 2 items (2 KB) permanently?");

        let tools = of(std::slice::from_ref(&npm), true);
        assert!(!tools.is_irreversible());
        assert_eq!((tools.confirm().as_str(), tools.trashed), ("Clean", 0));

        let emptied = of(&[empty.clone(), remove.clone()], false);
        assert!(emptied.is_irreversible() && emptied.undo().contains("Put Back still works"));
        assert_eq!(emptied.confirm(), "Clean and Delete Permanently");
        assert_eq!(of(&[empty], false).confirm(), format!("Empty {TRASH} Permanently"));
        assert_eq!(of(&[npm, remove], false).undo().split('.').count(), 3);
    }

    #[test]
    fn an_uninstall_goes_to_the_trash_whatever_was_chosen() {
        let app = CleanAction::Uninstall { bundle_id: "x".into(), data: vec![] };
        let consequences = of(&[app], true);
        assert_eq!((consequences.deleted, consequences.trashed), (0, 1));
    }
}
