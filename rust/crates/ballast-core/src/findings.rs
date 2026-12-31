//! What's worth doing now, most pressing first, worked out from what the
//! engine already knows. A new feature adds a finding, not a screen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::apps::{Inventory, Locations, unused};
use crate::catalog::{Catalog, CleanAction, DOCKER_PRUNE, Found};
use crate::format::{bytes, count};
use crate::growth::{self, GrowthStore};
use crate::health::{Report, State};
use crate::platform::{self, Capacity};
use crate::reader::Reader;
use crate::reclaim::Reclaim;
use crate::safety::Level;
use crate::suggestions::{self, Suggestion};
use crate::sync::{unix_now, unix_now_f64};
use crate::system::{System, plural};
use crate::{Result, dates, installers, locks::FileLock, paths, storage, text, trash};

/// What's at risk, what hurts now, space that's ready, then what needs a
/// step from the person first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rank {
    AtRisk,
    Hurting,
    Ready,
    NeedsStep,
}

/// What it's about. The names are fixed: saved dismissals carry them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Drive,
    LowSpace,
    Memory,
    HeavyApp,
    Ready,
    QuitFirst,
    Trash,
    StartTool,
    UnusedApps,
    Installers,
    Growth,
    Security,
    Vulnerabilities,
    Access,
    AdminFolders,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Drive => "drive",
            Self::LowSpace => "low_space",
            Self::Memory => "memory",
            Self::HeavyApp => "heavy_app",
            Self::Ready => "ready",
            Self::QuitFirst => "quit_first",
            Self::Trash => "trash",
            Self::StartTool => "start_tool",
            Self::UnusedApps => "unused_apps",
            Self::Installers => "installers",
            Self::Growth => "growth",
            Self::Security => "security",
            Self::Vulnerabilities => "vulnerabilities",
            Self::Access => "access",
            Self::AdminFolders => "admin_folders",
        }
    }
}

/// Where to go for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Cleaning, with everything ready picked.
    ReviewReady,
    /// Cleaning, where something waits on the person.
    ReviewWaiting,
    EmptyTrash,
    StartApp(String),
    Installers,
    UnusedApps,
    Growth,
    LargestFiles,
    HealthChecks,
    Activity,
    FullDiskAccess,
    RescanLocked,
    AdminScan,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub kind: Kind,
    /// Tells findings of one kind apart: which drive, which app.
    pub subject: String,
    pub rank: Rank,
    pub title: String,
    pub why: String,
    /// None when it isn't about space.
    pub reclaim: Option<Reclaim>,
    /// The verdict on what it would clean, when it would clean something.
    pub level: Option<Level>,
    pub action: Action,
    /// Orders findings of one rank, and says when a dismissed one got
    /// clearly worse. Only ever compared with itself or within its rank.
    pub weight: f64,
}

impl Finding {
    fn new(kind: Kind, rank: Rank, title: String, why: impl Into<String>, action: Action, weight: f64) -> Self {
        let (subject, why) = (String::new(), why.into());
        Self { kind, subject, rank, title, why, reclaim: None, level: None, action, weight }
    }
    fn about(mut self, subject: &str) -> Self {
        self.subject = subject.to_owned();
        self
    }
    fn frees(mut self, reclaim: Reclaim, level: Option<Level>) -> Self {
        (self.reclaim, self.level) = (Some(reclaim), level);
        self
    }

    /// Stable, so "not now" sticks.
    pub fn id(&self) -> String {
        if self.subject.is_empty() { self.kind.key().into() } else { format!("{}:{}", self.kind.key(), self.subject) }
    }

    /// What's at risk can't be waved away.
    pub fn can_dismiss(&self) -> bool {
        self.rank != Rank::AtRisk
    }
}

/// Things of one sort, and their size together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pile {
    pub count: usize,
    pub bytes: i64,
}

/// A folder that grew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grown {
    pub path: String,
    pub name: String,
    pub bytes: i64,
    /// Since when, in Unix seconds.
    pub since: Option<i64>,
}

