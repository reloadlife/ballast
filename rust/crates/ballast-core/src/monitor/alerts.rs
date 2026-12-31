//! When load is worth telling someone about: only once it lasts, and not
//! again for a while.

use std::collections::HashMap;

use serde::Serialize;

use super::groups::{Culprit, Kind, Severity};
use super::snapshot::{Pressure, Snapshot};
use super::text;
use super::thermal::ThermalLevel;
use crate::format;
use crate::preferences::Preferences;
use crate::system::System;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Cpu,
    Memory,
    Thermal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Alert {
    pub category: Category,
    pub title: String,
    pub body: String,
}

/// Samples in a row over the threshold before anyone is told.
const STREAK: u32 = 3;
/// Seconds before the same is said again.
const COOLDOWN: f64 = 15.0 * 60.0;

#[derive(Debug, Default)]
struct Watch {
    streak: u32,
    fired: Option<f64>,
}

impl Watch {
    fn fires(&mut self, over: bool, now: f64) -> bool {
        self.streak = if over { self.streak + 1 } else { 0 };
        let fires = self.streak >= STREAK && self.fired.is_none_or(|at| now - at >= COOLDOWN);
        if fires {
            self.fired = Some(now);
        }
        fires
    }
}

#[derive(Debug, Default)]
pub struct Alerts {
    cpu: Watch,
    memory: Watch,
    thermal: Watch,
}

impl Alerts {
    /// What to say after this sample. Its own time decides about the pause.
    pub fn evaluate(&mut self, snapshot: &Snapshot, preferences: &Preferences) -> Vec<Alert> {
        let now = snapshot.at;
        let busiest = snapshot.groups.first();
        let mut alerts = Vec::new();

        let percent = snapshot.cpu.percent();
        if self.cpu.fires(preferences.high_cpu_alert && percent >= preferences.high_cpu_threshold, now) {
            let culprit = snapshot.culprits.first().map(|c| &c.group).or(busiest);
            alerts.push(Alert {
                category: Category::Cpu,
                title: format!("High CPU usage ({percent}%)"),
                body: culprit.map_or_else(
                    || "Check Performance to see which app is spiking.".into(),
                    |g| format!("{} is using {:.0}% CPU.", g.name, g.cpu.round()),
                ),
            });
        }

        let memory = &snapshot.memory;
        let short = memory.pressure == Pressure::Critical
            || (memory.total > 0 && memory.percent() >= preferences.high_memory_threshold);
        if self.memory.fires(preferences.high_memory_alert && short, now) {
            let largest = snapshot.groups.iter().max_by_key(|g| g.memory);
            alerts.push(Alert {
                category: Category::Memory,
                title: format!("High memory usage ({}%)", memory.percent()),
                body: largest.map_or_else(
                    || format!("{} used of {}.", text::memory(memory.used), text::memory(memory.total)),
                    |g| {
                        let used = text::memory(g.memory);
                        format!("{} is using {used} · Pressure: {}.", g.name, memory.pressure.title())
                    },
                ),
            });
        }

        let celsius = snapshot.thermals.cpu();
        let hot = snapshot.thermal_state == ThermalLevel::Critical
            || celsius.is_some_and(|c| c >= preferences.high_temp_threshold_c as f64);
        if self.thermal.fires(preferences.high_temp_alert && hot, now) {
            let state = snapshot.thermal_state.title();
            let reading = celsius.map_or_else(|| state.to_owned(), |c| format!("{c:.0}°C"));
            let fans = snapshot.thermals.fastest_fan().map(|rpm| format!("Fans at {} RPM", format::count(rpm)));
            let app = busiest.map(|g| format!("Top app: {}", g.name));
            let body: Vec<String> = fans.into_iter().chain(app).collect();
            let computer = if System::CURRENT == System::Mac { "Mac" } else { "Computer" };
            alerts.push(Alert {
                category: Category::Thermal,
                title: format!("{computer} running hot ({reading})"),
                body: if body.is_empty() { format!("Thermal state is {state}.") } else { body.join(" · ") },
            });
        }
        alerts
    }
}

/// Tells load that lasts from a spike: an app counts once it has been over
/// the line in every sample for a while.
#[derive(Debug, Default)]
pub struct SustainedLoad {
    /// By app; the empty name is memory pressure, which is no one app's.
    stretches: HashMap<String, Stretch>,
}

#[derive(Debug)]
struct Stretch {
    since: f64,
    last: f64,
    app: Option<HeavyApp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeavyApp {
    pub id: String,
    pub name: String,
    /// "used a lot of processor time".
    pub what: &'static str,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Heavy {
    pub apps: Vec<HeavyApp>,
    pub memory_is_critical: bool,
}

impl SustainedLoad {
    pub const SECONDS: f64 = 120.0;
    /// A sample or two under the line doesn't start the clock again.
    const GRACE: f64 = 20.0;

