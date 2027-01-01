//! Which copy of a file stays and which go. Nothing is chosen until a person
//! does; whatever they pick, one copy that lasts is kept.

use std::collections::{HashMap, HashSet};

use ballast_core::duplicates::{Copy, Group, Progress, Report, Stage};
use ballast_core::{format, paths};

use super::cleanup::Tick;
use super::text::{self, TRASH, plural};

pub const COMPARING: &str = "Comparing large files";
pub const CHECKING: &str = "Checking the copies";
pub const FIND: &str = "Find files you have twice";
pub const FIND_NOTE: &str = "Ballast compares the large files from the last scan. It reads as little as it can, one file at a time, and changes nothing.";
pub const NONE: &str = "No copies left over";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choices {
    /// By group; the suggested copy where nothing else was picked.
    kept: HashMap<usize, String>,
    going: HashSet<(usize, String)>,
}

/// What was decided about one group: the copy that stays, and those that go
/// with what each gives back.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub group: usize,
    pub kept: String,
    pub remove: Vec<(String, i64)>,
}

/// Why this copy can't be the one that's kept.
pub fn cant_keep(group: &Group, copy: &Copy) -> Option<&'static str> {
    if copy.is_in_trash() {
        return Some("It's in the Trash, and would go with it.");
    }
    (copy.may_be_cleaned && group.suggested_keep().is_some())
        .then_some("A cleanup may take what's in this folder, and it would be the last copy.")
}

impl Choices {
    pub fn kept<'a>(&'a self, at: usize, group: &'a Group) -> Option<&'a str> {
        self.kept.get(&at).map(String::as_str).or_else(|| group.suggested_keep())
    }

    pub fn keep(&mut self, at: usize, group: &Group, path: &str) {
        let Some(copy) = group.copies.iter().find(|c| c.path == path) else { return };
        if cant_keep(group, copy).is_none() {
            self.kept.insert(at, path.to_owned());
            self.going.remove(&(at, path.to_owned()));
        }
    }

    pub fn goes(&self, at: usize, path: &str) -> bool {
        self.going.contains(&(at, path.to_owned()))
    }

    /// Only once it's known which copy stays, and never that one.
    pub fn can_go(&self, at: usize, group: &Group, copy: &Copy) -> bool {
        !copy.is_in_trash() && self.kept(at, group).is_some_and(|kept| kept != copy.path)
    }

    pub fn set(&mut self, at: usize, group: &Group, path: &str, goes: bool) {
        let key = (at, path.to_owned());
        let can_go = group.copies.iter().any(|c| c.path == path && self.can_go(at, group, c));
        if goes && can_go {
            self.going.insert(key);
        } else {
            self.going.remove(&key);
        }
    }

    /// Every copy in one group but the one that stays, if that's known.
    pub fn set_group(&mut self, at: usize, group: &Group, goes: bool) {
        for copy in &group.copies {
            self.set(at, group, &copy.path, goes);
        }
    }

    /// How many of a group's other copies go. None when none of them can.
    pub fn tick(&self, at: usize, group: &Group) -> Option<Tick> {
        let others = || group.copies.iter().filter(|c| self.can_go(at, group, c));
        let (count, going) = (others().count(), others().filter(|c| self.goes(at, &c.path)).count());
        (count > 0).then_some(match going {
            0 => Tick::Off,
            _ if going == count => Tick::On,
            _ => Tick::Some,
        })
    }

    /// Every copy but the one that stays, wherever that's known.
    pub fn pick_all(&mut self, groups: &[Group]) {
        for (at, group) in groups.iter().enumerate() {
            self.set_group(at, group, true);
        }
    }

    /// What the copies that can go would free. Those in the Trash only do
    /// once it's emptied, which isn't done here.
    fn saving(&self, at: usize, group: &Group) -> i64 {
        let Some(kept) = self.kept(at, group) else { return 0 };
        let freed = group.freed(kept);
        let others = group.copies.iter().filter(|c| self.can_go(at, group, c));
        others.filter_map(|c| freed.get(c.path.as_str())).sum()
    }

