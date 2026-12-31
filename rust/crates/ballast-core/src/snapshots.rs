//! Snapshots: copies of files as they once were, which hold on to space
//! until they're removed. Time Machine's on macOS (`thin`), Snapper's,
//! Timeshift's and ZFS's on Linux, restore points and shadow copies on
//! Windows (`survey`).
//!
//! For a page or a command, in this order:
//!
//! 1. [`survey`] lists them, what they take where that's known, and what
//!    couldn't be read, with the exact command an administrator would run. It
//!    runs each tool once and changes nothing. Call it off the main
//!    thread: under a second on Linux, but 13 were measured on Windows.
//! 2. [`plan`] (or [`oldest`]) turns chosen ids into [`Step`]s, oldest first.
//!    A pre/post pair is one step, and choosing half of it chooses both. It
//!    fails for anything that has to stay; [`Snapshot::kept`] says why.
//! 3. Show every step. A removed snapshot is gone for good, so a person types
//!    the answer. An AI agent never gets this far.
//! 4. [`remove`] looks again, refuses when what was shown no longer holds, and
//!    goes one step at a time, each through the tool that made the snapshot.
//!    `stop` is looked at between steps: a tool is never cut off halfway.
//!
//! What always stays: the newest of each tool and place, what's marked
//! important, mounted, started from or next to be, copies somebody can write
//! to, and everything no known tool made. Nothing here asks for more rights.

mod linux;
#[cfg(test)]
mod tests;
mod time_machine;
mod windows;

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::Serialize;

use crate::command::{self, CommandError, Run, environment};
use crate::platform::mountinfo::mount_of;
use crate::sync::unix_now;
use crate::system::{System, plural};
use crate::text::natural;
use crate::{Error, Result, dates, format, paths, platform, readings, status};

pub use time_machine::{Thinned, supported, thin};

/// How long a tool may take to remove one step. A Timeshift copy without
/// Btrfs is hundreds of thousands of files.
const PATIENCE: Duration = Duration::from_secs(4 * 3600);
/// Something that began this recently may still be going on.
const RECENT: i64 = 86_400;

/// Who made a snapshot, and so who removes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Snapper,
    Timeshift,
    ZfsAutoSnapshot,
    /// Windows' restore points.
    SystemRestore,
    /// Shadow copies made with `vssadmin` or for "Previous Versions".
    ShadowCopies,
    /// Nobody Ballast knows. Only ever shown.
    Unknown,
}

impl Tool {
    const ALL: [Self; 6] =
        [Self::Snapper, Self::Timeshift, Self::ZfsAutoSnapshot, Self::SystemRestore, Self::ShadowCopies, Self::Unknown];

    pub fn title(self) -> &'static str {
        match self {
            Self::Snapper => "Snapper",
            Self::Timeshift => "Timeshift",
            Self::ZfsAutoSnapshot => "zfs-auto-snapshot",
            Self::SystemRestore => "System Restore",
            Self::ShadowCopies => "Volume Shadow Copy",
            Self::Unknown => "Made by something else",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    /// What to choose it by: "snapper:root:12".
    pub id: String,
    pub tool: Tool,
    /// What it's a copy of: a folder, a dataset or a drive.
    pub place: String,
    pub name: String,
    /// Unix seconds; None when the tool doesn't say.
    #[serde(with = "dates::iso_option")]
    pub taken: Option<i64>,
    /// What whoever made it wrote down, and how it came about.
    pub note: String,
    /// What removing it alone gives back; None when nobody knows.
    pub bytes: Option<i64>,
    /// Why it stays. None: a person may remove it.
    pub kept: Option<String>,
    /// The other half of a pre/post pair: one goes with the other.
    pub pair: Option<String>,
    /// Other drives with a copy made together with this one, which may go
    /// with it.
    pub along: Vec<String>,
    #[serde(skip)]
    key: Key,
}

/// How its tool knows a snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    Snapper { config: String, number: u64 },
    Timeshift(String),
    Zfs(String),
    RestorePoint(u32),
    Shadow(String),
    Unknown,
}

