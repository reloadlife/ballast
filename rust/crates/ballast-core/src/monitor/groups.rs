//! Processes rolled up into the apps they belong to, and which of those slow
//! the computer down.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::snapshot::{Cpu, Memory, Pressure, Process};
use super::text;
use super::thermal::ThermalLevel;
use crate::paths;
use crate::system::System;

/// An app with its helpers, or a single process that belongs to none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub bundle: Option<String>,
    /// The app's own process, rather than a helper's.
    pub primary: u32,
    pub cpu: f64,
    pub memory: u64,
    pub can_stop: bool,
    /// The busiest first.
    pub processes: Vec<Process>,
}

/// The app a program is part of. On macOS that's the outermost bundle around
/// it; elsewhere the folder it's in, where that's an app's own.
pub fn bundle(system: System, path: &str) -> Option<String> {
    if system == System::Mac {
        let end = path.find(".app/").map(|at| at + 4).or_else(|| path.ends_with(".app").then_some(path.len()))?;
        return Some(path[..end].to_owned());
    }
    const LINUX: [&str; 7] = ["/opt/", "/usr/lib/", "/usr/lib64/", "/usr/share/", "/snap/", "/app/", "/tmp/.mount_"];
    const SHARED: [&str; 7] = ["bin", "sbin", "lib", "lib64", "libexec", "x86_64-linux-gnu", "aarch64-linux-gnu"];
    let folder = paths::parent(path)?;
    let is_apps = if system == System::Windows {
        let folder = folder.to_lowercase();
        ["/program files/", "/program files (x86)/", "/appdata/local/", "/appdata/roaming/"]
            .iter()
            .any(|place| folder.contains(place))
    } else {
        LINUX.iter().any(|place| folder.starts_with(place)) || folder.contains("/.local/share/")
    };
    let name = paths::name(folder).to_lowercase();
    (is_apps && !SHARED.contains(&name.as_str())).then(|| folder.to_owned())
}

/// The apps' own processes, as opposed to their helpers'.
fn mains(system: System, processes: &[Process]) -> HashSet<u32> {
    let bundle_of: HashMap<u32, &str> =
        processes.iter().filter_map(|p| Some((p.pid, p.program.bundle.as_deref()?))).collect();
    let is_main = |p: &&Process| {
        let Some(bundle) = p.program.bundle.as_deref() else { return false };
        if system == System::Mac {
            p.program.path[bundle.len()..].strip_prefix("/Contents/MacOS/").is_some_and(|name| !name.contains('/'))
        } else {
            bundle_of.get(&p.parent) != Some(&bundle)
        }
    };
    processes.iter().filter(is_main).map(|p| p.pid).collect()
}

fn busier(a: &(f64, u64), b: &(f64, u64)) -> std::cmp::Ordering {
    b.0.total_cmp(&a.0).then(b.1.cmp(&a.1))
}

pub fn sort(processes: &mut [Process]) {
    processes.sort_by(|a, b| busier(&(a.cpu, a.memory), &(b.cpu, b.memory)));
}

/// The busiest first.
pub fn group(system: System, processes: &[Process]) -> Vec<Group> {
    let mains = mains(system, processes);
    let mut groups: Vec<Group> = Vec::new();
    let mut place: HashMap<&str, usize> = HashMap::new();
    for process in processes {
        let bundle = process.program.bundle.as_deref();
        let at = bundle.and_then(|b| place.get(b).copied()).unwrap_or_else(|| {
            if let Some(bundle) = bundle {
                place.insert(bundle, groups.len());
            }
            groups.push(Group {
                id: bundle.map_or_else(|| format!("proc:{}:{}", process.name(), process.pid), str::to_owned),
                bundle: bundle.map(str::to_owned),
                ..Group::default()
            });
            groups.len() - 1
        });
        let group = &mut groups[at];
        group.cpu += process.cpu;
        group.memory += process.memory;
        group.can_stop |= process.can_stop();
        group.processes.push(process.clone());
    }
    for group in &mut groups {
        sort(&mut group.processes);
        let primary = group.processes.iter().find(|p| mains.contains(&p.pid)).unwrap_or(&group.processes[0]);
        group.primary = primary.pid;
        let app = group.bundle.as_deref().and_then(|b| paths::name(b).strip_suffix(".app"));
        group.name = app.unwrap_or_else(|| primary.name()).to_owned();
    }
    groups.sort_by(|a, b| busier(&(a.cpu, a.memory), &(b.cpu, b.memory)));
    groups
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Elevated = 1,
    Critical = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Cpu,
    Memory,
    CpuAndMemory,
    MemoryPressure,
    Heat,
}

