//! Linux: /proc and /sys, from files that stay open between samples.

use std::fmt::Write;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

use super::math::Ticks;
use super::snapshot::{Battery, Memory, Pressure, Program};
use super::sysfs::{self, Gpu, Hwmon};
use super::thermal::{FanControl, ThermalLevel, Thermals};
use super::{Counted, Details, Raw, Traffic, procfs, unix};
use crate::paths;

/// A file whose content is made up anew at every read.
struct Live(Option<File>);

impl Live {
    fn open(path: &str) -> Self {
        Self(File::open(path).ok())
    }

    fn read<'a>(&self, buffer: &'a mut Vec<u8>) -> Option<&'a str> {
        let file = self.0.as_ref()?;
        let mut length = 0;
        loop {
            if buffer.len() < length + 1024 {
                buffer.resize(length + 4096, 0);
            }
            match file.read_at(&mut buffer[length..], length as u64).ok()? {
                0 => break,
                count => length += count,
            }
        }
        std::str::from_utf8(&buffer[..length]).ok()
    }
}

pub(super) struct Source {
    stat: Live,
    meminfo: Live,
    stalls: Live,
    network: Live,
    disks: Live,
    addresses: unix::Addresses,
    gpu: Option<Gpu>,
    hwmon: Hwmon,
    buffer: Vec<u8>,
    path: String,
    page: u64,
    ticks: u64,
    own: u32,
}

impl Source {
    pub fn new() -> Self {
        // SAFETY: plain numbers in and out.
        let (page, ticks, own) =
            unsafe { (libc::sysconf(libc::_SC_PAGESIZE), libc::sysconf(libc::_SC_CLK_TCK), libc::getuid()) };
        Self {
            stat: Live::open("/proc/stat"),
            meminfo: Live::open("/proc/meminfo"),
            stalls: Live::open("/proc/pressure/memory"),
            network: Live::open("/proc/net/dev"),
            disks: Live::open("/proc/diskstats"),
            addresses: unix::Addresses::default(),
            gpu: Gpu::find(Path::new("/sys/class/drm")),
            hwmon: Hwmon::find(Path::new(HWMON), false),
            buffer: Vec::new(),
            path: String::new(),
            page: page.max(1) as u64,
            ticks: ticks.max(1) as u64,
            own,
        }
    }

    pub fn cores(&mut self, cores: &mut Vec<Ticks>) {
        cores.clear();
        if let Some(text) = self.stat.read(&mut self.buffer) {
            procfs::cores(text, cores);
        }
    }

    pub fn memory(&mut self) -> Memory {
        let mut memory = self.meminfo.read(&mut self.buffer).map(procfs::memory).unwrap_or_default();
        memory.pressure = match self.stalls.read(&mut self.buffer) {
            _ if memory.total == 0 => Pressure::Normal,
            stalls => procfs::pressure(stalls, &memory),
        };
        memory
    }

    pub fn network(&mut self) -> Traffic {
        let mut traffic = Traffic::default();
        for (name, received, sent) in self.network.read(&mut self.buffer).into_iter().flat_map(procfs::interfaces) {
            traffic.add(name, received, sent);
        }
        self.addresses.describe(&mut traffic);
        traffic
    }

    pub fn disk(&mut self) -> Option<Counted> {
        let text = self.disks.read(&mut self.buffer)?;
        Some(procfs::disks(text).fold((0, 0), |sum, (_, read, written)| (sum.0 + read, sum.1 + written)))
    }

    pub fn gpu(&mut self) -> Option<f64> {
        self.gpu.as_mut()?.load()
    }

    pub fn battery(&mut self) -> Option<Battery> {
        sysfs::battery(Path::new("/sys/class/power_supply"))
    }

    pub fn thermals(&mut self) -> Thermals {
        self.hwmon.read()
    }

    pub fn thermal_state(&mut self, thermals: &Thermals) -> ThermalLevel {
        thermals.level()
    }

