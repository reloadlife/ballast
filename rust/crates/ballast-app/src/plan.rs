//! What a person has chosen to clean, until they confirm it: what's ticked,
//! and what they added by hand.

use std::sync::Arc;

use ballast_core::catalog::Catalog;
use ballast_core::cleaner::PlanItem;
use ballast_core::paths;
use ballast_core::suggestions::Suggestion;
use ballast_core::volumes::MountedVolume;

use super::cleanup::{Ticks, can_tick};
use super::engine::CleanReport;

/// `list` is always what the last look found.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub ticks: Ticks,
    /// What Clean would clean now: ticked, and nothing twice.
    pub chosen: Arc<Vec<PlanItem>>,
    /// Added from the Explorer, a drive or Home.
    pub picked: Vec<PlanItem>,
    /// The drives those were found on, as they were then.
    pub picked_on: Vec<MountedVolume>,
    pub permanently: bool,
}

impl Plan {
    /// There's a new list: what's gone from it isn't ticked any more.
    pub fn keep(&mut self, list: &[Suggestion]) {
        let there: Vec<&PlanItem> = list.iter().map(|s| &s.item).chain(&self.picked).collect();
        self.ticks.keep(&there);
        self.choose(list);
    }

    pub fn tick(&mut self, items: &[PlanItem], on: bool, list: &[Suggestion]) {
        items.iter().for_each(|item| self.ticks.set(item, on));
        self.choose(list);
    }

    pub fn tick_safe(&mut self, list: &[Suggestion]) {
        self.ticks.tick_safe(list, Catalog::current());
        self.choose(list);
    }

    pub fn untick_all(&mut self, list: &[Suggestion]) {
        self.ticks.clear();
        self.choose(list);
    }

    /// Adds something found in the Explorer, ticked: choosing it was the look
    /// it needed. What's on the list already is only ticked.
    pub fn pick(&mut self, item: PlanItem, drive: Option<MountedVolume>, list: &[Suggestion]) {
        if can_tick(&item) {
            drive.into_iter().for_each(|drive| self.pick_on(drive));
            self.ticks.set(&item, true);
            if !self.is_listed(&item, list) {
                self.picked.push(item);
            }
        }
        self.choose(list);
    }

    /// Adds what a search found, unticked, for a person to look at.
    pub fn look_through(&mut self, found: Vec<PlanItem>, drive: Option<MountedVolume>, list: &[Suggestion]) {
        drive.into_iter().for_each(|drive| self.pick_on(drive));
        for item in found {
            if !self.is_listed(&item, list) {
                self.picked.push(item);
            }
        }
        self.choose(list);
    }

    fn is_listed(&self, item: &PlanItem, list: &[Suggestion]) -> bool {
        list.iter().map(|s| &s.item).chain(&self.picked).any(|known| known.path == item.path)
    }

    fn pick_on(&mut self, drive: MountedVolume) {
        if self.picked_on.iter().any(|d| d.path == drive.path && d.id != drive.id) {
            // Those were on another drive that was connected there.
            let (ticks, is_old) = (&mut self.ticks, |item: &PlanItem| paths::is_inside(&item.path, &drive.path));
            self.picked.iter().filter(|item| is_old(item)).for_each(|item| ticks.set(item, false));
            self.picked.retain(|item| !is_old(item));
        }
        self.picked_on.retain(|d| d.path != drive.path);
        self.picked_on.push(drive);
    }

    pub fn unpick(&mut self, path: &str, list: &[Suggestion]) {
        if let Some(at) = self.picked.iter().position(|p| p.path == path) {
            let item = self.picked.remove(at);
            self.ticks.set(&item, false);
        }
        self.choose(list);
    }

    pub fn unpick_all(&mut self, list: &[Suggestion]) {
        std::mem::take(&mut self.picked).iter().for_each(|item| self.ticks.set(item, false));
        self.choose(list);
    }

    /// After a cleanup: what went is off the list.
    pub fn took(&mut self, report: &CleanReport, list: &[Suggestion]) {
        let gone: Vec<&PlanItem> = report.outcomes.iter().filter(|o| o.succeeded()).map(|o| &o.item).collect();
        self.picked.retain(|p| !gone.iter().any(|g| g.path == p.path));
        gone.iter().for_each(|item| self.ticks.set(item, false));
        self.choose(list);
    }

