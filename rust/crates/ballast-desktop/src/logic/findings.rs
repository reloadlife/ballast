//! What's worth doing now, for Home: at most a handful of rows in order of
//! how much they matter, each with the one thing to do about it.

use std::collections::BTreeMap;

use ballast_core::format::bytes;
use ballast_core::reclaim::Reclaim;
use ballast_core::safety::Level;
use ballast_core::suggestions::{self, Suggestion};
use ballast_core::{catalog::Catalog, sync::unix_now};
use serde::{Deserialize, Serialize};

use super::text::{TRASH, list, plural};

/// Smaller than this isn't worth a line on Home.
const WORTH_MENTIONING: i64 = 1_000_000_000;
const SMALL: i64 = 100_000_000;
const OLD_SCAN: i64 = 14 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Clean Up, with everything safe ticked.
    ReviewSafe,
    /// Clean Up, at what waits on an open app.
    ReviewWaiting,
    /// Clean Up, at what needs a look.
    ReviewYourCall,
    EmptyTrash,
    LargeFiles,
    Scan,
}

impl Action {
    pub fn title(self) -> String {
        match self {
            Self::ReviewSafe => "Review and Clean".into(),
            Self::ReviewWaiting => "Show What's Waiting".into(),
            Self::ReviewYourCall => "Take a Look".into(),
            Self::EmptyTrash => format!("Empty {TRASH}…"),
            Self::LargeFiles => "Show Large Files".into(),
            Self::Scan => "Scan Again".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// Stable, so "Not now" sticks.
    pub id: &'static str,
    /// Can't be waved away, and drawn as a warning.
    pub is_urgent: bool,
    pub title: String,
    pub why: String,
    pub level: Option<Level>,
    pub action: Action,
    /// Says when a dismissed one got clearly worse.
    pub weight: i64,
}

pub struct Input<'a> {
    pub free: i64,
    pub total: i64,
    /// None when the alert is off.
    pub low_space: Option<i64>,
    pub trash: i64,
    pub scanned_at: Option<i64>,
    pub list: &'a [Suggestion],
    pub catalog: &'a Catalog,
}

/// What's safe to clean now, and in how many places.
pub fn ready(list: &[Suggestion], catalog: &Catalog) -> (Reclaim, usize) {
    let safe = suggestions::safe(list, catalog);
    (Reclaim::total(safe.iter().map(|s| s.item.reclaim)), safe.len())
}

pub fn all(input: &Input) -> Vec<Finding> {
    let mut found = Vec::new();
    let (reclaim, places) = ready(input.list, input.catalog);
    let is_low = input.low_space.filter(|limit| input.total > 0 && input.free < *limit);
    if let Some(limit) = is_low {
        let offers = reclaim.most() >= SMALL;
        let more = reclaim
            .phrase()
            .filter(|_| offers)
            .map_or(String::new(), |p| format!(" {} can be cleaned right now.", capitalized(&p)));
        found.push(Finding {
            id: "low-space",
            is_urgent: true,
            title: format!("Only {} free", bytes(input.free)),
            why: format!("That's below the {} you set in Settings. Updates and builds need room.{more}", bytes(limit)),
            level: None,
            action: if offers { Action::ReviewSafe } else { Action::LargeFiles },
            weight: limit - input.free,
        });
    } else if reclaim.most() >= SMALL {
        let title = match reclaim.at_least.filter(|b| *b >= SMALL) {
            Some(certain) => format!("{} comes back safely", bytes(certain)),
            None => format!("Up to {} can be cleaned safely", bytes(reclaim.most())),
        };
        found.push(Finding {
            id: "ready",
            is_urgent: false,
            title,
            why: format!("{} that apps and tools make again.", plural(places, "cache and build folder")),
            level: Some(Level::Safe),
            action: Action::ReviewSafe,
            weight: reclaim.most(),
        });
    }
    let mut rest = needs_step(input);
    rest.sort_by_key(|f| std::cmp::Reverse(f.weight));
    found.extend(rest);
    found
}

fn needs_step(input: &Input) -> Vec<Finding> {
    let mut found = Vec::new();
    let sum = |level: Level| -> (i64, usize) {
        let items = input.list.iter().filter(|s| s.item.safety.level == level);
        // Nested rows would count twice; the biggest on a path is enough.
        let mut items: Vec<&Suggestion> = items.collect();
        items.sort_by(|a, b| a.item.path.cmp(&b.item.path));
        let mut outer: Vec<&Suggestion> = Vec::new();
        for s in items {
            if !outer.iter().any(|o| input.catalog.covers(&o.item.path, &o.item.action, &s.item.path)) {
                outer.push(s);
            }
        }
        (outer.iter().map(|s| s.item.reclaim.most()).sum(), outer.len())
    };
    if input.trash >= WORTH_MENTIONING {
        found.push(Finding {
            id: "trash",
            is_urgent: false,
            title: format!("{} is in the {TRASH}", bytes(input.trash)),
            why: "It still takes up space. Emptying it is permanent.".into(),
            level: None,
            action: Action::EmptyTrash,
            weight: input.trash,
        });
    }
    let (waiting, _) = sum(Level::QuitFirst);
    if waiting >= SMALL {
        let apps = input.list.iter().filter_map(|s| s.item.safety.app.as_ref()).map(|a| a.name.as_str());
        let mut apps: Vec<&str> = apps.collect();
        apps.sort_unstable();
        apps.dedup();
        let who = if apps.len() > 3 { plural(apps.len(), "app") } else { list(&apps) };
        found.push(Finding {
            id: "quit-first",
            is_urgent: false,
            title: format!("Quit {who} to clean up to {}", bytes(waiting)),
            why: "These files are in use while the app is open.".into(),
            level: Some(Level::QuitFirst),
            action: Action::ReviewWaiting,
            weight: waiting,
        });
    }
    let (look, count) = sum(Level::Caution);
    if look >= WORTH_MENTIONING {
        found.push(Finding {
            id: "your-call",
            is_urgent: false,
            title: format!("{} worth a look, {}", plural(count, "item"), bytes(look)),
            why: "Big things Ballast can't decide for you: old folders, models, tools you may still use.".into(),
            level: Some(Level::Caution),
            action: Action::ReviewYourCall,
            weight: look,
        });
    }
    if input.scanned_at.is_some_and(|at| unix_now() - at > OLD_SCAN) {
        found.push(Finding {
            id: "old-scan",
            is_urgent: false,
            title: format!("These figures are from {}", ballast_core::dates::ago(input.scanned_at.unwrap_or(0))),
            why: "Scan again to see what changed since.".into(),
            level: None,
            action: Action::Scan,
            weight: 1,
        });
    }
    found
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().collect::<String>() + chars.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Dismissal {
    date: i64,
    weight: i64,
}

/// "Not now": hides a finding for 30 days, or until it's clearly worse.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Dismissals(BTreeMap<String, Dismissal>);

impl Dismissals {
    const LIFETIME: i64 = 30 * 86_400;

    pub fn dismiss(&mut self, finding: &Finding, now: i64) {
        self.0.retain(|_, d| now - d.date < Self::LIFETIME);
        self.0.insert(finding.id.into(), Dismissal { date: now, weight: finding.weight });
    }

    pub fn hides(&self, finding: &Finding, now: i64) -> bool {
        !finding.is_urgent
            && self
                .0
                .get(finding.id)
                .is_some_and(|d| now - d.date < Self::LIFETIME && finding.weight < d.weight + d.weight / 2)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::super::cleanup::tests::suggestion;
    use super::*;
    use ballast_core::apps::RunningApp;
    use ballast_core::catalog::Category;
    use ballast_core::safety::Safety;
    use ballast_core::system::System;

    const GB: i64 = 1_000_000_000;

    fn found(free: i64, trash: i64, list: &[Suggestion]) -> Vec<Finding> {
        let catalog = Catalog::new(System::Linux, "/h");
        let scanned_at = Some(unix_now());
        all(&Input { free, total: 500 * GB, low_space: Some(20 * GB), trash, scanned_at, list, catalog: &catalog })
    }

    #[test]
    fn low_space_leads_and_offers_what_is_ready() {
        let list = [suggestion("/h/.cache/a", Category::Caches, 3 * GB, Safety::safe(""))];
        let low = found(5 * GB, 0, &list);
        assert_eq!(low.len(), 1, "what's ready is said once");
        assert!(low[0].is_urgent && low[0].action == Action::ReviewSafe && low[0].why.contains("3 GB can be cleaned"));
        assert_eq!(found(5 * GB, 0, &[])[0].action, Action::LargeFiles);
        assert_eq!(found(50 * GB, 0, &list)[0].title, "3 GB comes back safely");
        assert!(found(50 * GB, 0, &[]).is_empty());
    }

    #[test]
    fn the_rest_comes_biggest_first() {
        let app = |name: &str| RunningApp { name: name.into(), id: name.into(), pid: 1, path: String::new() };
        let list = [
            suggestion("/h/a", Category::Caches, GB, Safety::quit(&app("Slack"), "x")),
            suggestion("/h/b", Category::Caches, GB, Safety::quit(&app("Code"), "x")),
            suggestion("/h/old", Category::Stale, 9 * GB, Safety::caution("")),
            suggestion("/h/old/in", Category::Stale, 5 * GB, Safety::caution("")),
        ];
        let found = found(50 * GB, 4 * GB, &list);
        assert_eq!(found.iter().map(|f| f.id).collect::<Vec<_>>(), ["your-call", "trash", "quit-first"]);
        assert_eq!(found[0].title, "1 item worth a look, 9 GB");
        assert_eq!(found[2].title, "Quit Code and Slack to clean up to 2 GB");
    }

    #[test]
    fn not_now_lasts_until_it_is_clearly_worse() {
        let trash = |gb: i64| found(50 * GB, gb * GB, &[]).remove(0);
        let mut dismissals = Dismissals::default();
        dismissals.dismiss(&trash(4), 0);
        assert!(dismissals.hides(&trash(5), 86_400));
        assert!(!dismissals.hides(&trash(6), 86_400) && !dismissals.hides(&trash(4), 31 * 86_400));
        let urgent = found(GB, 0, &[]).remove(0);
        dismissals.dismiss(&urgent, 0);
        assert!(!dismissals.hides(&urgent, 1));
    }
}