    fn read_process(&mut self, pid: u32, file: &str) -> Option<&str> {
        self.path.clear();
        let _ = write!(self.path, "/proc/{pid}/{file}");
        self.buffer.resize(4096, 0);
        let length = File::open(&self.path).ok()?.read(&mut self.buffer).ok()?;
        // A name can be cut in the middle of a character, or be no text.
        let text = &mut self.buffer[..length];
        if std::str::from_utf8(text).is_err() {
            text.iter_mut().filter(|b| !b.is_ascii()).for_each(|b| *b = b'?');
        }
        std::str::from_utf8(&self.buffer[..length]).ok()
    }

    pub fn processes(&mut self, found: &mut Vec<Raw>) {
        for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            let (page, ticks) = (self.page, self.ticks);
            let Some(stat) = self.read_process(pid, "stat").and_then(procfs::stat).filter(|s| !s.is_kernel) else {
                continue;
            };
            let mut raw = Raw {
                pid,
                parent: stat.parent,
                started: stat.started,
                time: (stat.user + stat.system) * (1_000_000_000 / ticks),
                memory: stat.resident_pages * page,
                threads: stat.threads,
                paused: matches!(stat.state, b'T' | b't'),
                ..Raw::default()
            };
            raw.set_name(stat.name.as_bytes());
            // The rest is too small for the difference to matter.
            if raw.memory >= super::SMALL
                && let Some(pages) = self.read_process(pid, "statm").and_then(procfs::private_pages)
            {
                raw.memory = pages * page;
            }
            found.push(raw);
        }
    }

    pub fn program(&mut self, raw: &Raw) -> Program {
        let folder = format!("/proc/{}", raw.pid);
        let path = std::fs::read_link(format!("{folder}/exe")).ok().and_then(|p| p.into_os_string().into_string().ok());
        let path = path.unwrap_or_default().trim_end_matches(" (deleted)").to_owned();
        let own = std::fs::metadata(&folder).is_ok_and(|m| m.uid() == self.own);
        // The kernel cuts names at 15 characters.
        let (name, file) = (raw.name(), paths::name(&path));
        let is_cut = name.len() == 15 && file.starts_with(&name);
        Program {
            name: if name.is_empty() || is_cut { file.to_owned() } else { name },
            path,
            own,
            ..Program::default()
        }
    }
}

const HWMON: &str = "/sys/class/hwmon";

/// For a single look, or for holding fans.
pub(super) fn fan_control() -> crate::Result<Box<dyn FanControl>> {
    Ok(Box::new(Hwmon::find(Path::new(HWMON), true)))
}

pub(super) fn missing_sensors() -> Option<&'static str> {
    sysfs::is_empty(Path::new(HWMON))
        .then_some("The kernel reports no sensors here. Virtual machines have none; on other computers `sensors-detect` finds the driver.")
}

pub(super) fn uptime() -> f64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: the struct outlives the call.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) };
    time.tv_sec as f64 + time.tv_nsec as f64 / 1e9
}

pub(super) use unix::load;

pub(super) fn core_kinds() -> (usize, usize) {
    sysfs::core_kinds(Path::new("/sys/devices"))
}

pub(super) fn chip() -> Option<String> {
    let text = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    let named = |key: &str| {
        let line = text.lines().find(|l| l.starts_with(key))?;
        Some(line.split_once(':')?.1.trim().to_owned())
    };
    // Boards name themselves elsewhere.
    named("model name").or_else(|| named("Model")).or_else(|| {
        let model = std::fs::read_to_string("/proc/device-tree/model").ok()?;
        Some(model.trim_end_matches('\0').to_owned())
    })
}

fn stat_of(pid: u32) -> Option<String> {
    let bytes = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub(super) fn started(pid: u32) -> Option<u64> {
    let text = stat_of(pid)?;
    // A zombie has ended; only its parent hasn't noticed.
    procfs::stat(&text).filter(|s| s.state != b'Z').map(|s| s.started)
}

pub(super) use unix::signal;

pub(super) fn details(pid: u32) -> Details {
    // SAFETY: a plain number.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    let text = stat_of(pid);
    let times = text.as_deref().and_then(procfs::stat).map(|s| (s.user as f64 / ticks, s.system as f64 / ticks));
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    Details {
        arguments: unix::arguments(&line, usize::MAX),
        open_files: std::fs::read_dir(format!("/proc/{pid}/fd")).ok().map(Iterator::count),
        user_seconds: times.map(|t| t.0),
        system_seconds: times.map(|t| t.1),
    }
}