    /// What there is to gain, with the copies that stay now.
    pub fn reclaimable(&self, groups: &[Group]) -> i64 {
        groups.iter().enumerate().map(|(at, group)| self.saving(at, group)).sum()
    }

    /// The same for one group, in words.
    pub fn gain(&self, at: usize, group: &Group) -> String {
        match self.kept(at, group) {
            // All of them are where a cleanup may take them.
            None => "Pick the one that stays".into(),
            Some(_) if self.tick(at, group).is_none() => "The rest is in the Trash".into(),
            Some(_) => match self.saving(at, group) {
                0 => "Nothing to gain".into(),
                bytes => format!("{} to gain", format::bytes(bytes)),
            },
        }
    }

    /// Under a copy: why it can't be kept, or how old it is and whether it's
    /// worth anything.
    pub fn note(&self, at: usize, group: &Group, copy: &Copy) -> String {
        if let Some(blocked) = cant_keep(group, copy) {
            return blocked.into();
        }
        let changed = format!("changed {}", text::changed(copy.modified));
        let freed = self.kept(at, group).and_then(|kept| group.freed(kept).get(copy.path.as_str()).copied());
        if freed == Some(0) { format!("{changed} · shares its storage, so it frees nothing") } else { changed }
    }

    pub fn clear(&mut self) {
        self.going.clear();
    }

    pub fn plan(&self, groups: &[Group]) -> Vec<Planned> {
        let plan = |(at, group): (usize, &Group)| {
            let kept = self.kept(at, group)?;
            let freed = group.freed(kept);
            let going = group.copies.iter().filter(|c| self.goes(at, &c.path) && self.can_go(at, group, c));
            let remove: Vec<(String, i64)> =
                going.map(|c| (c.path.clone(), freed.get(c.path.as_str()).copied().unwrap_or(0))).collect();
            (!remove.is_empty()).then(|| Planned { group: at, kept: kept.to_owned(), remove })
        };
        groups.iter().enumerate().filter_map(plan).collect()
    }
}

/// The report once some copies are gone. Places in it change, so choices
/// don't outlive it.
pub fn without(report: &Report, gone: &HashSet<&str>) -> Report {
    let rest = |group: &Group| {
        let copies = group.copies.iter().filter(|c| !gone.contains(c.path.as_str())).cloned().collect::<Vec<_>>();
        (copies.len() > 1).then(|| Group { copies, ..group.clone() })
    };
    Report {
        groups: report.groups.iter().filter_map(rest).collect(),
        cloned: report.cloned.clone(),
        hard_links: report.hard_links,
        protected_files: report.protected_files,
        checked: report.checked,
    }
}

/// "12 sets of copies, 3.4 GB to gain"
pub fn headline(sets: usize, gain: i64) -> String {
    format!("{} of copies, {} to gain", plural(sets, "set"), format::bytes(gain))
}

/// What was compared, what was left out, and which copy is kept.
pub fn details(report: &Report) -> String {
    let compared = format!("Among {}.", plural(report.checked, "large file"));
    let kept = "The oldest copy outside Downloads, the Desktop and the Trash stays, unless you pick another.";
    [compared, kept.into()].into_iter().chain(report.notes()).collect::<Vec<_>>().join(" ")
}

/// When no copies were found.
pub fn none(report: &Report) -> String {
    let compared = format!("Compared {}.", plural(report.checked, "large file"));
    std::iter::once(compared).chain(report.notes()).collect::<Vec<_>>().join(" ")
}

/// "3 copies of 1.2 GB"
pub fn count(group: &Group) -> String {
    format!("{} of {}", plural(group.copies.len(), "copy"), format::bytes(group.size))
}

/// A group is named after its first copy.
pub fn name(group: &Group) -> &str {
    paths::name(&group.copies[0].path)
}

