//! Which snapshots are ticked, and the words for them and their removal.

use std::collections::BTreeSet;

use ballast_core::snapshots::{self, Removed, Snapshot, Space, Step, Survey, Tool, Unread};
use ballast_core::sync::CancelFlag;
use ballast_core::text::plain;
use ballast_core::{Result, dates, format, platform};

use super::text::{self, plural};

/// Windows answers slowly, and is asked again around a removal.
pub const LOOKING: &str = if cfg!(windows) {
    "Asking Windows. That can take a quarter of a minute."
} else {
    "Asking the tools that make them…"
};

pub const NOTE: &str = "Files as they once were. They keep what you deleted since.";
pub const ONE_OLDER: &str = "Tick the Oldest";
pub const ONE_OLDER_HINT: &str = "Each click ticks one more, oldest first";
pub const NONE: &str = "There are no snapshots";
pub const NONE_NOTE: &str =
    "Ballast looks for those of Snapper, Timeshift, ZFS and Btrfs, and for Windows' restore points and shadow copies.";
pub const SHOW_ALL: &str = if cfg!(windows) {
    "In a Command Prompt opened as administrator, this shows all of them:"
} else {
    "As an administrator, this shows all of them:"
};
pub const BY_HAND: &str = if cfg!(windows) {
    "Only an administrator may remove these, in a Command Prompt opened as one:"
} else {
    "Only an administrator may remove these. In a terminal, it asks before it does:"
};
/// While they're removed.
pub const REMOVING: &str = "Removing snapshots";

pub fn headline(count: usize) -> String {
    if count == 0 { "Snapshots".into() } else { plural(count, "snapshot") }
}

/// By id. One half of a pair never goes without the other.
#[derive(Default)]
pub struct Ticked(BTreeSet<String>);

impl Ticked {
    pub fn has(&self, snapshot: &Snapshot) -> bool {
        self.0.contains(&snapshot.id)
    }