/// The folder that grew most lately; None without a history.
fn grown() -> Option<Grown> {
    let store = GrowthStore::existing(&paths::growth()).ok()??;
    let root = paths::display(paths::volume_root());
    let report = growth::summary(&store, &root, None, 1, unix_now_f64()).ok()?.report?;
    let row = report.grew.first()?;
    let name = growth::name(&row.path);
    Some(Grown { path: row.path.clone(), name, bytes: row.bytes, since: Some(report.since as i64) })
}

/// What the findings are worked out from. What isn't known stays at its
/// default, which finds nothing.
#[derive(Debug, Clone)]
pub struct Inputs {
    pub system: System,
    pub free: i64,
    pub total: i64,
    /// Settings: warn below this.
    pub low_space: i64,
    pub health: Option<Report>,
    pub vulnerabilities: usize,
    pub load: Heavy,
    /// Caches and build files that are ready.
    pub ready: Reclaim,
    pub ready_count: usize,
    /// The same waiting on an open app, and those apps.
    pub quit_first: Reclaim,
    pub apps_to_quit: Vec<String>,
    pub stopped_tool: Option<StoppedTool>,
    pub trash: i64,
    pub installers: Pile,
    pub unused_apps: Pile,
    pub growth: Option<Grown>,
    pub lost_full_disk_access: bool,
    pub has_full_disk_access: bool,
    pub locked_by_privacy: usize,
    pub locked_by_permissions: usize,
}

impl Inputs {
    pub fn new(system: System) -> Self {
        Self {
            system,
            free: 0,
            total: 0,
            low_space: 0,
            health: None,
            vulnerabilities: 0,
            load: Heavy::default(),
            ready: Reclaim::UNKNOWN,
            ready_count: 0,
            quit_first: Reclaim::UNKNOWN,
            apps_to_quit: Vec::new(),
            stopped_tool: None,
            trash: 0,
            installers: Pile::default(),
            unused_apps: Pile::default(),
            growth: None,
            lost_full_disk_access: false,
            has_full_disk_access: true,
            locked_by_privacy: 0,
            locked_by_permissions: 0,
        }
    }

    pub fn capacity(mut self, capacity: Option<Capacity>, low_space: i64) -> Self {
        if let Some(capacity) = capacity {
            (self.free, self.total) = (capacity.free, capacity.total);
        }
        self.low_space = low_space;
        self
    }

    /// What the index and the suggestions made from it say.
    pub fn disk(mut self, reader: &Reader, list: &[Suggestion], catalog: &Catalog, apps: &Inventory) -> Result<Self> {
        let safe = suggestions::safe(list, catalog);
        self.ready_count = safe.len();
        self.ready = Reclaim::total(safe.iter().map(|s| s.item.reclaim));
        let mut waiting: Vec<&Suggestion> = Vec::new();
        for suggestion in list.iter().filter(|s| s.found.target.category.is_reclaimable()) {
            let safety = &suggestion.item.safety;
            let Some(app) = safety.app.as_ref().filter(|_| safety.level == Level::QuitFirst) else { continue };
            if waiting.iter().any(|w| catalog.covers(&w.item.path, &w.item.action, &suggestion.item.path)) {
                continue;
            }
            waiting.push(suggestion);
            if !self.apps_to_quit.contains(&app.name) {
                self.apps_to_quit.push(app.name.clone());
            }
        }
        self.quit_first = Reclaim::total(waiting.iter().map(|s| s.item.reclaim));
        self.stopped_tool = StoppedTool::find(list.iter().map(|s| &s.found), apps);
        self.trash = reader.size(&trash::home()).unwrap_or(0);
        let overview = reader.overview()?;
        self.locked_by_permissions = overview.locked_by_permissions;
        // Elsewhere there's no such access to give.
        if self.system == System::Mac {
            self.locked_by_privacy = overview.locked_by_privacy;
            self.has_full_disk_access = platform::has_full_disk_access();
        }
        Ok(self)
    }

