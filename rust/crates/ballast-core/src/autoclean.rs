//! Rules that clean build folders of projects nobody has touched for a
//! while. They run with nobody watching, so every doubt means "leave it".

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::artifacts::{Artifact, ArtifactKind};
use crate::catalog::CleanAction;
use crate::cleaner::{Cleaner, PlanItem, has_changed_since};
use crate::error::FullScanReason;
use crate::history::{Origin, TrashLog};
use crate::locks::FileLock;
use crate::paths::{self, join};
use crate::preferences::Preferences;
use crate::reader::Reader;
use crate::reclaim::Reclaim;
use crate::safety::{Level, Safety};
use crate::scan::{self, IndexTarget, Job, ScanStatus};
use crate::sync::unix_now;
use crate::volumes::MountTable;
use crate::walker::{WalkOptions, WalkProgress, walk};
use crate::{Error, Result, dates, platform, readings, status, storage, trash};

/// How long a project can be asked to have been left alone, in days.
pub const DAY_CHOICES: [i64; 6] = [1, 3, 7, 14, 30, 90];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub kind: ArtifactKind,
    #[serde(default)]
    pub enabled: bool,
    /// Clean once the project hasn't changed for this many days.
    #[serde(default = "week")]
    pub days: i64,
    /// Delete outright instead of moving to the Trash, which keeps a rule's
    /// mistakes recoverable.
    #[serde(default)]
    pub permanent: bool,
    #[serde(flatten)]
    other: Map<String, Value>,
}

fn week() -> i64 {
    7
}

impl Rule {
    pub fn new(kind: ArtifactKind) -> Self {
        Self { kind, enabled: false, days: week(), permanent: false, other: Map::new() }
    }
}

/// autoclean.json, shared with the app.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Run every day, even when no app is open.
    pub background: bool,
    /// One for every kind there is.
    pub rules: Vec<Rule>,
    /// Rules for kinds this version doesn't know, kept as they are.
    unknown: Vec<Value>,
    other: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self::from_map(Map::new())
    }
}

impl Settings {
    pub fn path() -> String {
        join(&paths::settings_dir(), "autoclean.json")
    }

    /// The saved rules; all off when there are none yet. A file that can't
    /// be read is an error, so nothing is saved over it.
    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &str) -> Result<Self> {
        match std::fs::read(paths::native(path)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Self::from_map)
                .map_err(|e| Error::other(format!("The auto-clean rules can't be read ({path}): {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// A rule that can't be read counts as off; the others stay. Of two for
    /// one kind, the first wins.
    fn from_map(mut map: Map<String, Value>) -> Self {
        let background = map.remove("background").and_then(|b| b.as_bool()).unwrap_or(false);
        let saved = match map.remove("rules") {
            Some(Value::Array(rules)) => rules,
            _ => Vec::new(),
        };
        let (mut rules, mut unknown): (Vec<Rule>, _) = (Vec::new(), Vec::new());
        for value in saved {
            let is_known = value["kind"].as_str().is_some_and(|k| ArtifactKind::from_key(k).is_some());
            match serde_json::from_value::<Rule>(value.clone()) {
                Ok(rule) if rules.iter().any(|r| r.kind == rule.kind) => {}
                Ok(rule) => rules.push(rule),
                Err(_) if is_known => {}
                Err(_) => unknown.push(value),
            }
        }
        let known: HashSet<ArtifactKind> = rules.iter().map(|r| r.kind).collect();
        rules.extend(ArtifactKind::ALL.iter().filter(|k| !known.contains(k)).map(|k| Rule::new(*k)));
        Self { background, rules, unknown, other: map }
    }

    fn save_to(&self, path: &str) -> Result<()> {
        let error = |e: serde_json::Error| Error::other(e.to_string());
        let mut map = self.other.clone();
        map.insert("background".into(), self.background.into());
        let mut rules = self.rules.iter().map(serde_json::to_value).collect::<Result<Vec<_>, _>>().map_err(error)?;
        rules.extend(self.unknown.iter().cloned());
        map.insert("rules".into(), rules.into());
        storage::write_if_changed(path, serde_json::to_string_pretty(&map).map_err(error)?.as_bytes())
    }

    /// Changes the saved rules, whatever another process just did to them.
    pub fn change(edit: impl FnOnce(&mut Self)) -> Result<Self> {
        Self::change_in(&Self::path(), edit)
    }

    pub fn change_in(path: &str, edit: impl FnOnce(&mut Self)) -> Result<Self> {
        let _lock = FileLock::acquire(path)?;
        let mut settings = Self::load_from(path)?;
        edit(&mut settings);
        settings.save_to(path)?;
        Ok(settings)
    }

    pub fn any_enabled(&self) -> bool {
        self.rules.iter().any(|r| r.enabled)
    }

    pub fn rule(&self, kind: ArtifactKind) -> &Rule {
        self.rules.iter().find(|r| r.kind == kind).expect("there's a rule for every kind")
    }

    pub fn rule_mut(&mut self, kind: ArtifactKind) -> &mut Rule {
        self.rules.iter_mut().find(|r| r.kind == kind).expect("there's a rule for every kind")
    }
}

/// Build folders the enabled rules would act on, by age alone.
pub fn due<'a>(artifacts: &'a [Artifact], settings: &'a Settings, now: i64) -> Vec<(&'a Artifact, &'a Rule)> {
    let with_rules = artifacts.iter().map(|a| (a, settings.rule(a.kind)));
    with_rules.filter(|(artifact, rule)| rule.enabled && is_stale(artifact.project_newest, rule, now)).collect()
}

/// "Unused" means the project hasn't changed: a node_modules folder is
/// rarely written to, but the project around it is while someone works on
/// it. A project whose last change isn't known is never unused.
pub fn is_stale(project_newest: i64, rule: &Rule, now: i64) -> bool {
    project_newest > 0 && now - project_newest >= rule.days.max(1).saturating_mul(86_400)
}

/// What a rule did, or would do, to one folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Display path.
    pub path: String,
    pub kind: ArtifactKind,
    pub bytes: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Its rule deletes for good. Not in the file.
    #[serde(skip)]
    pub permanent: bool,
}

/// What one run did (or, for a dry run, would do); autoclean-last.json.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    #[serde(with = "dates::since_2001")]
    pub date: i64,
    pub dry_run: bool,
    pub entries: Vec<Entry>,
    /// Due by age but not eligible: protected, inside a tool's own folder,
    /// or belonging to an app that's open. Counted, not listed.
    pub skipped: usize,
    /// Measured change in free space.
    pub freed: i64,
}