impl Kind {
    /// What an app of this kind has done: "It has …".
    pub(super) fn strain(self) -> &'static str {
        match self {
            Self::Cpu => "used a lot of processor time",
            Self::Heat => "been heating it up",
            Self::MemoryPressure | Self::Memory => "used most of the memory",
            Self::CpuAndMemory => "used a lot of processor time and memory",
        }
    }
}

/// An app that slows the computer down right now.
#[derive(Debug, Clone, PartialEq)]
pub struct Culprit {
    pub group: Group,
    pub severity: Severity,
    pub kind: Kind,
    /// "145% CPU".
    pub summary: String,
}

pub fn culprits(groups: &[Group], memory: &Memory, cpu: &Cpu, thermal: ThermalLevel) -> Vec<Culprit> {
    let short = memory.pressure != Pressure::Normal;
    let starved = memory.pressure == Pressure::Critical;
    let hot = thermal >= ThermalLevel::Serious;
    let share = |g: &Group| g.memory as f64 / memory.total.max(1) as f64;
    let culprit = |group: &Group, critical, kind, summary| Culprit {
        group: group.clone(),
        severity: if critical { Severity::Critical } else { Severity::Elevated },
        kind,
        summary,
    };
    let of_cpu = |g: &Group| format!("{:.0}% CPU", g.cpu.round());
    let of_memory = |g: &Group| format!("{} ({:.0}%)", text::memory(g.memory), (share(g) * 100.0).round());
    let cpu_kind = if hot { Kind::Heat } else { Kind::Cpu };

    let mut found: Vec<Culprit> = groups
        .iter()
        .filter_map(|g| {
            let heavy_cpu = g.cpu >= 70.0;
            let heavy_memory = share(g) >= 0.22 || (short && share(g) >= 0.12 && g.memory >= 1_500_000_000);
            let critical_memory = share(g) >= 0.35 || (starved && share(g) >= 0.15);
            match (heavy_cpu, heavy_memory) {
                (true, true) => {
                    let summary = format!("{:.0}% · {}", g.cpu.round(), text::memory(g.memory));
                    Some(culprit(g, g.cpu >= 140.0 || critical_memory, Kind::CpuAndMemory, summary))
                }
                (true, false) => Some(culprit(g, g.cpu >= 140.0 || hot, cpu_kind, of_cpu(g))),
                (false, true) => {
                    let kind = if short { Kind::MemoryPressure } else { Kind::Memory };
                    Some(culprit(g, critical_memory, kind, of_memory(g)))
                }
                (false, false) => None,
            }
        })
        .collect();

    // Nothing stands out, but the computer struggles: name what uses most.
    if found.is_empty() {
        let cores = cpu.per_core.len() as f64;
        let overloaded = cores > 0.0 && cpu.load.is_some_and(|l| l[0] >= cores * 1.35);
        let busiest = groups.first().filter(|g| g.cpu >= 25.0);
        let largest = groups.iter().max_by_key(|g| g.memory);
        let floor = if short { 500_000_000 } else { 1_500_000_000 };
        if let Some(top) = busiest.filter(|_| hot || cpu.total >= 0.80 || overloaded) {
            found.push(culprit(top, hot || cpu.total >= 0.90, cpu_kind, of_cpu(top)));
        } else if let Some(top) = largest.filter(|g| (short || memory.used_share() >= 0.86) && g.memory >= floor) {
            found.push(culprit(top, starved, Kind::MemoryPressure, of_memory(top)));
        }
    }
    found.sort_by(|a, b| {
        b.severity.cmp(&a.severity).then_with(|| busier(&(a.group.cpu, a.group.memory), &(b.group.cpu, b.group.memory)))
    });
    found.truncate(3);
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use super::super::snapshot::Program;
    use super::*;

    pub fn process(system: System, pid: u32, parent: u32, path: &str, cpu: f64, memory: u64) -> Process {
        let program = Program {
            name: paths::name(path).to_owned(),
            path: path.to_owned(),
            bundle: bundle(system, path),
            own: true,
            ..Program::default()
        };
        Process { pid, parent, program: Arc::new(program), cpu, memory, ..Process::default() }
    }

    const CHROME: &str = "/Applications/Google Chrome.app";

    #[test]
    fn programs_belong_to_their_app() {
        let renderer = "/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)";
        for (system, path, expected) in [
            (System::Mac, format!("{CHROME}{renderer}").as_str(), Some(CHROME)),
            (System::Mac, "/usr/local/bin/node", None),
            (System::Linux, "/usr/lib/firefox/firefox", Some("/usr/lib/firefox")),
            (System::Linux, "/opt/google/chrome/chrome", Some("/opt/google/chrome")),
            (System::Linux, "/usr/lib/jvm/java-21/bin/java", None),
            (System::Linux, "/usr/bin/node", None),
            (System::Linux, "/usr/lib/polkitd", None),
            (System::Linux, "/home/me/server/target/debug/server", None),
            (
                System::Windows,
                "C:/Program Files/Google/Chrome/Application/chrome.exe",
                Some("C:/Program Files/Google/Chrome/Application"),
            ),
            (System::Windows, "C:/Users/me/AppData/Local/slack/slack.exe", Some("C:/Users/me/AppData/Local/slack")),
            (System::Windows, "C:/Windows/System32/svchost.exe", None),
        ] {
            assert_eq!(bundle(system, path).as_deref(), expected, "{path}");
        }
    }

    #[test]
    fn helpers_count_for_their_app_and_heavy_apps_are_named() {
        let main = format!("{CHROME}/Contents/MacOS/Google Chrome");
        let helper = format!("{CHROME}/Contents/Frameworks/Helper.app/Contents/MacOS/Helper");
        let notes = "/System/Applications/Notes.app/Contents/MacOS/Notes";
        let processes = [
            process(System::Mac, 100, 1, &main, 18.0, 900_000_000),
            process(System::Mac, 101, 100, &helper, 85.0, 3_400_000_000),
            process(System::Mac, 200, 1, notes, 0.4, 120_000_000),
        ];
        let groups = group(System::Mac, &processes);
        assert_eq!(groups.len(), 2);
        let chrome = &groups[0];
        assert_eq!((chrome.name.as_str(), chrome.primary, chrome.processes.len()), ("Google Chrome", 100, 2));
        assert!((chrome.cpu - 103.0).abs() < 0.01);
        assert_eq!(chrome.memory, 4_300_000_000);

        let memory = Memory { total: 16_000_000_000, used: 12_000_000_000, ..Memory::default() };
        let found = culprits(&groups, &memory, &Cpu::default(), ThermalLevel::Nominal);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].group.name.as_str(), found[0].kind), ("Google Chrome", Kind::CpuAndMemory));
        assert_eq!(found[0].summary, "103% · 4.0 GB");
    }

    #[test]
    fn elsewhere_the_app_is_the_process_the_others_come_from() {
        let path = "/opt/google/chrome/chrome";
        let processes = [
            process(System::Linux, 31, 30, path, 60.0, 5),
            process(System::Linux, 30, 9, path, 1.0, 5),
            process(System::Linux, 40, 9, "/usr/bin/node", 5.0, 5),
            process(System::Linux, 41, 9, "/usr/bin/node", 4.0, 5),
        ];
        let groups = group(System::Linux, &processes);
        assert_eq!((groups.len(), groups[0].primary, groups[0].name.as_str()), (3, 30, "chrome"));
    }

    #[test]
    fn a_struggling_computer_always_has_a_name_to_blame() {
        let groups = group(System::Linux, &[process(System::Linux, 5, 1, "/usr/bin/make", 40.0, 2_000_000_000)]);
        let memory = Memory { total: 32_000_000_000, used: 1, ..Memory::default() };
        let idle = culprits(&groups, &memory, &Cpu::default(), ThermalLevel::Nominal);
        assert!(idle.is_empty());
        let busy = Cpu { total: 0.92, ..Cpu::default() };
        let found = culprits(&groups, &memory, &busy, ThermalLevel::Nominal);
        assert_eq!((found[0].kind, found[0].severity), (Kind::Cpu, Severity::Critical));
        let hot = culprits(&groups, &memory, &Cpu::default(), ThermalLevel::Serious);
        assert_eq!((hot[0].kind, hot[0].summary.as_str()), (Kind::Heat, "40% CPU"));
        let short = Memory { pressure: Pressure::Warning, ..memory };
        let found = culprits(&groups, &short, &Cpu::default(), ThermalLevel::Nominal);
        assert_eq!((found[0].kind, found[0].severity), (Kind::MemoryPressure, Severity::Elevated));
    }
}
