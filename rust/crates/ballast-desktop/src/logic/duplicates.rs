//! Which copy of a file stays and which go. Nothing is chosen until a person
//! does; whatever they pick, one copy that lasts is kept.

use std::collections::{HashMap, HashSet};

use ballast_core::duplicates::{Copy, Group, Progress, Report, Stage};
use ballast_core::format;

use super::text::plural;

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

    /// Every copy but the one that stays, wherever that's known.
    pub fn pick_all(&mut self, groups: &[Group]) {
        for (at, group) in groups.iter().enumerate() {
            for copy in &group.copies {
                self.set(at, group, &copy.path, true);
            }
        }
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
    fn a_group_ends_with_its_last_copy() {
        let (_dir, group) = group(&[("/h/a", false), ("/h/b", false), ("/h/c", false)]);
        let report = Report { groups: vec![group], ..Report::default() };
        assert_eq!(without(&report, &HashSet::from(["/h/b"])).groups[0].copies.len(), 2);
        assert!(without(&report, &HashSet::from(["/h/b", "/h/c"])).groups.is_empty());
    }
}