/// Where a copy is, with its own name only if that's another one.
pub fn place(group: &Group, copy: &Copy) -> String {
    let has_same_name = paths::name(&copy.path) == name(group);
    text::path(if has_same_name { paths::parent(&copy.path).unwrap_or("/") } else { &copy.path })
}

/// How many copies go, and what they give back.
pub fn total(planned: &[Planned]) -> (usize, i64) {
    let copies = planned.iter().flat_map(|p| &p.remove);
    copies.fold((0, 0), |(count, bytes), (_, freed)| (count + 1, bytes + freed))
}

pub fn summary((count, bytes): (usize, i64)) -> String {
    if count == 0 { "Nothing ticked".into() } else { format!("{}, {}", plural(count, "copy"), format::bytes(bytes)) }
}

/// What to ask before they go: a title, what it means, and the button.
pub fn question((count, bytes): (usize, i64)) -> (String, Vec<String>, String) {
    let stays = "One copy of each stays. Ballast checks that it's still the same right before another goes.";
    let frees = if bytes > 0 {
        format!("Emptying the {TRASH} then frees {}. Until then, Put Back returns them.", format::bytes(bytes))
    } else {
        "Their storage is shared, so this frees nothing. Put Back returns them.".into()
    };
    let title = format!("Move {} to the {TRASH}?", plural(count, "copy"));
    (title, vec![stays.into(), frees], format!("Move to {TRASH}"))
}

