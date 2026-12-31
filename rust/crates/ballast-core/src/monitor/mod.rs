//! What the computer is doing right now: processor, memory, disk, network,
//! battery, temperatures, and which apps it all goes to.
//!
//! A monitor should be the last thing to show up in itself, so a `Monitor`
//! keeps its files, handles and buffers between samples, looks up what
//! doesn't change once, and asks for slow things less often. It starts no
//! threads and no programs, and writes nothing.

pub mod alerts;
pub mod groups;
pub mod history;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
pub mod math;
pub mod procfs;
pub mod smc;
pub mod snapshot;
pub mod stop;
pub mod sysfs;
pub mod text;
pub mod thermal;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::Result;
use crate::sync::unix_now_f64;
use crate::system::System;
use snapshot::{Battery, Cpu, DiskIo, Network, Process, Program, Snapshot};
use thermal::{FanControl, Thermals};

/// Processes with less memory that do nothing aren't shown.
const SMALL: u64 = 8_000_000;
const IDLE: f64 = 0.05;

/// Bytes in and out since some point in the past.
type Counted = (u64, u64);

/// All interfaces' bytes together, and which of them carried most.
#[derive(Default)]
struct Traffic {
    counted: Counted,
    interface: String,
    others: Vec<String>,
    address: Option<String>,
    most: u64,
}

impl Traffic {
    fn add(&mut self, name: &str, received: u64, sent: u64) {
        self.counted.0 += received;
        self.counted.1 += sent;
        if self.interface.is_empty() || received + sent > self.most {
            self.most = received + sent;
            let before = std::mem::replace(&mut self.interface, name.to_owned());
            self.others.extend(Some(before).filter(|n| !n.is_empty()));
        } else {
            self.others.push(name.to_owned());
        }
    }
}

/// A process as the system counts it.
#[derive(Clone, Copy)]
struct Raw {
    pid: u32,
    parent: u32,
    started: u64,
    /// Nanoseconds of processor time.
    time: u64,
    memory: u64,
    threads: u32,
    paused: bool,
    /// The user on macOS, the session on Windows. Linux keeps it elsewhere.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    owner: u32,
    name: [u8; 48],
}

impl Default for Raw {
    fn default() -> Self {
        Self { pid: 0, parent: 0, started: 0, time: 0, memory: 0, threads: 0, paused: false, owner: 0, name: [0; 48] }
    }
}

impl Raw {
    fn set_name(&mut self, name: &[u8]) {
        let length = name.len().min(self.name.len());
        self.name[..length].copy_from_slice(&name[..length]);
    }
    fn name(&self) -> String {
        let end = self.name.iter().position(|b| *b == 0).unwrap_or(self.name.len());
        String::from_utf8_lossy(&self.name[..end]).trim_end_matches('\u{FFFD}').to_owned()
    }
}

/// A closer look at one process.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Details {
    pub arguments: Vec<String>,
    /// Handles, on Windows.
    pub open_files: Option<usize>,
    pub user_seconds: Option<f64>,
    pub system_seconds: Option<f64>,
}

/// Something that costs more to ask than it changes.
struct Paced<T> {
    pause: Duration,
    last: Option<(Instant, T)>,
}

impl<T: Clone> Paced<T> {
    fn every(seconds: u64) -> Self {
        Self { pause: Duration::from_secs(seconds), last: None }
    }

    fn get(&mut self, now: Instant, read: impl FnOnce() -> T) -> T {
        match &self.last {
            Some((at, value)) if now - *at < self.pause => value.clone(),
            _ => {
                let value = read();
                self.last = Some((now, value.clone()));
                value
            }
        }
    }
}

struct Known {
    started: u64,
    time: u64,
    /// Changes when the process becomes another program.
    name: [u8; 48],
    /// Looked up only once it's shown.
    program: Option<Arc<Program>>,
    sample: u64,
}