    /// What people leave behind, and what grew: looked up on the disk, but
    /// measured by the index.
    pub fn left_behind(mut self, reader: &Reader, home: &str, stale_months: i64, apps: &Inventory) -> Self {
        let names: Vec<String> = apps.installed.iter().map(|a| a.name.clone()).collect();
        let found = installers::scan(&installers::folders(home), &names, self.system, Some(reader));
        self.installers = Pile { count: found.len(), bytes: found.iter().map(|i| i.bytes).sum() };
        // Only macOS records when an app was last opened.
        if self.system == System::Mac {
            let mut unused = unused::removable(&Locations::of(home), platform::has_full_disk_access());
            unused.retain(|app| app.is_unused(stale_months, unix_now()));
            unused.iter_mut().for_each(|app| app.measure(Some(reader)));
            let bytes = unused.iter().map(|a| a.bytes + a.data_bytes).sum();
            self.unused_apps = Pile { count: unused.len(), bytes };
        }
        self.growth = grown();
        self
    }
}

/// Smaller than this isn't worth a line.
const WORTH_MENTIONING: i64 = 1_000_000_000;
const READY_WORTH_MENTIONING: i64 = 100_000_000;
/// Growth in one folder worth asking about.
const NOTABLE_GROWTH: i64 = 5_000_000_000;

pub fn all(input: &Inputs) -> Vec<Finding> {
    let mut found = at_risk(input);
    // Low space that offers what's ready has said it already.
    let said = found.iter().any(|f| f.action == Action::ReviewReady);
    found.extend(hurting(input));
    found.extend(ready(input).filter(|_| !said));
    found.extend(needs_step(input));
    found.sort_by(|a, b| {
        a.rank.cmp(&b.rank).then_with(|| b.weight.total_cmp(&a.weight)).then_with(|| a.id().cmp(&b.id()))
    });
    found
}

fn at_risk(input: &Inputs) -> Vec<Finding> {
    use Rank::AtRisk;
    let mut found = Vec::new();
    // "capacity" is the startup disk's space: said below, in one voice.
    let storage = input.health.iter().flat_map(|h| &h.storage);
    for check in storage.filter(|c| c.state == State::Attention && c.id != "capacity") {
        let title = format!("Your drive needs attention: {}", check.title);
        let finding = Finding::new(Kind::Drive, AtRisk, title, &check.detail, Action::HealthChecks, f64::MAX);
        found.push(finding.about(&check.id));
    }
    if input.total > 0 && input.free < input.low_space {
        let certain = input.ready.certain();
        let is_ready = certain >= WORTH_MENTIONING;
        let mut why = format!(
            "That's below the {} you set in Settings. Builds, updates and swap need room.",
            bytes(input.low_space)
        );
        if is_ready {
            why += &format!(" {} can be cleaned right now.", bytes(certain));
        }
        let action = if is_ready { Action::ReviewReady } else { Action::LargestFiles };
        let title = format!("Only {} free", bytes(input.free));
        found.push(Finding::new(Kind::LowSpace, AtRisk, title, why, action, (input.low_space - input.free) as f64));
    }
    found
}

fn hurting(input: &Inputs) -> Vec<Finding> {
    use Rank::Hurting;
    let computer = if input.system == System::Mac { "this Mac" } else { "this computer" };
    let mut found = Vec::new();
    if input.load.memory_is_critical {
        let title = format!("T{} is out of memory", &computer[1..]);
        let why = format!(
            "{} has reported critical memory pressure for more than {MINUTES} minutes, so apps are slow. Quit what you don't need.",
            input.system.name()
        );
        found.push(Finding::new(Kind::Memory, Hurting, title, why, Action::Activity, 2.0));
    }
    for app in &input.load.apps {
        let title = format!("{} is slowing {computer} down", app.name);
        let why = format!("It has {} for more than {MINUTES} minutes.", app.strain.what());
        found.push(Finding::new(Kind::HeavyApp, Hurting, title, why, Action::Activity, 1.0).about(&app.id));
    }
    found
}