    /// After anything about the ticks or the list changed.
    fn choose(&mut self, list: &[Suggestion]) {
        let items = list.iter().map(|s| &s.item).chain(&self.picked);
        self.chosen = Arc::new(self.ticks.chosen(items, Catalog::current()));
    }
}

#[cfg(test)]
mod tests {
    use ballast_core::catalog::{Category, CleanAction};
    use ballast_core::cleaner::Outcome;
    use ballast_core::safety::Safety;

    use super::super::cleanup::tests::{item, suggestion};
    use super::*;

    fn found(path: &str) -> PlanItem {
        item(path, CleanAction::Remove, Safety::caution("Look first"))
    }

    fn drive(id: &str, path: &str) -> MountedVolume {
        MountedVolume {
            id: id.into(),
            name: id.into(),
            path: path.into(),
            format: "ext4".into(),
            is_read_only: false,
            is_journaled: false,
            is_removable: true,
            total: 1,
            free: 1,
            device: 1,
        }
    }

    fn chosen(plan: &Plan) -> Vec<&str> {
        plan.chosen.iter().map(|i| i.path.as_str()).collect()
    }

    #[test]
    fn what_is_picked_is_ticked_and_listed_once() {
        let list = [suggestion("/h/.cache/a", Category::Caches, 10, Safety::safe("Comes back"))];
        let mut plan = Plan::default();
        plan.pick(found("/h/video"), None, &list);
        plan.pick(found("/h/video"), None, &list);
        plan.pick(list[0].item.clone(), None, &list);
        assert_eq!((plan.picked.len(), chosen(&plan).len()), (1, 2));
        // What's protected is never picked.
        plan.pick(item("/h/.ssh", CleanAction::Remove, Safety::blocked("Keys")), None, &list);
        assert_eq!(plan.picked.len(), 1);

        plan.unpick("/h/video", &list);
        assert_eq!(chosen(&plan), ["/h/.cache/a"]);
        plan.keep(&[]);
        assert!(plan.chosen.is_empty());
    }

    #[test]
    fn what_a_search_found_waits_for_a_tick() {
        let mut plan = Plan::default();
        plan.look_through(vec![found("/h/a.iso"), found("/h/b.iso")], None, &[]);
        plan.look_through(vec![found("/h/a.iso")], None, &[]);
        assert_eq!((plan.picked.len(), plan.chosen.len()), (2, 0));
        let all = plan.picked.clone();
        plan.tick(&all, true, &[]);
        assert_eq!(plan.chosen.len(), 2);
        plan.unpick_all(&[]);
        assert!(plan.picked.is_empty() && plan.chosen.is_empty() && plan.ticks == Ticks::default());
    }

    /// The same place, and other files: nothing chosen on the first goes.
    #[test]
    fn another_drive_in_the_same_place_takes_the_old_one_off_the_list() {
        let mut plan = Plan::default();
        plan.pick(found("/m/usb/old"), Some(drive("one", "/m/usb")), &[]);
        plan.pick(found("/m/usb/both"), Some(drive("one", "/m/usb")), &[]);
        plan.pick(found("/h/mine"), None, &[]);
        plan.pick(found("/m/usb/new"), Some(drive("two", "/m/usb")), &[]);
        assert_eq!(chosen(&plan), ["/h/mine", "/m/usb/new"]);
        assert_eq!(plan.picked_on.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["two"]);
        // Found on the new one, it waits for a tick of its own.
        plan.look_through(vec![found("/m/usb/both")], Some(drive("two", "/m/usb")), &[]);
        assert_eq!((plan.picked.len(), plan.chosen.len()), (3, 2));
    }

    #[test]
    fn only_what_went_leaves_the_list() {
        let mut plan = Plan::default();
        for path in ["/h/gone", "/h/stays"] {
            plan.pick(found(path), None, &[]);
        }
        let outcome = |path, error: Option<&str>| Outcome {
            item: found(path),
            error: error.map(str::to_owned),
            note: None,
            moves: Vec::new(),
        };
        let outcomes = vec![outcome("/h/gone", None), outcome("/h/stays", Some("In use"))];
        plan.took(&CleanReport { outcomes, record: None, problem: None, freed: 0 }, &[]);
        assert_eq!((chosen(&plan), plan.picked.len()), (vec!["/h/stays"], 1));
    }
}