    pub fn update(&mut self, culprits: &[Culprit], pressure: Pressure, now: f64) -> Heavy {
        self.stretches.retain(|_, s| now - s.last <= Self::GRACE);
        // Lots of memory in use with none short hurts nobody.
        let heavy = culprits.iter().filter(|c| c.severity == Severity::Critical && c.kind != Kind::Memory).map(|c| {
            let what = match c.kind {
                Kind::Cpu => "used a lot of processor time",
                Kind::Heat => "been heating it up",
                Kind::MemoryPressure | Kind::Memory => "used most of the memory",
                Kind::CpuAndMemory => "used a lot of processor time and memory",
            };
            Some(HeavyApp { id: c.group.id.clone(), name: c.group.name.clone(), what })
        });
        for app in heavy.chain((pressure == Pressure::Critical).then_some(None)) {
            let id = app.as_ref().map_or_else(String::new, |a| a.id.clone());
            let stretch = self.stretches.entry(id).or_insert(Stretch { since: now, last: now, app: None });
            (stretch.last, stretch.app) = (now, app);
        }
        let lasting = || self.stretches.values().filter(|s| now - s.since >= Self::SECONDS);
        let mut apps: Vec<HeavyApp> = lasting().filter_map(|s| s.app.clone()).collect();
        apps.sort_by(|a, b| a.id.cmp(&b.id));
        Heavy { apps, memory_is_critical: lasting().any(|s| s.app.is_none()) }
    }
}

#[cfg(test)]
mod tests {
    use super::super::groups::Group;
    use super::super::snapshot::Cpu;
    use super::super::thermal::{Fan, Sensor, SensorGroup, Thermals};
    use super::*;

    fn culprit(name: &str, kind: Kind) -> Culprit {
        let group = Group { id: name.into(), name: name.into(), ..Group::default() };
        Culprit { group, severity: Severity::Critical, kind, summary: String::new() }
    }

    #[test]
    fn alerts_need_lasting_load_and_keep_quiet_after() {
        let preferences = Preferences { high_cpu_threshold: 85, high_temp_threshold_c: 90, ..Preferences::default() };
        let start = 1_760_000_000.0;
        let mut alerts = Alerts::default();
        let mut at = |second: f64| {
            let sensor =
                Sensor { key: "Tp01".into(), label: "CPU".into(), group: SensorGroup::Cpu, celsius: 95.0, limit: None };
            let snapshot = Snapshot {
                at: start + second,
                cpu: Cpu { total: 0.94, ..Cpu::default() },
                thermals: Thermals { sensors: vec![sensor], fans: vec![Fan { rpm: 5800, ..Fan::default() }] },
                groups: vec![Group { name: "Chrome".into(), cpu: 180.0, memory: 2_000_000_000, ..Group::default() }],
                ..Snapshot::default()
            };
            alerts.evaluate(&snapshot, &preferences)
        };
        assert!(at(0.0).is_empty() && at(2.0).is_empty());
        let fired = at(4.0);
        assert_eq!(fired.iter().map(|a| a.category).collect::<Vec<_>>(), [Category::Cpu, Category::Thermal]);
        assert_eq!(fired[0].body, "Chrome is using 180% CPU.");
        assert!(fired[1].title.contains("95°C"));
        assert_eq!(fired[1].body, "Fans at 5,800 RPM · Top app: Chrome");
        assert!(at(60.0).is_empty());
        assert_eq!(at(16.0 * 60.0).len(), 2);
    }

    #[test]
    fn load_counts_only_once_it_lasts() {
        let hog = [culprit("Hog", Kind::Cpu)];
        let mut load = SustainedLoad::default();
        for second in (0..120).step_by(6) {
            assert!(load.update(&hog, Pressure::Normal, f64::from(second)).apps.is_empty());
        }
        assert_eq!(load.update(&hog, Pressure::Normal, 120.0).apps[0].name, "Hog");
        // One quiet sample, then back: still the same stretch.
        assert_eq!(load.update(&[], Pressure::Normal, 126.0).apps.len(), 1);
        assert_eq!(load.update(&hog, Pressure::Normal, 132.0).apps.len(), 1);
        // A real break starts over.
        assert!(load.update(&hog, Pressure::Normal, 200.0).apps.is_empty());
    }

    #[test]
    fn plenty_of_memory_in_use_is_not_a_problem() {
        let big = [culprit("Big", Kind::Memory)];
        let mut load = SustainedLoad::default();
        for second in (0..=300).step_by(10) {
            assert_eq!(load.update(&big, Pressure::Normal, f64::from(second)), Heavy::default());
        }
        for second in (300..=420).step_by(10) {
            load.update(&[], Pressure::Critical, f64::from(second));
        }
        assert!(load.update(&[], Pressure::Critical, 425.0).memory_is_critical);
    }
}