fn ready(input: &Inputs) -> impl Iterator<Item = Finding> {
    let ready = input.ready;
    let finding = (ready.most() >= READY_WORTH_MENTIONING).then(|| {
        let title = match ready.at_least {
            Some(certain) if certain >= READY_WORTH_MENTIONING => format!("{} comes back safely", bytes(certain)),
            _ => format!("Up to {} can be cleaned safely", bytes(ready.most())),
        };
        let mut why =
            format!("{} that apps and tools make again.", plural(input.ready_count, "cache and build folder"));
        if ready.at_least.is_some() && !ready.is_exact() {
            why += &format!(" Up to {} if other copies of the same files go too.", bytes(ready.most()));
        }
        let weight = ready.at_least.unwrap_or(ready.most()) as f64;
        Finding::new(Kind::Ready, Rank::Ready, title, why, Action::ReviewReady, weight).frees(ready, Some(Level::Safe))
    });
    finding.into_iter()
}

fn needs_step(input: &Inputs) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut add = |finding: Finding| found.push(finding);
    let step = |kind, title: String, why: String, action, weight: f64| {
        Finding::new(kind, Rank::NeedsStep, title, why, action, weight)
    };
    // Without access every figure is short, so these two lead the rank.
    if input.lost_full_disk_access {
        let title = "macOS turned off Full Disk Access".into();
        let why = "Ballast can't see all your folders until you turn it on again in Privacy & Security.".into();
        add(step(Kind::Access, title, why, Action::FullDiskAccess, f64::MAX).about("lost"));
    } else if input.locked_by_privacy > 0 {
        let (why, action) = if input.has_full_disk_access {
            let why = "They were skipped before you gave Ballast Full Disk Access. Scan them now.";
            (why, Action::RescanLocked)
        } else {
            ("macOS hides them until you give Ballast Full Disk Access.", Action::FullDiskAccess)
        };
        let title = format!("{} couldn't be measured", counted(input.locked_by_privacy, "folder"));
        add(step(Kind::Access, title, why.into(), action, f64::MAX));
    }
    if input.quit_first.most() >= WORTH_MENTIONING && !input.apps_to_quit.is_empty() {
        let names = if input.apps_to_quit.len() > 2 {
            format!("{} apps", input.apps_to_quit.len())
        } else {
            text::list(&input.apps_to_quit)
        };
        let certain = input.quit_first.certain();
        let size = if certain > 0 { bytes(certain) } else { format!("up to {}", bytes(input.quit_first.most())) };
        let title = format!("Quit {names} to clean {size}");
        let why = "Their caches are in use while they're open.".into();
        let finding = step(Kind::QuitFirst, title, why, Action::ReviewWaiting, certain as f64);
        add(finding.frees(input.quit_first, Some(Level::QuitFirst)));
    }
    if input.trash >= WORTH_MENTIONING {
        let title = format!("{} is in the Trash", bytes(input.trash));
        let why = "It still takes up space. Emptying it is permanent.".into();
        let finding = step(Kind::Trash, title, why, Action::EmptyTrash, input.trash as f64);
        add(finding.frees(Reclaim::exactly(input.trash), None));
    }
    if let Some(tool) = input.stopped_tool.as_ref().filter(|t| t.bytes >= WORTH_MENTIONING) {
        let name = &tool.name;
        let title = format!("Start {name} to see what it can free");
        let why = format!("It holds {}, and only {name} can say how much of that is unused.", bytes(tool.bytes));
        let finding = step(Kind::StartTool, title, why, Action::StartApp(name.clone()), 0.0);
        add(finding.about(name).frees(Reclaim::UNKNOWN, None));
    }
    if input.unused_apps.bytes >= WORTH_MENTIONING {
        let pile = input.unused_apps;
        let title = format!("{} you don't open, {}", plural(pile.count, "app"), bytes(pile.bytes));
        let why = "Uninstalling moves an app and its data to the Trash.".into();
        let finding = step(Kind::UnusedApps, title, why, Action::UnusedApps, pile.bytes as f64);
        add(finding.frees(Reclaim::exactly(pile.bytes), Some(Level::Caution)));
    }
    if input.installers.bytes >= WORTH_MENTIONING {
        let pile = input.installers;
        let title = format!("{} left over, {}", plural(pile.count, "installer"), bytes(pile.bytes));
        let why = "Disk images and packages you can download again.".into();
        let finding = step(Kind::Installers, title, why, Action::Installers, pile.bytes as f64);
        add(finding.frees(Reclaim::exactly(pile.bytes), Some(Level::Caution)));
    }
    if let Some(grown) = input.growth.as_ref().filter(|g| g.bytes >= NOTABLE_GROWTH) {
        let since = grown.since.map_or(String::new(), |s| format!(" since {}", dates::day(s)));
        let title = format!("{} grew by {}{since}", grown.name, bytes(grown.bytes));
        // Gives nothing back by itself: after what does.
        let weight = grown.bytes as f64 / 1000.0;
        add(step(Kind::Growth, title, "Check that you expected it.".into(), Action::Growth, weight).about(&grown.path));
    }
    let security = input.health.iter().flat_map(|h| &h.security);
    let security: Vec<_> = security.filter(|c| c.state == State::Attention).collect();
    if let Some(first) = security.first() {
        let (title, why) = if security.len() == 1 {
            let verb = if first.title.ends_with("updates") { "are" } else { "is" };
            (format!("{} {verb} off", first.title), first.detail.clone())
        } else {
            let titles: Vec<&str> = security.iter().map(|c| c.title.as_str()).collect();
            (format!("{} security settings are off", security.len()), format!("{}.", text::list(&titles)))
        };
        add(step(Kind::Security, title, why, Action::HealthChecks, security.len() as f64));
    }
    if input.vulnerabilities > 0 {
        let word = if input.vulnerabilities == 1 { "vulnerability" } else { "vulnerabilities" };
        let title = format!("{} known {word} in your packages", input.vulnerabilities);
        let why = "Each one lists the update that fixes it.".into();
        add(step(Kind::Vulnerabilities, title, why, Action::HealthChecks, input.vulnerabilities as f64));
    }
    if input.locked_by_permissions > 0 {
        let folders = counted(input.locked_by_permissions, "system folder");
        let title = format!("{folders} need an administrator to measure");
        let why = "Ballast asks for your password once and only reads them.".into();
        add(step(Kind::AdminFolders, title, why, Action::AdminScan, -1.0));
    }
    found
}