impl Run {
    fn new(dry_run: bool) -> Self {
        Self { date: unix_now(), dry_run, entries: Vec::new(), skipped: 0, freed: 0 }
    }

    pub fn cleaned(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.error.is_none())
    }
    pub fn cleaned_bytes(&self) -> i64 {
        self.cleaned().map(|e| e.bytes).sum()
    }

    fn file() -> String {
        join(paths::support_dir(), "autoclean-last.json")
    }

    pub fn last() -> Option<Self> {
        serde_json::from_slice(&std::fs::read(paths::native(&Self::file())).ok()?).ok()
    }

    fn save(&self) -> Result<()> {
        let text = serde_json::to_vec(self).map_err(|e| Error::other(e.to_string()))?;
        storage::write_atomic(&Self::file(), &text)
    }
}

/// Held while anything is being cleaned, so an auto-clean never runs beside
/// another one, the app's or a `clean`.
pub fn run_lock() -> Result<Option<FileLock>> {
    FileLock::try_acquire(&join(paths::support_dir(), "autoclean-run"))
}

/// What a run may do.
#[derive(Debug, Clone, Copy)]
pub enum Allowed<'a> {
    /// Nothing: only say what's due.
    Look,
    /// Whatever the rules say, as a person turned on beforehand.
    Rules,
    /// What a person just said yes to, the way it was shown to them. A folder
    /// that isn't due any more, or whose rule changed since, stays.
    Agreed(&'a Run),
}

impl Allowed<'_> {
    fn covers(self, artifact: &Artifact, rule: &Rule) -> bool {
        match self {
            Self::Look | Self::Rules => true,
            Self::Agreed(shown) => shown
                .cleaned()
                .any(|e| (&e.path, e.kind, e.permanent) == (&artifact.path, artifact.kind, rule.permanent)),
        }
    }
}