impl Snapshot {
    fn new(id: String, tool: Tool, place: &str, name: &str, taken: Option<i64>, key: Key) -> Self {
        let (place, name, note) = (place.to_owned(), name.to_owned(), String::new());
        Self { id, tool, place, name, taken, note, bytes: None, kept: None, pair: None, along: Vec::new(), key }
    }

    /// A made-up one, for the tests of a page. `remove` looks for the real
    /// ones first, so it never gets anywhere with this.
    pub fn example(id: &str, place: &str) -> Self {
        Self::new(id.to_owned(), Tool::Unknown, place, id, None, Key::Unknown)
    }

    fn keep(&mut self, why: impl Into<String>) {
        self.kept.get_or_insert_with(|| why.into());
    }

    pub fn can_remove(&self) -> bool {
        self.kept.is_none()
    }

    /// Whether it's the one somebody was shown: Snapper gives numbers out
    /// again. What it takes may have changed since.
    fn is_same(&self, shown: &Self) -> bool {
        Self { bytes: None, ..self.clone() } == Self { bytes: None, ..shown.clone() }
    }
}

/// What all snapshots of one place take together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Space {
    pub place: String,
    /// None when the system doesn't keep count.
    pub bytes: Option<i64>,
    /// More than that may come back: what only snapshots share isn't in it.
    pub at_least: bool,
    /// The most they may take, when there's a limit.
    pub limit: Option<i64>,
    /// Why there's no figure, or what the figure means.
    pub note: Option<String>,
    /// Part of what `scan::used_space` counts.
    #[serde(skip)]
    pub on_startup_disk: bool,
}

/// What couldn't be looked at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unread {
    pub tool: Tool,
    pub why: String,
    /// What shows it, typed as an administrator.
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Survey {
    /// Oldest first.
    pub snapshots: Vec<Snapshot>,
    pub space: Vec<Space>,
    pub unread: Vec<Unread>,
}

/// What goes in one piece.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub tool: Tool,
    /// One, or a pre/post pair.
    pub snapshots: Vec<Snapshot>,
}

impl Step {
    pub fn name(&self) -> String {
        let ids: Vec<&str> = self.snapshots.iter().map(|s| s.id.as_str()).collect();
        ids.join(" and ")
    }
}

/// How a removal went.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Removed {
    /// Ids that are gone: the tools were asked again afterwards.
    pub gone: Vec<String>,
    /// Ids that were to go and are still there.
    pub left: Vec<String>,
    /// What went wrong; None when all went, or when it was told to stop.
    pub problem: Option<String>,
    /// What came back so far, where that could be measured.
    pub freed: i64,
}

impl Removed {
    pub fn message(&self) -> String {
        let removed = format!("Removed {}.", plural(self.gone.len(), "snapshot"));
        if self.gone.is_empty() {
            "No snapshot was removed.".into()
        } else if self.freed < 1 << 20 {
            format!("{removed} The system gives the space back over the next minutes.")
        } else {
            format!("{removed} {} came back so far.", format::bytes(self.freed))
        }
    }

    /// Notes on Windows what came back in the history of free space.
    /// Elsewhere space comes back later, or by itself, and with sudo it would
    /// be the administrator's history.
    pub fn noted(self) -> Self {
        match status::capacity().filter(|_| cfg!(windows) && self.freed > 0) {
            Some(capacity) => self.noted_by(|freed| readings::record(capacity.free, Some(freed))),
            None => self,
        }
    }

    /// They're gone whether or not that can be written down.
    fn noted_by(mut self, record: impl FnOnce(i64) -> Result<()>) -> Self {
        if let Err(error) = record(self.freed) {
            self.problem.get_or_insert_with(|| format!("Only the history of free space couldn't be written: {error}"));
        }
        self
    }
}

/// Every snapshot on this computer. Changes nothing.
pub fn survey() -> Survey {
    if System::CURRENT == System::Mac { Survey::default() } else { Host::current().survey(&Tool::ALL) }
}