/// "1,234 folders"
fn counted(number: usize, one: &str) -> String {
    format!("{} {one}{}", count(number as i64), if number == 1 { "" } else { "s" })
}

/// A container app whose storage only it can size, while it isn't running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoppedTool {
    pub name: String,
    pub bytes: i64,
}

impl StoppedTool {
    /// The app to open for each suggestion that has one.
    const OWNERS: [(&str, &str); 2] = [("Docker", "com.docker.docker"), ("OrbStack", "dev.kdrag0n.MacVirt")];

    pub fn find<'a>(list: impl Iterator<Item = &'a Found>, apps: &Inventory) -> Option<Self> {
        let is_stopped = |found: &&Found| {
            let is_prune = matches!(&found.target.action, Some(CleanAction::Command(c)) if c == DOCKER_PRUNE);
            let owner = Self::OWNERS.iter().find(|(name, _)| *name == found.target.name).filter(|_| is_prune);
            owner.is_some_and(|(_, id)| {
                apps.installed.iter().any(|a| a.id == *id) && !apps.running.iter().any(|a| a.id == *id)
            })
        };
        let biggest = list.filter(is_stopped).max_by_key(|f| f.bytes)?;
        Some(Self { name: biggest.target.name.clone(), bytes: biggest.bytes })
    }
}

/// "Not now": hides a finding for 30 days, or until it's clearly worse.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Dismissals {
    entries: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    #[serde(with = "dates::since_2001")]
    date: i64,
    weight: f64,
}

impl Dismissals {
    const LIFETIME: i64 = 30 * 86_400;
    /// Half as much again as when it was dismissed.
    const WORSE: f64 = 1.5;

    fn path() -> String {
        paths::join(paths::support_dir(), "finding-dismissals.json")
    }

    /// Ones that can't be read hide nothing.
    pub fn load() -> Self {
        let saved = std::fs::read(paths::native(&Self::path())).ok();
        saved.and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default()
    }

