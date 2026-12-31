//! What one sample holds.

use std::sync::Arc;

use serde::Serialize;

use super::groups::{Culprit, Group};
use super::thermal::{ThermalLevel, Thermals};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// Seconds since 1970.
    pub at: f64,
    pub cpu: Cpu,
    pub memory: Memory,
    pub network: Network,
    pub disk: DiskIo,
    /// 0...1, where the driver says.
    pub gpu: Option<f64>,
    pub battery: Option<Battery>,
    pub thermal_state: ThermalLevel,
    pub thermals: Thermals,
    /// Seconds.
    pub uptime: f64,
    /// Those that use anything worth showing, the busiest first.
    pub processes: Vec<Process>,
    /// The same rolled up into their apps.
    pub groups: Vec<Group>,
    /// What slows the computer down right now, three at most.
    pub culprits: Vec<Culprit>,
}

/// Shares of all cores' time, 0...1.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cpu {
    pub total: f64,
    pub user: f64,
    pub system: f64,
    pub per_core: Vec<f64>,
    /// Over 1, 5 and 15 minutes. Windows has none.
    pub load: Option<[f64; 3]>,
    /// Both 0 where all cores are alike.
    pub performance_cores: usize,
    pub efficiency_cores: usize,
}

impl Cpu {
    pub fn percent(&self) -> i64 {
        percent(self.total)
    }
}

pub(crate) fn percent(share: f64) -> i64 {
    (share.clamp(0.0, 1.0) * 100.0).round() as i64
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Pressure {
    #[default]
    Normal = 1,
    Warning = 2,
    Critical = 4,
}

impl Pressure {
    /// From the numbers the kernel uses, which are also those in the history.
    pub fn from_level(level: i64) -> Self {
        match level {
            4.. => Self::Critical,
            2..=3 => Self::Warning,
            _ => Self::Normal,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Warning => "Warning",
            Self::Critical => "Critical",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Memory {
    pub total: u64,
    /// What can't be had without taking it from something.
    pub used: u64,
    pub app: u64,
    /// The kernel's own.
    pub wired: u64,
    pub compressed: u64,
    pub cached: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub pressure: Pressure,
}

impl Memory {
    pub fn used_share(&self) -> f64 {
        if self.total > 0 { (self.used as f64 / self.total as f64).clamp(0.0, 1.0) } else { 0.0 }
    }
    pub fn percent(&self) -> i64 {
        percent(self.used_share())
    }
}

/// Bytes a second.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Network {
    pub down: f64,
    pub up: f64,
    pub interface: Option<String>,
    pub address: Option<String>,
}

/// Bytes a second.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskIo {
    pub read: f64,
    pub write: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Battery {
    pub percent: i64,
    pub charging: bool,
    pub plugged_in: bool,
    /// Until full or empty.
    pub minutes_left: Option<i64>,
    pub cycles: Option<i64>,
    /// What it still holds of what it was made for.
    pub health: Option<i64>,
    pub celsius: Option<f64>,
    /// Into the battery; negative while it drains.
    pub watts: Option<f64>,
    pub adapter_watts: Option<i64>,
}

/// What doesn't change while a process runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub path: String,
    /// The app it's part of: the bundle on macOS, the app's folder elsewhere.
    pub bundle: Option<String>,
    /// Started by this account.
    pub own: bool,
    /// Part of the operating system.
    pub system: bool,
    /// An Intel program on an Apple silicon Mac, run by Rosetta.
    pub translated: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// Tells it from a later process with the same number.
    pub started: u64,
    pub program: Arc<Program>,
    /// Of one core, so it can be over 100.
    pub cpu: f64,
    pub memory: u64,
    pub threads: u32,
    pub paused: bool,
}

impl Process {
    pub fn name(&self) -> &str {
        &self.program.name
    }

    /// Whether Ballast offers to stop it: never another account's, never
    /// the system's, and not itself.
    pub fn can_stop(&self) -> bool {
        self.pid > 1 && self.pid != std::process::id() && self.program.own && !self.program.system
    }
}