/// Brings the index up to date to choose from, then cleans what's due. The
/// index only proposes: every folder and its project are looked at on the
/// disk before it goes. Cancelling stops before the next folder.
pub fn run(allowed: Allowed, preferences: &Preferences, job: &Job) -> Result<Run> {
    let dry_run = matches!(allowed, Allowed::Look);
    let Some(_lock) = run_lock()? else {
        return Err(Error::other("Auto-clean is already running in the background. Try again in a moment."));
    };
    let settings = Settings::load()?;
    if !settings.any_enabled() {
        return Ok(Run::new(dry_run));
    }
    let target = IndexTarget::startup(preferences)?;
    refresh(&target, job)?;
    if job.cancel.is_set() {
        return Err(Error::Cancelled);
    }
    let reader = Reader::of(&target)?;
    let mut due = due(reader.artifacts()?, &settings, unix_now());
    due.retain(|(artifact, rule)| allowed.covers(artifact, rule));
    let cleaning = Cleaning {
        cleaner: Cleaner::current(preferences),
        log: TrashLog::default(),
        dry_run,
        job,
        last_change: Box::new(|project| last_change(project, job)),
    };
    let before = status::capacity().map(|c| c.free);
    let (mut run, touched, problem) = cleaning.clean(&due);
    if !touched.is_empty() {
        // The index catches up later when this fails; the cleanup stands.
        scan::remeasure(&touched, &[], preferences, &Job::default());
        if let (Some(before), Some(after)) = (before, status::capacity().map(|c| c.free)) {
            run.freed = (after - before).max(0);
            readings::record(after, Some(run.freed))?;
        }
    }
    if !dry_run {
        run.save()?;
    }
    problem.map_or(Ok(run), Err)
}

/// Without a change log an update means reading the whole disk. Build
/// folders worth cleaning have been there for days, so an index this old
/// still lists nearly all of them.
const LISTING_AGE: i64 = 7 * 86_400;

/// Makes the index good enough to choose from.
fn refresh(target: &IndexTarget, job: &Job) -> Result<()> {
    // Never queue behind another process writing the index: a full scan can
    // take minutes, and there's another day tomorrow.
    let job = Job { report: job.report, cancel: job.cancel.clone(), wait: false, patience: None, threads: job.threads };
    // Without access, protected folders would be indexed as empty.
    if !platform::has_full_disk_access() {
        return Reader::of(target).map(drop);
    }
    match scan::update(target, &job) {
        Ok(_) => return Ok(()),
        Err(Error::NeedsFullScan(FullScanReason::NotJournaled)) => {
            let scanned = Reader::of(target)?.scanned_at().unwrap_or(0);
            if (0..LISTING_AGE).contains(&(unix_now() - scanned)) {
                return Ok(());
            }
        }
        Err(Error::NeedsFullScan(_)) => {}
        Err(error) => return Err(error),
    }
    scan::full_scan(target, &job).map(drop)
}

/// The newest change in a project, from the disk itself. None when that
/// can't be known: some of it can't be read or is on another disk, or
/// something is dated in the future. Folders excluded in Settings count too.
fn last_change(project: &str, job: &Job) -> Option<i64> {
    if MountTable::read().inside(&paths::canonical(project)).is_some() {
        return None;
    }
    let odd_dates = AtomicBool::new(false);
    let options = WalkOptions {
        threads: job.threads,
        cancelled: &|| job.cancel.is_set(),
        odd_dates: Some(&odd_dates),
        ..WalkOptions::default()
    };
    let (mut newest, mut readable) = (0, true);
    let walked = walk(&paths::on_volume(project), &options, |node| {
        newest = newest.max(node.newest);
        readable &= node.err == 0;
        Ok(())
    });
    (walked.is_ok() && readable && newest > 0 && !odd_dates.into_inner()).then_some(newest)
}

type LastChange<'a> = Box<dyn Fn(&str) -> Option<i64> + 'a>;

/// Each due project looked at once, before anything in it goes: what's
/// removed from a project changes it.
struct Projects<'a> {
    last_change: LastChange<'a>,
    /// Every project with something due.
    all: Vec<&'a str>,
    seen: HashMap<&'a str, Option<i64>>,
}

impl<'a> Projects<'a> {
    fn new(last_change: LastChange<'a>, due: &[(&'a Artifact, &'a Rule)]) -> Self {
        let mut all: Vec<&str> = due.iter().map(|(artifact, _)| artifact.project()).collect();
        all.sort_unstable();
        all.dedup();
        Self { last_change, all, seen: HashMap::new() }
    }

    /// Why a due folder has to stay after all.
    fn objection(&mut self, artifact: &'a Artifact, rule: &Rule) -> Option<&'static str> {
        if ArtifactKind::detect(&artifact.path) != Some(artifact.kind) {
            return Some(NOT_BUILD_OUTPUT);
        }
        let project = artifact.project();
        let is_first = !self.seen.contains_key(project);
        if is_first {
            // The ones around it as well: removing this changes them too.
            for around in self.all.iter().filter(|p| **p == project || paths::is_inside(project, p)) {
                self.seen.entry(around).or_insert_with(|| (self.last_change)(around));
            }
        }
        let Some(newest) = self.seen[project] else { return Some(UNKNOWN) };
        let was_used = || !is_first && has_changed_since(&paths::native(&artifact.path), newest);
        (!is_stale(newest, rule, unix_now()) || was_used()).then_some(IN_USE)
    }
}

const NOT_BUILD_OUTPUT: &str = "No longer looks like build output";
const IN_USE: &str = "Its project changed since the last scan";
const UNKNOWN: &str = "Nobody can tell when its project last changed";

struct Cleaning<'a> {
    cleaner: Cleaner<'a>,
    log: TrashLog,
    dry_run: bool,
    job: &'a Job<'a>,
    /// A project's newest change right now, or None when that isn't known.
    last_change: LastChange<'a>,
}