    /// Adds one to the saved ones.
    pub fn save(finding: &Finding, now: i64) -> Result<()> {
        let path = Self::path();
        let _lock = FileLock::acquire(&path)?;
        let mut all = Self::load();
        all.dismiss(finding, now);
        let text = serde_json::to_vec(&all).map_err(|e| crate::Error::other(e.to_string()))?;
        storage::write_if_changed(&path, &text)
    }

    pub fn dismiss(&mut self, finding: &Finding, now: i64) {
        self.entries.retain(|_, e| now - e.date < Self::LIFETIME);
        self.entries.insert(finding.id(), Entry { date: now, weight: finding.weight });
    }

    pub fn hides(&self, finding: &Finding, now: i64) -> bool {
        let entry = self.entries.get(&finding.id()).filter(|e| now - e.date < Self::LIFETIME);
        entry
            .filter(|_| finding.can_dismiss())
            .is_some_and(|e| e.weight <= 0.0 || finding.weight < e.weight * Self::WORSE)
    }
}

const MINUTES: i64 = 2;

/// How an app wears a computer down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strain {
    Processor,
    Heat,
    /// Much of the memory while there's little left.
    MemoryPressure,
    /// Much of the memory with none short: that hurts nobody.
    Memory,
    ProcessorAndMemory,
}

impl Strain {
    fn what(self) -> &'static str {
        match self {
            Self::Processor => "used a lot of processor time",
            Self::Heat => "been heating it up",
            Self::MemoryPressure | Self::Memory => "used most of the memory",
            Self::ProcessorAndMemory => "used a lot of processor time and memory",
        }
    }
}

/// An app over the line in one sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeavyApp {
    pub id: String,
    pub name: String,
    pub strain: Strain,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Heavy {
    pub apps: Vec<HeavyApp>,
    pub memory_is_critical: bool,
}

/// Tells load that lasts from a spike: an app counts once it has been over
/// the line in every sample for a while.
#[derive(Default)]
pub struct SustainedLoad {
    apps: BTreeMap<String, (Stretch, HeavyApp)>,
    memory: Option<Stretch>,
}

#[derive(Clone, Copy)]
struct Stretch {
    since: i64,
    last: i64,
}

impl Stretch {
    /// A sample or two under the line doesn't start the clock again.
    const GRACE: i64 = 20;

    fn is_going(&self, now: i64) -> bool {
        now - self.last <= Self::GRACE
    }
    fn lasts(&self, now: i64) -> bool {
        now - self.since >= MINUTES * 60
    }
}