    pub fn turn(&mut self, snapshot: &Snapshot, on: bool) {
        for id in [Some(&snapshot.id), snapshot.pair.as_ref()].into_iter().flatten() {
            if on {
                self.0.insert(id.clone());
            } else {
                self.0.remove(id);
            }
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The oldest that may go, one step more than what's ticked now.
    pub fn one_older(&mut self, survey: &Survey) {
        let count = self.steps(survey).map_or(0, |s| s.len());
        let oldest = snapshots::oldest(survey, count + 1);
        self.0 = oldest.into_iter().flat_map(|s| s.snapshots).map(|s| s.id).collect();
    }

    /// What would go, oldest first. An error says what has to stay.
    pub fn steps(&self, survey: &Survey) -> Result<Vec<Step>> {
        snapshots::plan(survey, &self.0.iter().cloned().collect::<Vec<_>>())
    }
}

pub fn count(steps: &[Step]) -> usize {
    steps.iter().map(|s| s.snapshots.len()).sum()
}

/// What removing them gives back by itself, where all of them say.
pub fn bytes(steps: &[Step]) -> Option<i64> {
    steps.iter().flat_map(|s| &s.snapshots).map(|s| s.bytes).sum()
}

/// What's ticked.
pub fn summary(steps: &[Step]) -> String {
    match (count(steps), bytes(steps)) {
        (0, _) => "Nothing ticked".into(),
        (count, Some(bytes)) => format!("{}, {}", plural(count, "snapshot"), format::bytes(bytes)),
        (count, None) => plural(count, "snapshot"),
    }
}

/// What's asked, what it means, and what the button that says yes is called.
pub fn question(steps: &[Step]) -> (String, Vec<String>, String) {
    let texts = [
        "Each goes through the tool that made it, never to the Trash, and isn't in Ballast's History.",
        "Files only a snapshot still has are gone for good.",
    ];
    (format!("Remove {}?", plural(count(steps), "snapshot")), texts.map(str::to_owned).into(), "Remove".into())
}

/// What to type, the same as the command takes.
pub fn word(steps: &[Step]) -> String {
    let all: Vec<&Snapshot> = steps.iter().flat_map(|s| &s.snapshots).collect();
    match all[..] {
        // A name that can't be shown as it is can't be typed either.
        [one] if plain(&one.id) == one.id => one.id.clone(),
        _ => format!("remove {}", all.len()),
    }
}

/// Every one that goes, and what may go with it, for the question.
pub fn listed(steps: &[Step]) -> Vec<[String; 2]> {
    let lines = |s: &Snapshot| {
        let along = s
            .along
            .iter()
            .map(|drive| [format!("{} · the copy made with {}", plain(drive), plain(&s.id)), "may go too".into()]);
        [[format!("{} · {}", plain(&s.id), title(s)), taken(s)]].into_iter().chain(along).collect::<Vec<_>>()
    };
    steps.iter().flat_map(|s| &s.snapshots).flat_map(lines).collect()
}

/// The line that does the same as an administrator.
pub fn by_hand(program: &str, steps: &[Step]) -> String {
    let ids = steps.iter().flat_map(|s| &s.snapshots).map(|s| s.id.as_str());
    let arguments: Vec<&str> = ["snapshots", "remove"].into_iter().chain(ids).collect();
    plain(&text::as_administrator(program, &arguments))
}

fn taken(snapshot: &Snapshot) -> String {
    snapshot.taken.map_or("no date".into(), dates::day)
}

/// What it's a copy of, and what whoever made it wrote down.
pub fn title(snapshot: &Snapshot) -> String {
    let (place, note) = (plain(&snapshot.place), plain(&snapshot.note));
    if note.is_empty() { place } else { format!("{place}: {note}") }
}

/// When it was made, and by what.
pub fn made(snapshot: &Snapshot) -> String {
    format!("{} · {}", taken(snapshot), snapshot.tool.title())
}

pub fn facts(snapshot: &Snapshot) -> String {
    format!("{} · {}", made(snapshot), plain(&snapshot.id))
}

/// Why it can't be ticked.
pub fn stays(snapshot: &Snapshot) -> Option<String> {
    snapshot.kept.as_ref().map(|why| format!("Stays. {}", plain(why)))
}

pub fn place(space: &Space) -> String {
    format!("All snapshots of {}", plain(&space.place))
}

/// What all snapshots of a place take, and what that figure means.
pub fn space(space: &Space) -> (String, Vec<String>) {
    let bytes = space.bytes.map_or("—".into(), format::bytes);
    let least = space.at_least && space.bytes.is_some();
    let mut notes: Vec<String> =
        space.limit.map(|l| format!("They may take up to {}", format::bytes(l))).into_iter().collect();
    notes.extend(space.note.clone());
    (if least { format!("at least {bytes}") } else { bytes }, notes)
}

pub fn unread(unread: &Unread) -> String {
    let title = if unread.tool == Tool::Unknown { "Others" } else { unread.tool.title() };
    format!("{title}: {}", plain(&unread.why))
}

/// Between two steps `stop` ends it; a tool is never cut off halfway.
pub fn remove(steps: &[Step], stop: &CancelFlag, progress: impl Fn(String, f32)) -> Result<Removed> {
    platform::check_account()?;
    let count = steps.len();
    progress(LOOKING.into(), 0.);
    let step = |index: usize, step: &Step| {
        progress(format!("{} of {count}: {}", index + 1, plain(&step.name())), index as f32 / count as f32);
    };
    Ok(snapshots::remove(steps, step, || stop.is_set())?.noted())
}

/// How it went. The error is for what should have gone and didn't.
pub fn outcome(removed: &Removed) -> std::result::Result<String, String> {
    let mut lines = vec![removed.message()];
    if !removed.left.is_empty() {
        lines.push(format!("Still there: {}.", plain(&removed.left.join(", "))));
    }
    match &removed.problem {
        None => Ok(lines.join(" ")),
        Some(problem) => {
            lines.push(plain(problem));
            Err(lines.join(" "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn survey() -> Survey {
        let of = |id: &str, pair: Option<&str>| {
            let mut made = Snapshot::example(id, "/");
            (made.pair, made.bytes) = (pair.map(str::to_owned), Some(10));
            made
        };
        let mut newest = of("4", None);
        newest.kept = Some("The newest one.".into());
        Survey { snapshots: vec![of("1", None), of("2", Some("3")), of("3", Some("2")), newest], ..Survey::default() }
    }

    #[test]
    fn half_of_a_pair_takes_the_other_along() {
        let (survey, mut ticked) = (survey(), Ticked::default());
        ticked.turn(&survey.snapshots[2], true);
        assert!(ticked.has(&survey.snapshots[1]));
        let steps = ticked.steps(&survey).unwrap();
        assert_eq!((steps.len(), count(&steps), bytes(&steps)), (1, 2, Some(20)));
        assert_eq!((word(&steps), listed(&steps).len()), ("remove 2".into(), 2));
        assert_eq!(
            (question(&steps).0, summary(&steps)),
            ("Remove 2 snapshots?".into(), "2 snapshots, 20 bytes".into())
        );
        assert_eq!(
            (headline(0), headline(1), summary(&[])),
            ("Snapshots".into(), "1 snapshot".into(), "Nothing ticked".into())
        );
        assert_eq!(
            (stays(&survey.snapshots[0]), stays(&survey.snapshots[3])),
            (None, Some("Stays. The newest one.".into()))
        );
        ticked.turn(&survey.snapshots[1], false);
        assert!(ticked.steps(&survey).unwrap().is_empty());
        ticked.turn(&survey.snapshots[3], true);
        assert!(ticked.steps(&survey).is_err(), "it has to stay");
    }

    #[test]
    fn one_older_goes_up_a_step_at_a_time_and_spares_what_stays() {
        let (survey, mut ticked) = (survey(), Ticked::default());
        let mut counts = Vec::new();
        for _ in 0..3 {
            ticked.one_older(&survey);
            counts.push(count(&ticked.steps(&survey).unwrap()));
        }
        assert_eq!(counts, [1, 3, 3]);
    }

    #[test]
    fn one_goes_by_its_name_unless_nobody_can_type_that() {
        let step = |id: &str| [Step { tool: Tool::Unknown, snapshots: vec![Snapshot::example(id, "/")] }];
        assert_eq!(word(&step("snapper:root:12")), "snapper:root:12");
        assert_eq!(word(&step("a\u{202E}b")), "remove 1");
        assert!(by_hand("ballast", &step("snapper:root:12")).ends_with("ballast snapshots remove snapper:root:12"));
    }

    #[test]
    fn what_may_go_along_is_in_the_list() {
        let mut point = Snapshot::example("restore-point:42", "C:");
        point.along = vec!["D:".into()];
        let steps = [Step { tool: Tool::SystemRestore, snapshots: vec![point] }];
        assert_eq!(listed(&steps)[1], ["D: · the copy made with restore-point:42", "may go too"].map(str::to_owned));
        assert_eq!((count(&steps), word(&steps)), (1, "restore-point:42".into()));
    }

    fn removed(gone: &[&str], left: &[&str], problem: Option<&str>) -> Removed {
        let owned = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
        Removed { gone: owned(gone), left: owned(left), problem: problem.map(str::to_owned), freed: 3_000_000_000 }
    }

    #[test]
    fn what_is_left_is_named_and_a_stop_is_no_failure() {
        assert_eq!(outcome(&removed(&["a"], &[], None)).unwrap(), "Removed 1 snapshot. 3 GB came back so far.");
        assert!(outcome(&removed(&["a"], &["b"], None)).unwrap().ends_with("Still there: b."));
        assert!(outcome(&removed(&[], &["b"], Some("In use."))).unwrap_err().ends_with("Still there: b. In use."));
    }

    #[test]
    fn a_figure_says_what_it_is() {
        let of = |bytes, at_least, limit| Space {
            place: "/".into(),
            bytes,
            at_least,
            limit,
            note: Some("Without quotas nobody counts.".into()),
            on_startup_disk: true,
        };
        assert_eq!(space(&of(Some(2_000_000_000), true, None)).0, "at least 2 GB");
        assert_eq!(space(&of(None, true, None)).0, "—");
        assert_eq!(space(&of(Some(0), false, Some(5_000_000_000))).1.len(), 2);
    }
}