/// The chosen ones with their other halves, oldest first. Fails when one of
/// them has to stay or isn't there.
pub fn plan(survey: &Survey, ids: &[String]) -> Result<Vec<Step>> {
    let find = |id: &str| survey.snapshots.iter().find(|s| s.id == id);
    let mut chosen: BTreeSet<String> = BTreeSet::new();
    for id in ids {
        let snapshot = find(id).ok_or_else(|| {
            Error::other(format!("There's no snapshot {id}. `ballast snapshots` lists what there is, with its ids."))
        })?;
        if let Some(why) = &snapshot.kept {
            return Err(Error::other(format!("{id} stays. {why}")));
        }
        chosen.insert(id.clone());
        chosen.extend(snapshot.pair.clone());
    }
    let mut steps: Vec<Step> = Vec::new();
    // The survey is oldest first, so the steps are too.
    for snapshot in survey.snapshots.iter().filter(|s| chosen.contains(&s.id)) {
        let other = steps.iter_mut().find(|s| s.snapshots.iter().any(|o| snapshot.pair.as_ref() == Some(&o.id)));
        match other {
            Some(step) => step.snapshots.push(snapshot.clone()),
            None => steps.push(Step { tool: snapshot.tool, snapshots: vec![snapshot.clone()] }),
        }
    }
    Ok(steps)
}

/// The oldest `count` steps of everything that may go. A pair counts once.
pub fn oldest(survey: &Survey, count: usize) -> Vec<Step> {
    let ids: Vec<String> = survey.snapshots.iter().filter(|s| s.can_remove()).map(|s| s.id.clone()).collect();
    let mut steps = plan(survey, &ids).unwrap_or_default();
    steps.truncate(count);
    steps
}

/// Whether these only go for an administrator. Snapper can let others in;
/// it says so itself when it doesn't.
pub fn need_administrator(steps: &[Step]) -> bool {
    !platform::is_administrator() && steps.iter().any(|s| s.tool != Tool::Snapper)
}

/// Removes what a person was shown and typed the answer for. `progress` gets
/// each step before it starts, with its number from 0. `stop` ends it before
/// the next one. An error means nothing was removed.
pub fn remove(steps: &[Step], progress: impl FnMut(usize, &Step), stop: impl Fn() -> bool) -> Result<Removed> {
    if System::CURRENT == System::Mac {
        return Err(Error::other("On macOS, `ballast thin-snapshots` removes Time Machine's local snapshots."));
    }
    Host::current().remove(steps, progress, stop)
}

/// The computer as this module sees it: tests make up their own.
struct Host {
    system: System,
    is_administrator: bool,
    /// Tools are looked up on its PATH, which only has the system's folders.
    environment: BTreeMap<String, String>,
    /// Before /proc, /sys and /etc; empty for the real ones.
    root: String,
    home: String,
    now: i64,
}

impl Host {
    fn current() -> Self {
        Self {
            system: System::CURRENT,
            is_administrator: platform::is_administrator(),
            environment: environment::diagnostics(),
            root: String::new(),
            home: paths::canonical(paths::home()),
            now: unix_now(),
        }
    }

    fn has(&self, tool: &str) -> bool {
        environment::locate(tool, self.environment.get("PATH").map_or("", String::as_str)).is_some()
    }

    fn run(&self, tool: &str, arguments: &[&str], timeout: Duration) -> Result<command::Output, CommandError> {
        Run::new(tool, arguments.iter().copied()).environment(self.environment.clone()).timeout(timeout).output()
    }

    /// `tools` alone: what's about to go is looked at without the rest.
    fn survey(&self, tools: &[Tool]) -> Survey {
        let mut survey = match self.system {
            System::Mac => Survey::default(),
            System::Linux => self.linux(tools),
            System::Windows => self.windows(),
        };
        judge(&mut survey.snapshots);
        survey
    }