impl SustainedLoad {
    /// `heavy` is what's critical in this sample, at `now` in seconds.
    pub fn update(&mut self, heavy: &[HeavyApp], memory_is_critical: bool, now: i64) -> Heavy {
        self.apps.retain(|_, (stretch, _)| stretch.is_going(now));
        self.memory = self.memory.filter(|m| m.is_going(now));
        for app in heavy.iter().filter(|a| a.strain != Strain::Memory) {
            let since = self.apps.get(&app.id).map_or(now, |(stretch, _)| stretch.since);
            self.apps.insert(app.id.clone(), (Stretch { since, last: now }, app.clone()));
        }
        if memory_is_critical {
            self.memory = Some(Stretch { since: self.memory.map_or(now, |m| m.since), last: now });
        }
        let lasting = self.apps.values().filter(|(stretch, _)| stretch.lasts(now));
        Heavy {
            apps: lasting.map(|(_, app)| app.clone()).collect(),
            memory_is_critical: self.memory.is_some_and(|m| m.lasts(now)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{InstalledApp, RunningApp};
    use crate::catalog::{Category, Target};
    use crate::health::Check;

    const GB: i64 = 1_000_000_000;

    /// A healthy computer with room: nothing to say.
    fn quiet() -> Inputs {
        Inputs::new(System::Mac).capacity(Some(Capacity { free: 200 * GB, total: 500 * GB }), 20 * GB)
    }

    fn check(id: &str, state: State, title: &str) -> Check {
        Check::new(id, title, state, "Detail", "test")
    }

    fn storage(checks: &[(&str, State)]) -> Option<Report> {
        let storage = checks.iter().map(|(id, state)| check(id, *state, "Check")).collect();
        Some(Report { storage, ..Report::default() })
    }

    fn kinds(input: &Inputs) -> Vec<Kind> {
        all(input).iter().map(|f| f.kind).collect()
    }

    fn first(input: &Inputs) -> Finding {
        all(input).remove(0)
    }

    fn hog(strain: Strain) -> [HeavyApp; 1] {
        [HeavyApp { id: "hog".into(), name: "Hog".into(), strain }]
    }

    #[test]
    fn a_healthy_computer_has_nothing_to_say() {
        assert!(all(&quiet()).is_empty());
        assert!(all(&Inputs::new(System::Linux)).is_empty(), "nothing is measured yet");
    }

    #[test]
    fn ranks_come_in_order() {
        let mut input = quiet();
        (input.trash, input.ready, input.load.memory_is_critical) = (300 * GB, Reclaim::exactly(4 * GB), true);
        assert_eq!(kinds(&input), [Kind::Memory, Kind::Ready, Kind::Trash]);
        assert_eq!(first(&input).title, "This Mac is out of memory");
        input.free = 5 * GB;
        let expected = [Kind::LowSpace, Kind::Memory, Kind::Trash];
        assert_eq!(kinds(&input), expected, "low space offers what's ready itself");
    }

    #[test]
    fn a_failing_drive_leads_and_cannot_be_dismissed() {
        let mut input = quiet();
        input.free = GB;
        input.health = storage(&[
            ("disk0-smart", State::Attention),
            ("disk0-wear", State::Passed),
            ("capacity", State::Attention),
        ]);
        let found = all(&input);
        assert_eq!(kinds(&input), [Kind::Drive, Kind::LowSpace], "low space is said once");
        assert!(found.iter().all(|f| !f.can_dismiss()));
        let mut dismissals = Dismissals::default();
        dismissals.dismiss(&found[0], 0);
        assert!(!dismissals.hides(&found[0], 0));
    }

    #[test]
    fn low_space_offers_what_is_ready_only_when_it_is_certain() {
        let mut input = quiet();
        input.free = 5 * GB;
        for (at_least, action) in
            [(None, Action::LargestFiles), (Some(0), Action::LargestFiles), (Some(8 * GB), Action::ReviewReady)]
        {
            input.ready = Reclaim::new(at_least, Some(9 * GB));
            assert_eq!(first(&input).action, action);
        }
    }

    #[test]
    fn ready_space_never_promises_more_than_is_certain() {
        let mut input = quiet();
        (input.ready, input.ready_count) = (Reclaim::new(Some(31 * GB), Some(50 * GB)), 3);
        let finding = first(&input);
        assert_eq!(finding.title, "31 GB comes back safely");
        assert!(finding.why.starts_with("3 cache and build folders") && finding.why.contains("50 GB"));
        input.ready = Reclaim::new(Some(0), Some(50 * GB));
        assert!(first(&input).title.starts_with("Up to"));
    }

    #[test]
    fn what_needs_a_step_is_ordered_by_size_after_missing_access() {
        let mut input = quiet();
        (input.locked_by_privacy, input.has_full_disk_access, input.locked_by_permissions) = (4, false, 2);
        (input.quit_first, input.apps_to_quit) = (Reclaim::exactly(3 * GB), vec!["Xcode".into()]);
        input.trash = 12 * GB;
        input.installers = Pile { count: 2, bytes: 5 * GB };
        input.unused_apps = Pile { count: 1, bytes: 8 * GB };
        input.stopped_tool = Some(StoppedTool { name: "Docker".into(), bytes: 40 * GB });
        let security = vec![check("firewall", State::Attention, "Firewall")];
        input.health = Some(Report { security, ..Report::default() });
        use Kind::*;
        assert_eq!(
            kinds(&input),
            [Access, Trash, UnusedApps, Installers, QuitFirst, Security, StartTool, AdminFolders]
        );
        assert_eq!(all(&input)[5].title, "Firewall is off");
    }

    #[test]
    fn small_things_are_left_out() {
        let mut input = quiet();
        input.trash = GB / 2;
        input.installers = Pile { count: 1, bytes: GB / 2 };
        input.ready = Reclaim::exactly(50_000_000);
        (input.quit_first, input.apps_to_quit) = (Reclaim::exactly(GB / 2), vec!["Safari".into()]);
        assert!(all(&input).is_empty());
    }

    #[test]
    fn growth_says_since_when_and_ids_are_unique() {
        let mut input = quiet();
        let [a] = hog(Strain::Processor);
        input.load.apps = vec![HeavyApp { id: "b".into(), ..a.clone() }, a];
        input.health = storage(&[("one", State::Attention), ("two", State::Attention)]);
        input.growth = Some(Grown { path: "/x".into(), name: "x".into(), bytes: 6 * GB, since: Some(1_798_711_200) });
        let found = all(&input);
        let ids: std::collections::HashSet<String> = found.iter().map(Finding::id).collect();
        assert_eq!((found.len(), ids.len()), (5, 5));
        assert_eq!(found[4].title, "x grew by 6 GB since Dec 31, 2026");
    }

    #[test]
    fn not_now_hides_until_it_is_old_or_clearly_worse() {
        let mut input = quiet();
        input.trash = 10 * GB;
        let trash = first(&input);
        let mut dismissals = Dismissals::default();
        let start = 1_000_000_000;
        assert!(!dismissals.hides(&trash, start));
        dismissals.dismiss(&trash, start);
        assert!(dismissals.hides(&trash, start + 29 * 86_400) && !dismissals.hides(&trash, start + 31 * 86_400));
        input.trash = 14 * GB;
        assert!(dismissals.hides(&first(&input), start));
        input.trash = 15 * GB;
        assert!(!dismissals.hides(&first(&input), start));
        let saved = serde_json::to_string(&dismissals).unwrap();
        assert_eq!(serde_json::from_str::<Dismissals>(&saved).unwrap(), dismissals);
    }

    #[test]
    fn load_counts_only_once_it_lasts() {
        let hog = hog(Strain::Processor);
        let mut load = SustainedLoad::default();
        for second in (0..120).step_by(6) {
            assert!(load.update(&hog, false, second).apps.is_empty());
        }
        assert_eq!(load.update(&hog, false, 120).apps, hog);
        // One quiet sample, then back: still the same stretch.
        assert_eq!(load.update(&[], false, 126).apps.len(), 1);
        assert_eq!(load.update(&hog, false, 132).apps.len(), 1);
        // A real break starts over.
        assert!(load.update(&hog, false, 200).apps.is_empty());
    }

    #[test]
    fn plenty_of_memory_in_use_is_not_a_problem_until_there_is_none() {
        let big = hog(Strain::Memory);
        let mut load = SustainedLoad::default();
        for second in (0..=300).step_by(10) {
            assert_eq!(load.update(&big, false, second), Heavy::default());
        }
        load.update(&big, true, 300);
        for second in (310..=420).step_by(10) {
            assert_eq!(load.update(&big, true, second).memory_is_critical, second == 420);
        }
    }

    #[test]
    fn a_stopped_tool_is_installed_and_not_open() {
        let docker = |name: &str, bytes| {
            let action = CleanAction::Command(DOCKER_PRUNE.into());
            Found::new(Target::new(name, "/x", Category::Developer, Some(action)), bytes)
        };
        let list = [docker("Docker", 5), docker("OrbStack", 9), docker("Other", 99)];
        let app = |name: &str, id: &str| InstalledApp { name: name.into(), id: id.into() };
        let installed = vec![app("Docker", "com.docker.docker"), app("OrbStack", "dev.kdrag0n.MacVirt")];
        let mut apps = Inventory { installed, running: vec![] };
        assert_eq!(StoppedTool::find(list.iter(), &apps).unwrap().name, "OrbStack");
        let id = "dev.kdrag0n.MacVirt".into();
        apps.running.push(RunningApp { name: "OrbStack".into(), id, pid: 1, path: String::new() });
        assert_eq!(StoppedTool::find(list.iter(), &apps).unwrap().name, "Docker");
        assert_eq!(StoppedTool::find(list.iter(), &Inventory::default()), None);
    }
}