pub struct Monitor {
    source: system::Source,
    kinds: (usize, usize),
    cores: Vec<math::Ticks>,
    next_cores: Vec<math::Ticks>,
    network: Option<(Instant, Counted)>,
    disk: Option<(Instant, Counted)>,
    raws: Vec<Raw>,
    known: HashMap<u32, Known>,
    listed: Option<Instant>,
    battery: Paced<Option<Battery>>,
    gpu: Paced<Option<f64>>,
    thermals: Paced<Thermals>,
    sample: u64,
    /// Also list processes too small and idle to matter.
    pub show_idle: bool,
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            source: system::Source::new(),
            kinds: system::core_kinds(),
            cores: Vec::new(),
            next_cores: Vec::new(),
            network: None,
            disk: None,
            raws: Vec::new(),
            known: HashMap::new(),
            listed: None,
            battery: Paced::every(15),
            gpu: Paced::every(0),
            thermals: Paced::every(3),
            sample: 0,
            show_idle: false,
        }
    }

    /// Everything as of now. Rates cover the time since the sample before,
    /// so the first one has none.
    pub fn sample(&mut self) -> Snapshot {
        let now = Instant::now();
        self.sample += 1;
        let source = &mut self.source;

        source.cores(&mut self.next_cores);
        let load = math::load(&self.cores, &self.next_cores);
        std::mem::swap(&mut self.cores, &mut self.next_cores);
        let cpu = Cpu {
            total: load.total,
            user: load.user,
            system: load.system,
            per_core: load.per_core,
            load: system::load(),
            performance_cores: self.kinds.0,
            efficiency_cores: self.kinds.1,
        };
        let traffic = source.network();
        let (down, up) = rates(&mut self.network, now, Some(traffic.counted));
        let (read, write) = rates(&mut self.disk, now, source.disk());
        let battery = self.battery.get(now, || source.battery());
        // Windows answers for every program's use of the card, which takes
        // longer, and needs two readings first.
        if cfg!(windows) && self.sample > 2 {
            self.gpu.pause = Duration::from_secs(5);
        }
        let gpu = self.gpu.get(now, || source.gpu());
        let thermals = self.thermals.get(now, || source.thermals());
        let thermal_state = source.thermal_state(&thermals);

        let processes = self.processes(now);
        let memory = self.source.memory();
        let groups = groups::group(System::CURRENT, &processes);
        let culprits = groups::culprits(&groups, &memory, &cpu, thermal_state);
        Snapshot {
            at: unix_now_f64(),
            cpu,
            memory,
            network: Network {
                down,
                up,
                interface: Some(traffic.interface).filter(|n| !n.is_empty()),
                address: traffic.address,
            },
            disk: DiskIo { read, write },
            gpu,
            battery,
            thermal_state,
            thermals,
            uptime: system::uptime(),
            processes,
            groups,
            culprits,
        }
    }

    fn processes(&mut self, now: Instant) -> Vec<Process> {
        self.raws.clear();
        self.source.processes(&mut self.raws);
        let elapsed = self.listed.replace(now).map(|at| (now - at).as_secs_f64()).filter(|e| *e > 0.05);
        let mut processes = Vec::new();
        for raw in &self.raws {
            let known = self.known.entry(raw.pid).or_insert_with(|| Known {
                started: raw.started,
                time: raw.time,
                name: raw.name,
                program: None,
                sample: 0,
            });
            if known.started != raw.started || known.name != raw.name {
                if known.started != raw.started {
                    known.time = raw.time;
                }
                (known.started, known.name, known.program) = (raw.started, raw.name, None);
            }
            let used = raw.time.saturating_sub(std::mem::replace(&mut known.time, raw.time));
            known.sample = self.sample;
            let cpu = elapsed.map_or(0.0, |e| used as f64 / 1e9 / e * 100.0);
            if cpu < IDLE && raw.memory < SMALL && !self.show_idle {
                continue;
            }
            let program = known.program.get_or_insert_with(|| {
                let mut program = self.source.program(raw);
                program.bundle = groups::bundle(System::CURRENT, &program.path);
                program.system = stop::is_system(System::CURRENT, &program.name, &program.path);
                Arc::new(program)
            });
            if program.name.is_empty() {
                continue;
            }
            processes.push(Process {
                pid: raw.pid,
                parent: raw.parent,
                started: raw.started,
                program: program.clone(),
                cpu,
                memory: raw.memory,
                threads: raw.threads,
                paused: raw.paused,
            });
        }
        self.known.retain(|_, k| k.sample == self.sample);
        groups::sort(&mut processes);
        processes
    }
}