    fn remove(
        &self,
        steps: &[Step],
        mut progress: impl FnMut(usize, &Step),
        stop: impl Fn() -> bool,
    ) -> Result<Removed> {
        let ids: Vec<String> = steps.iter().flat_map(|s| &s.snapshots).map(|s| s.id.clone()).collect();
        let tools: Vec<Tool> = steps.iter().map(|s| s.tool).collect::<BTreeSet<_>>().into_iter().collect();
        // The answer can have taken a while. What was read then may be gone,
        // mounted or marked by now.
        let shown = steps;
        let steps = plan(&self.survey(&tools), &ids)?;
        let all = || steps.iter().flat_map(|s| &s.snapshots);
        let was_shown = |s: &Snapshot| shown.iter().flat_map(|s| &s.snapshots).any(|o| s.is_same(o));
        if all().count() != ids.len() || !all().all(was_shown) {
            return Err(Error::other("The snapshots changed in the meantime. Nothing was removed; look again."));
        }
        let folders = self.folders(&steps);
        let free = || folders.iter().filter_map(|f| platform::capacity(f)).map(|c| c.free).sum::<i64>();
        let before = free();
        let (mut problems, mut done) = (Vec::new(), BTreeSet::new());
        for (index, step) in steps.iter().enumerate() {
            if stop() {
                break;
            }
            progress(index, step);
            if let Err(error) = self.remove_step(step) {
                problems.push(error.to_string());
                break;
            }
            done.extend(step.snapshots.iter().map(|s| s.id.as_str()));
        }
        // Timeshift and Snapper can leave one there and still say all's well.
        let after = self.survey(&tools);
        let is_there = |s: &Snapshot| after.snapshots.iter().any(|o| o.id == s.id);
        // The newest of a place always stays, so a place that was read is there.
        let was_read = |s: &Snapshot| after.snapshots.iter().any(|o| (o.tool, &o.place) == (s.tool, &s.place));
        let unread = |s: &Snapshot| after.unread.iter().find(|u| u.tool == s.tool && !was_read(s));
        let is_done = |s: &Snapshot| done.contains(s.id.as_str());
        let (left, gone): (Vec<&Snapshot>, Vec<&Snapshot>) =
            all().partition(|s| is_there(s) || (unread(s).is_some() && !is_done(s)));
        let ids = |list: Vec<&Snapshot>| list.into_iter().map(|s| s.id.clone()).collect::<Vec<_>>();
        let stayed: Vec<&Snapshot> = left.iter().copied().filter(|s| is_done(s)).collect();
        if !stayed.is_empty() {
            problems.push(format!("The tool reported no problem, but still there: {}.", ids(stayed).join(", ")));
        }
        if let Some(unread) = gone.iter().find_map(|s| unread(s)) {
            let (tool, why) = (unread.tool.title(), &unread.why);
            problems.push(format!("Whether they're all really gone couldn't be checked. {tool}: {why}"));
        }
        let (gone, left, problem) = (ids(gone), ids(left), (!problems.is_empty()).then(|| problems.join(" ")));
        Ok(Removed { gone, left, problem, freed: (free() - before).max(0) })
    }

    /// Where the space these take comes back, one folder for each disk: the
    /// parts of a Btrfs share theirs.
    fn folders(&self, steps: &[Step]) -> Vec<String> {
        let places = steps.iter().flat_map(|s| &s.snapshots).filter_map(|s| match s.tool {
            Tool::Snapper => Some(s.place.clone()),
            Tool::SystemRestore | Tool::ShadowCopies => Some(format!("{}/", s.place)),
            _ => None,
        });
        let mounts = self.mounts();
        let disk = |folder: &String| mount_of(folder, &mounts).map_or_else(|| folder.clone(), |m| m.source.clone());
        places.map(|folder| (disk(&folder), folder)).collect::<BTreeMap<_, _>>().into_values().collect()
    }