impl Run {
    fn add(&mut self, artifact: &Artifact, rule: &Rule, error: Option<String>) {
        match error.as_deref() {
            // Not due after all.
            Some(IN_USE) => {}
            Some(UNKNOWN) => self.skipped += 1,
            _ => {
                let Artifact { path, kind, bytes, .. } = artifact;
                let permanent = rule.permanent;
                self.entries.push(Entry { path: path.clone(), kind: *kind, bytes: *bytes, error, permanent });
            }
        }
    }
}

impl<'a> Cleaning<'a> {
    /// What happened, the display paths to measure again, and why it stopped
    /// early if it did.
    fn clean(mut self, due: &'a [(&'a Artifact, &'a Rule)]) -> (Run, Vec<String>, Option<Error>) {
        let mut run = Run::new(self.dry_run);
        let mut eligible = Vec::new();
        let mut projects = Projects::new(self.last_change, due);
        for (artifact, rule) in due {
            if self.job.cancel.is_set() {
                break;
            }
            let safety = self.cleaner.rules.assess(&artifact.path, true);
            if safety.level != Level::Safe {
                run.skipped += 1;
            } else if self.dry_run {
                run.add(artifact, rule, projects.objection(artifact, rule).map(str::to_owned));
            } else {
                eligible.push((*artifact, *rule, safety));
            }
        }
        let by_path: HashMap<&str, (&'a Artifact, &'a Rule)> =
            eligible.iter().map(|(a, r, _)| (a.path.as_str(), (*a, *r))).collect();
        let looked_up = by_path.clone();
        // The verdict is checked again right before too, by the cleaner.
        self.cleaner.check = Some(Box::new(move |item| {
            let (artifact, rule) = looked_up.get(item.path.as_str()).ok_or("No rule covers it.")?;
            projects.objection(artifact, rule).map_or(Ok(()), |reason| Err(reason.to_owned()))
        }));
        self.cleaner.cancel = self.job.cancel.clone();

        let mut touched = Vec::new();
        // What macOS hides in a folder would be measured as gone.
        let full = platform::has_full_disk_access();
        // One record for what can be put back, and one for what can't.
        for permanent in [false, true] {
            let batch = eligible.iter().filter(|(_, rule, _)| rule.permanent == permanent);
            let items: Vec<PlanItem> = batch.map(|(artifact, _, safety)| plan(artifact, safety)).collect();
            if items.is_empty() {
                continue;
            }
            self.cleaner.permanently = permanent;
            let report = |item: &PlanItem| {
                let walk = Some(WalkProgress { path: item.path.clone(), ..WalkProgress::default() });
                (self.job.report)(ScanStatus { title: "Auto-cleaning".into(), walk });
            };
            let (outcomes, problem) = self.cleaner.clean_logged(&items, Origin::Auto, &self.log, |item, outcome| {
                if outcome.is_none() {
                    report(item);
                }
            });
            for outcome in &outcomes {
                let (artifact, rule) = by_path[outcome.item.path.as_str()];
                run.add(artifact, rule, outcome.error.clone());
                let changed = outcome.succeeded() || !outcome.moves.is_empty();
                if changed && (full || outcome.note.is_none()) {
                    touched.push(outcome.item.path.clone());
                }
            }
            if full && outcomes.iter().any(|o| !o.moves.is_empty()) {
                touched.push(trash::home());
            }
            if let Some(problem) = problem {
                return (run, touched, Some(Error::other(problem)));
            }
        }
        (run, touched, None)
    }
}

fn plan(artifact: &Artifact, safety: &Safety) -> PlanItem {
    let action = CleanAction::Remove;
    PlanItem {
        name: paths::name(&artifact.path).to_owned(),
        path: artifact.path.clone(),
        bytes: artifact.bytes,
        reclaim: Reclaim::unmeasured(artifact.bytes, &action),
        action,
        is_directory: true,
        safety: safety.clone(),
        included: true,
    }
}