/// How far a comparison is, and in words.
pub fn progress(at: Progress) -> (String, Option<f32>) {
    let share = |part: i64, whole: i64| (whole > 0).then_some(part as f32 / whole.max(1) as f32);
    match at.stage {
        Stage::Comparing => (
            format!("{} of {}", format::count(at.files as i64), plural(at.total_files, "file")),
            share(at.files as i64, at.total_files as i64),
        ),
        Stage::Reading => (
            format!("{} of {} read", format::bytes(at.bytes), format::bytes(at.total_bytes)),
            share(at.bytes, at.total_bytes),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ballast_core::duplicates::Stamp;

    fn group(copies: &[(&str, bool)]) -> (tempfile::TempDir, Group) {
        let dir = tempfile::tempdir().unwrap();
        let file = ballast_core::paths::from_native(&dir.path().join("x")).unwrap();
        std::fs::write(&file, "x").unwrap();
        let copy = |(at, (path, may_be_cleaned)): (usize, &(&str, bool))| Copy {
            path: (*path).into(),
            bytes: 100,
            modified: at as i64,
            sharing: None,
            may_be_cleaned: *may_be_cleaned,
            stamp: Stamp::of(&file).unwrap(),
        };
        let copies = copies.iter().enumerate().map(copy).collect();
        (dir, Group::new(copies, 100, String::new(), "/h"))
    }

    #[test]
    fn nothing_goes_by_itself_and_one_lasting_copy_stays() {
        let (_dir, group) = group(&[("/h/a", false), ("/h/b", false), ("/h/.cache/c", true), ("/h/.Trash/d", false)]);
        let groups = [group];
        let mut choices = Choices::default();
        assert!(choices.plan(&groups).is_empty());
        choices.pick_all(&groups);
        let plan = choices.plan(&groups);
        assert_eq!(plan[0].kept, "/h/a");
        assert_eq!(plan[0].remove, [("/h/b".to_owned(), 100), ("/h/.cache/c".to_owned(), 100)]);
        // Neither the cached copy nor the one in the Trash can be the last.
        choices.keep(0, &groups[0], "/h/.cache/c");
        choices.keep(0, &groups[0], "/h/.Trash/d");
        assert_eq!(choices.kept(0, &groups[0]), Some("/h/a"));
        choices.set(0, &groups[0], "/h/a", true);
        assert!(!choices.goes(0, "/h/a"));
        // Keeping another takes it off, and the first isn't picked for that.
        choices.keep(0, &groups[0], "/h/b");
        assert_eq!(choices.plan(&groups)[0].remove.len(), 1);
    }

    #[test]
    fn without_a_lasting_copy_a_person_says_which_stays() {
        let (_dir, group) = group(&[("/h/.cache/a", true), ("/h/.cache/b", true)]);
        let groups = [group];
        let mut choices = Choices::default();
        choices.pick_all(&groups);
        assert!(choices.plan(&groups).is_empty());
        choices.keep(0, &groups[0], "/h/.cache/b");
        choices.pick_all(&groups);
        assert_eq!(choices.plan(&groups)[0].remove[0].0, "/h/.cache/a");
    }

    #[test]
    fn a_whole_group_is_ticked_at_once_and_says_how_much_of_it_is() {
        let (_dir, group) = group(&[("/h/a", false), ("/h/b", false), ("/h/c", false), ("/h/.Trash/d", false)]);
        let mut choices = Choices::default();
        assert_eq!(choices.tick(0, &group), Some(Tick::Off));
        choices.set(0, &group, "/h/b", true);
        assert_eq!(choices.tick(0, &group), Some(Tick::Some));
        choices.set_group(0, &group, true);
        assert_eq!(choices.tick(0, &group), Some(Tick::On));
        let groups = [group];
        assert_eq!(summary(total(&choices.plan(&groups))), "2 copies, 200 bytes");
        choices.set_group(0, &groups[0], false);
        assert_eq!(summary(total(&choices.plan(&groups))), "Nothing ticked");
    }

    #[test]
    fn a_group_nobody_decided_about_has_nothing_to_tick_or_to_gain() {
        let (_dir, group) = group(&[("/h/.cache/a", true), ("/h/.cache/b", true)]);
        let groups = [group];
        let mut choices = Choices::default();
        assert_eq!((choices.tick(0, &groups[0]), choices.reclaimable(&groups)), (None, 0));
        assert_eq!(choices.gain(0, &groups[0]), "Pick the one that stays");
        choices.keep(0, &groups[0], "/h/.cache/b");
        assert_eq!((choices.tick(0, &groups[0]), choices.reclaimable(&groups)), (Some(Tick::Off), 100));
    }

    #[test]
    fn what_is_in_the_trash_already_is_nothing_to_gain() {
        let (_dir, first) = group(&[("/h/a", false), ("/h/b", false), ("/h/.Trash/c", false)]);
        let (_dir, second) = group(&[("/h/a", false), ("/h/.Trash/c", false)]);
        let groups = [first, second];
        let mut choices = Choices::default();
        assert_eq!(choices.gain(1, &groups[1]), "The rest is in the Trash");
        let gain = choices.reclaimable(&groups);
        choices.pick_all(&groups);
        assert_eq!((gain, total(&choices.plan(&groups))), (100, (1, 100)));
    }

    #[test]
    fn a_copy_that_frees_nothing_says_so() {
        let (_dir, mut group) = group(&[("/h/a/x", false), ("/h/b/x", false), ("/h/b/y", false)]);
        group.copies[1].stamp.identity.links = 2;
        let choices = Choices::default();
        assert!(choices.note(0, &group, &group.copies[1]).ends_with("so it frees nothing"));
        assert!(!choices.note(0, &group, &group.copies[2]).contains("nothing"));
        // The one that stays isn't about to free anything.
        assert!(!choices.note(0, &group, &group.copies[0]).contains("nothing"));
        let places = [1, 2].map(|i| place(&group, &group.copies[i]).replace('\\', "/"));
        assert_eq!(places, ["/h/b", "/h/b/y"]);
        assert!(question((1, 0)).1[1].contains("frees nothing"));
        assert!(question((2, 5_000_000)).1[1].contains("frees 5"));
    }

    #[test]
    fn a_group_ends_with_its_last_copy() {
        let (_dir, group) = group(&[("/h/a", false), ("/h/b", false), ("/h/c", false)]);
        let report = Report { groups: vec![group], ..Report::default() };
        assert_eq!(without(&report, &HashSet::from(["/h/b"])).groups[0].copies.len(), 2);
        assert!(without(&report, &HashSet::from(["/h/b", "/h/c"])).groups.is_empty());
    }
}