    fn remove_step(&self, step: &Step) -> Result<()> {
        // It may have been mounted while the ones before it went.
        if self.system == System::Linux {
            let mounts = self.mounts();
            if step.snapshots.iter().any(|s| self.is_in_use(s, &mounts)) {
                return Err(Error::other(format!("{} was mounted in the meantime, so it stays.", step.name())));
            }
        }
        let numbers: Vec<String>;
        let (tool, arguments): (&str, Vec<&str>) = match &step.snapshots[0].key {
            Key::Snapper { config, .. } => {
                let number = |s: &Snapshot| match s.key {
                    Key::Snapper { number, .. } => number.to_string(),
                    _ => unreachable!("a pair is of one tool"),
                };
                numbers = step.snapshots.iter().map(number).collect();
                let mut arguments = vec!["-c", config.as_str(), "delete"];
                if self.needs_no_dbus() {
                    arguments.insert(0, "--no-dbus");
                }
                arguments.extend(numbers.iter().map(String::as_str));
                ("snapper", arguments)
            }
            Key::Timeshift(name) => ("timeshift", vec!["--delete", "--scripted", "--snapshot", name]),
            Key::Zfs(name) => ("zfs", vec!["destroy", name]),
            Key::RestorePoint(number) => return windows::remove_restore_point(*number),
            Key::Shadow(id) => {
                numbers = vec![format!("/Shadow={id}")];
                ("vssadmin", vec!["delete", "shadows", &numbers[0], "/Quiet"])
            }
            Key::Unknown => return Err(Error::other("Nobody knows how to remove this snapshot.")),
        };
        let run = || self.run(tool, &arguments, PATIENCE).map_err(|e| Error::other(e.to_string()));
        let mut output = run()?;
        if step.tool == Tool::Timeshift {
            // With quota groups on, newer kernels tidy up faster than it
            // does. It takes that for a failure and leaves an empty folder,
            // which goes when it's asked again.
            if linux::timeshift_problem(&output.text()).is_some_and(|p| p.contains("qgroup")) {
                output = run()?;
            }
            // It says all went well whatever happened.
            if let Some(problem) = linux::timeshift_problem(&output.text()) {
                return Err(Error::other(format!("timeshift couldn't remove {}: {problem}", step.name())));
            }
        }
        if output.succeeded() {
            return Ok(());
        }
        Err(Error::other(format!("{tool} couldn't remove {}: {}", step.name(), reason(&output))))
    }
}

/// What a tool says went wrong, on one line.
fn reason(output: &command::Output) -> String {
    let tail = output.tail();
    let lines: Vec<&str> = tail.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() { format!("it ended with {}.", output.status) } else { lines.join(" ") }
}

/// What stays whatever its tool says, and the order: oldest first.
fn judge(snapshots: &mut [Snapshot]) {
    // The same moment is told apart by number: 9 before 10.
    snapshots.sort_by(|a, b| (a.taken, &a.place).cmp(&(b.taken, &b.place)).then_with(|| natural(&a.name, &b.name)));
    for snapshot in snapshots.iter_mut() {
        if snapshot.tool == Tool::Unknown {
            snapshot.keep("No tool Ballast knows made it, so it's only shown.");
        } else if snapshot.taken.is_none() {
            snapshot.keep("Nobody can tell when it was made.");
        }
    }
    // The newest one that's nothing but a copy: the system's own state
    // wouldn't do for going back.
    let mut covered: Vec<(Tool, String)> = Vec::new();
    for snapshot in snapshots.iter_mut().rev().filter(|s| s.can_remove()) {
        let place = (snapshot.tool, snapshot.place.clone());
        if !covered.contains(&place) {
            covered.push(place);
            snapshot.keep("It's the newest one to go back to.");
        }
    }
    let kept: Vec<String> = snapshots.iter().filter(|s| !s.can_remove()).map(|s| s.id.clone()).collect();
    for snapshot in snapshots.iter_mut() {
        if let Some(other) = snapshot.pair.clone().filter(|p| kept.contains(p)) {
            snapshot.keep(format!("It's half of a pair with {other}, which stays."));
        }
    }
}

/// Local time as Unix seconds.
fn from_local(seconds: i64) -> i64 {
    seconds - dates::local_offset(seconds - dates::local_offset(seconds))
}

/// Largest first, unknown last.
fn sort_space(space: &mut [Space]) {
    space.sort_by_key(|s| Reverse(s.bytes));
}