fn rates(previous: &mut Option<(Instant, Counted)>, now: Instant, counted: Option<Counted>) -> (f64, f64) {
    let Some(counted) = counted else { return (0.0, 0.0) };
    let Some((at, before)) = previous.replace((now, counted)) else { return (0.0, 0.0) };
    let elapsed = (now - at).as_secs_f64();
    (math::rate(before.0, counted.0, elapsed), math::rate(before.1, counted.1, elapsed))
}

/// "Apple M3 Pro", "AMD Ryzen 7 7840U".
pub fn chip() -> Option<String> {
    system::chip()
}

/// The sensors and fans, for a single look or to hold a fan. Holding one
/// needs an administrator.
pub fn fan_control() -> Result<Box<dyn FanControl>> {
    system::fan_control()
}

/// Why there are no temperatures or fans here, or not all of them.
pub fn missing_sensors() -> Option<&'static str> {
    system::missing_sensors()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// A real sample of this computer, whichever it is.
    #[test]
    fn this_computer_can_be_measured() {
        let mut monitor = Monitor::new();
        monitor.sample();
        // Something to see.
        let end = Instant::now() + Duration::from_millis(300);
        let mut sum = 0u64;
        while Instant::now() < end {
            sum = std::hint::black_box(sum.wrapping_add(1));
        }
        let now = monitor.sample();

        // Past the test's capture: what each system answers and what asking
        // costs is worth seeing in every run.
        let mut out = std::io::stderr().lock();
        let _ = writeln!(out, "{} {:?} {:?}", chip().unwrap_or_default(), now.cpu, now.memory);
        let _ = writeln!(out, "{:?} {:?} {:?} gpu {:?}", now.network, now.disk, now.battery, now.gpu);
        let _ = writeln!(out, "{:?} {:?} up {}", now.thermal_state, now.thermals, text::uptime(now.uptime));
        for group in now.groups.iter().take(12) {
            let memory = text::memory(group.memory);
            let _ = writeln!(out, "{:>6.1}% {memory:>9} {} ×{}", group.cpu, group.name, group.processes.len());
        }
        let start = Instant::now();
        (0..20).for_each(|_| drop(monitor.sample()));
        let _ = writeln!(out, "{} processes, {:?} a sample", monitor.raws.len(), start.elapsed() / 20);
        drop(out);

        assert!(!now.cpu.per_core.is_empty() && now.cpu.total > 0.0 && now.cpu.total <= 1.0);
        assert!(now.memory.total > 1 << 28 && now.memory.used > 0 && now.memory.used <= now.memory.total);
        assert!(now.uptime > 0.0);
        assert!(chip().is_some_and(|c| !c.is_empty()));
        let own = now.processes.iter().find(|p| p.pid == std::process::id()).expect("this test is busy");
        assert!(own.cpu > 20.0 && own.memory > 100_000 && !own.can_stop(), "{own:?}");
        assert!(own.program.own && !own.program.path.is_empty() && !own.name().is_empty());
        assert!(now.processes.len() > 1 && now.groups.iter().all(|g| !g.name.is_empty()));
        assert!(now.thermals.sensors.iter().all(|s| thermal::is_plausible(s.celsius)));

        let details = stop::inspect(own);
        assert!(!details.arguments.is_empty() && details.user_seconds.is_some_and(|s| s > 0.0), "{details:?}");
    }

    #[test]
    fn an_app_can_sample_off_its_ui_thread() {
        let mut monitor = Monitor::new();
        std::thread::spawn(move || drop(monitor.sample())).join().unwrap();
    }

    #[test]
    fn slow_things_are_asked_less_often() {
        let mut paced = Paced::every(10);
        let start = Instant::now();
        assert_eq!(paced.get(start, || 1), 1);
        assert_eq!(paced.get(start + Duration::from_secs(9), || 2), 1);
        assert_eq!(paced.get(start + Duration::from_secs(10), || 3), 3);
    }
}
