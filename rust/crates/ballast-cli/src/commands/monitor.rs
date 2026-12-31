use std::io::{IsTerminal, Write};
use std::time::{Duration, Instant};

use ballast_core::monitor::alerts::{Alert, Alerts};
use ballast_core::monitor::groups::{Culprit, Group, Kind, Severity};
use ballast_core::monitor::history::{History, Point, Range};
use ballast_core::monitor::snapshot::{Battery, Pressure, Snapshot};
use ballast_core::monitor::thermal::ThermalLevel;
use ballast_core::monitor::{self, Monitor, text};
use ballast_core::preferences::Preferences;
use ballast_core::{Result, dates, format, platform, sync};
use serde::Serialize;

use crate::interrupt::Interrupt;
use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    /// Keep measuring, every 3 seconds or as often as given (1 at the least)
    #[arg(long, value_name = "SECONDS", num_args = 0..=1, default_missing_value = "3", value_parser = interval)]
    watch: Option<f64>,
    /// Stop after this many samples
    #[arg(long, value_name = "N", requires = "watch", value_parser = clap::value_parser!(u32).range(1..))]
    count: Option<u32>,
    /// How many apps to show
    #[arg(long, value_name = "N", default_value_t = 5)]
    apps: usize,
    /// What was measured before, by the app or with --watch
    #[arg(long, value_name = "RANGE", conflicts_with = "watch", value_parser = range)]
    history: Option<Range>,
}

fn interval(text: &str) -> std::result::Result<f64, String> {
    let seconds: f64 = text.parse().map_err(|_| "not a number of seconds")?;
    // More often than this, the monitor would be what it measures.
    if (1.0..=3600.0).contains(&seconds) { Ok(seconds) } else { Err("from 1 to 3600 seconds".into()) }
}

/// "15m", "1h", "6h", "24h" or "7d".
pub fn range(text: &str) -> std::result::Result<Range, String> {
    let titles = Range::ALL.map(Range::title).join(", ");
    Range::ALL.into_iter().find(|r| r.title() == text).ok_or_else(|| format!("one of {titles}"))
}

#[derive(Serialize)]
struct Answer {
    at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    chip: Option<String>,
    cpu: CpuAnswer,
    memory: MemoryAnswer,
    #[serde(skip_serializing_if = "Option::is_none")]
    gpu_percent: Option<f64>,
    network: NetworkAnswer,
    disk: DiskAnswer,
    #[serde(skip_serializing_if = "Option::is_none")]
    battery: Option<BatteryAnswer>,
    thermal_state: ThermalLevel,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_celsius: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gpu_celsius: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    storage_celsius: Option<f64>,
    fan_rpm: Vec<i64>,
    uptime_seconds: u64,
    apps: Vec<App>,
    slowed_by: Vec<SlowedBy>,
    /// Load that has lasted, said once and then not again for 15 minutes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    alerts: Vec<Alert>,
}

#[derive(Serialize)]
struct CpuAnswer {
    percent: f64,
    user_percent: f64,
    system_percent: f64,
    per_core_percent: Vec<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    load: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    performance_cores: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    efficiency_cores: Option<usize>,
}

#[derive(Serialize)]
struct MemoryAnswer {
    total_bytes: u64,
    used_bytes: u64,
    used: String,
    percent: i64,
    app_bytes: u64,
    wired_bytes: u64,
    compressed_bytes: u64,
    cached_bytes: u64,
    swap_used_bytes: u64,
    swap_total_bytes: u64,
    pressure: Pressure,
}

#[derive(Serialize)]
struct NetworkAnswer {
    down_bytes_per_second: u64,
    up_bytes_per_second: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    interface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
}

#[derive(Serialize)]
struct DiskAnswer {
    read_bytes_per_second: u64,
    write_bytes_per_second: u64,
}

#[derive(Serialize)]
struct BatteryAnswer {
    percent: i64,
    charging: bool,
    plugged_in: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    minutes_left: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cycles: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    health_percent: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    celsius: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    watts: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    adapter_watts: Option<i64>,
}

#[derive(Serialize)]
pub struct App {
    name: String,
    pid: u32,
    processes: usize,
    cpu_percent: f64,
    memory_bytes: u64,
    memory: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    rosetta: bool,
    /// Whether `top` offers to quit it, to a person at a terminal.
    can_quit: bool,
}

#[derive(Serialize)]
struct SlowedBy {
    app: String,
    severity: Severity,
    kind: Kind,
    summary: String,
}

/// One decimal is as much as a sample can say.
pub fn rounded(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn percent(share: f64) -> f64 {
    rounded(share * 100.0)
}

impl App {
    pub fn new(group: &Group) -> Self {
        Self {
            name: group.name.clone(),
            pid: group.primary,
            processes: group.processes.len(),
            cpu_percent: rounded(group.cpu),
            memory_bytes: group.memory,
            memory: text::memory(group.memory),
            rosetta: group.processes.iter().any(|p| p.program.translated),
            can_quit: group.can_stop,
        }
    }

    pub fn line(&self) -> String {
        let count = if self.processes > 1 { format!(" ×{}", self.processes) } else { String::new() };
        let rosetta = if self.rosetta { " (Rosetta)" } else { "" };
        format!("{:>6.1}%  {:>8}  {:>7}  {}{count}{rosetta}", self.cpu_percent, self.memory, self.pid, self.name)
    }
}

/// The columns of `App::line`.
pub const APP_COLUMNS: &str = "    CPU    memory      PID  app";

impl Answer {
    fn new(s: &Snapshot, apps: usize, alerts: Vec<Alert>) -> Self {
        let kinds = (s.cpu.performance_cores > 0 && s.cpu.efficiency_cores > 0)
            .then_some((s.cpu.performance_cores, s.cpu.efficiency_cores));
        let slowed_by = |c: &Culprit| SlowedBy {
            app: c.group.name.clone(),
            severity: c.severity,
            kind: c.kind,
            summary: c.summary.clone(),
        };
        Self {
            at: dates::to_iso(s.at as i64),
            chip: None,
            cpu: CpuAnswer {
                percent: percent(s.cpu.total),
                user_percent: percent(s.cpu.user),
                system_percent: percent(s.cpu.system),
                per_core_percent: s.cpu.per_core.iter().map(|c| percent(*c)).collect(),
                load: s.cpu.load.map(|l| l.map(|n| (n * 100.0).round() / 100.0)),
                performance_cores: kinds.map(|k| k.0),
                efficiency_cores: kinds.map(|k| k.1),
            },
            memory: MemoryAnswer {
                total_bytes: s.memory.total,
                used_bytes: s.memory.used,
                used: text::memory(s.memory.used),
                percent: s.memory.percent(),
                app_bytes: s.memory.app,
                wired_bytes: s.memory.wired,
                compressed_bytes: s.memory.compressed,
                cached_bytes: s.memory.cached,
                swap_used_bytes: s.memory.swap_used,
                swap_total_bytes: s.memory.swap_total,
                pressure: s.memory.pressure,
            },
            gpu_percent: s.gpu.map(percent),
            network: NetworkAnswer {
                down_bytes_per_second: s.network.down as u64,
                up_bytes_per_second: s.network.up as u64,
                interface: s.network.interface.clone(),
                address: s.network.address.clone(),
            },
            disk: DiskAnswer { read_bytes_per_second: s.disk.read as u64, write_bytes_per_second: s.disk.write as u64 },
            battery: s.battery.map(|b| BatteryAnswer {
                percent: b.percent,
                charging: b.charging,
                plugged_in: b.plugged_in,
                minutes_left: b.minutes_left,
                cycles: b.cycles,
                health_percent: b.health,
                celsius: b.celsius.map(rounded),
                watts: b.watts.map(rounded),
                adapter_watts: b.adapter_watts,
            }),
            thermal_state: s.thermal_state,
            cpu_celsius: s.thermals.cpu().map(rounded),
            gpu_celsius: s.thermals.gpu().map(rounded),
            storage_celsius: s.thermals.storage().map(rounded),
            fan_rpm: s.thermals.fans.iter().map(|f| f.rpm).collect(),
            uptime_seconds: s.uptime as u64,
            apps: s.groups.iter().take(apps).map(App::new).collect(),
            slowed_by: s.culprits.iter().map(slowed_by).collect(),
            alerts,
        }
    }
}

/// For people: a few lines that stay the same height.
fn lines(s: &Snapshot, apps: usize) -> Vec<String> {
    let whole = |share: f64| format!("{:>4.0}%", share * 100.0);
    let load = s.cpu.load.map_or(String::new(), |l| format!("  load {:.2} {:.2} {:.2}", l[0], l[1], l[2]));
    let split = format!("user {:.0}%, system {:.0}%", s.cpu.user * 100.0, s.cpu.system * 100.0);
    let mut lines = vec![format!("CPU     {}  {}  {split}{load}", whole(s.cpu.total), bars(&s.cpu.per_core))];
    let memory = &s.memory;
    let swap =
        if memory.swap_used > 0 { format!(", {} swapped", text::memory(memory.swap_used)) } else { String::new() };
    lines.push(format!(
        "Memory  {}  {} of {}{swap}  pressure {}",
        whole(memory.used_share()),
        text::memory(memory.used),
        text::memory(memory.total),
        memory.pressure.title().to_lowercase()
    ));
    lines.extend(s.gpu.map(|gpu| format!("GPU     {}", whole(gpu))));
    lines.push(format!("Disk     read {}  write {}", text::rate(s.disk.read), text::rate(s.disk.write)));
    let interface = s.network.interface.iter().chain(&s.network.address).cloned().collect::<Vec<_>>().join(" ");
    lines.push(format!("Network  down {}  up {}  {interface}", text::rate(s.network.down), text::rate(s.network.up)));
    lines.extend(s.battery.as_ref().map(battery));
    let degrees = [("CPU", s.thermals.cpu()), ("GPU", s.thermals.gpu()), ("disk", s.thermals.storage())];
    let mut heat: Vec<String> =
        degrees.iter().filter_map(|(name, c)| Some(format!("{name} {:.0} °C", (*c)?))).collect();
    heat.extend(s.thermals.fastest_fan().map(|rpm| format!("fans {} RPM", format::count(rpm))));
    if !heat.is_empty() || s.thermal_state != ThermalLevel::Nominal {
        lines.push(format!("Heat     {}  {}", s.thermal_state.title().to_lowercase(), heat.join("  ")));
    }
    lines.push(APP_COLUMNS.into());
    lines.extend(s.groups.iter().take(apps).map(|g| App::new(g).line()));
    lines
}

fn battery(b: &Battery) -> String {
    let state = if b.charging {
        "charging"
    } else if b.plugged_in {
        "plugged in"
    } else {
        "on battery"
    };
    let left = b.minutes_left.map_or(String::new(), |m| format!(", {} left", text::uptime(m as f64 * 60.0)));
    let watts = b.watts.map_or(String::new(), |w| format!(", {w:+.1} W"));
    let health = b.health.map_or(String::new(), |h| format!(", health {h}%"));
    format!("Battery {:>4}%  {state}{left}{watts}{health}", b.percent)
}

/// One block for each core, as high as it's busy.
fn bars(shares: &[f64]) -> String {
    const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    shares.iter().map(|s| BLOCKS[((s * 8.0) as usize).min(7)]).collect()
}

fn slowed(culprits: &[Culprit]) -> Option<String> {
    let apps: Vec<String> = culprits.iter().map(|c| format!("{} ({})", c.group.name, c.summary)).collect();
    (!apps.is_empty()).then(|| format!("Slowing it down: {}", apps.join(", ")))
}

/// Rates need two looks, a second apart. `show_idle` lists every process.
pub fn measured(show_idle: bool) -> Snapshot {
    let mut monitor = Monitor::new();
    monitor.show_idle = show_idle;
    monitor.sample();
    std::thread::sleep(Duration::from_secs(1));
    monitor.sample()
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if let Some(range) = options.history {
        return past(range, output);
    }
    if let Some(seconds) = options.watch {
        return watch(Duration::from_secs_f64(seconds), options, output);
    }
    let now = measured(false);
    let chip = monitor::chip();
    let answer = Answer { chip, ..Answer::new(&now, options.apps, Vec::new()) };
    output.show(&answer, |a| {
        println!("{}  up {}", a.chip.as_deref().unwrap_or("Computer"), text::uptime(now.uptime));
        for line in lines(&now, options.apps).into_iter().chain(slowed(&now.culprits)) {
            println!("{line}");
        }
    })
}

fn watch(interval: Duration, options: &Options, output: &Output) -> Result<()> {
    // The history is a file in the home folder.
    platform::check_account()?;
    let preferences = Preferences::load()?;
    let interrupt = Interrupt::catch();
    let mut monitor = Monitor::new();
    let mut alerts = Alerts::default();
    let mut history = History::default();
    let mut screen = Screen { shown: 0, in_place: !output.json && std::io::stdout().is_terminal() };
    let mut left = options.count;
    let mut told = false;
    // The first look is only what the others are compared with.
    monitor.sample();
    let mut next = Instant::now() + Duration::from_secs(1);
    while left != Some(0) && !interrupt.wait(next.saturating_duration_since(Instant::now())) {
        // After a pause of any kind, go on from here instead of catching up.
        next = (next + interval).max(Instant::now());
        let now = monitor.sample();
        let said = alerts.evaluate(&now, &preferences);
        if let Err(error) = history.record(&now)
            && !std::mem::replace(&mut told, true)
        {
            eprintln!("The history can't be saved: {error}");
            screen.shown = 0;
        }
        if output.json {
            output.line(&Answer::new(&now, options.apps, said))?;
        } else {
            screen.show(&lines(&now, options.apps), slowed(&now.culprits), &said)?;
        }
        left = left.map(|n| n - 1);
    }
    history.flush()
}

/// The same few lines, written over each other where that's possible.
struct Screen {
    shown: usize,
    in_place: bool,
}

impl Screen {
    fn show(&mut self, lines: &[String], slowed: Option<String>, alerts: &[Alert]) -> Result<()> {
        let mut text = String::new();
        if self.in_place {
            // Up to where it began. Long lines are cut rather than wrapped,
            // which would make them two.
            if self.shown > 0 {
                text += &format!("\x1b[{}A\r", self.shown);
            }
            text += "\x1b[?7l\x1b[J";
        } else if self.shown > 0 {
            text += "\n";
        }
        // Alerts stay above what changes.
        for alert in alerts {
            text += &format!("{}: {}\n", alert.title, alert.body);
        }
        for line in lines.iter().chain(&slowed) {
            text += line;
            text += "\n";
        }
        if self.in_place {
            text += "\x1b[?7h";
        }
        self.shown = lines.len() + usize::from(slowed.is_some());
        let mut out = std::io::stdout().lock();
        out.write_all(text.as_bytes())?;
        Ok(out.flush()?)
    }
}

#[derive(Serialize)]
struct Past {
    at: String,
    cpu_percent: f64,
    memory_percent: f64,
    memory_used_bytes: i64,
    swap_used_bytes: i64,
    pressure: Pressure,
    down_bytes_per_second: u64,
    up_bytes_per_second: u64,
    read_bytes_per_second: u64,
    write_bytes_per_second: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    battery_percent: Option<i64>,
    thermal_state: ThermalLevel,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_celsius: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fan_rpm: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_app: Option<String>,
}

impl Past {
    fn new(p: Point) -> Self {
        Self {
            at: dates::to_iso(p.at),
            cpu_percent: percent(p.cpu),
            memory_percent: percent(p.memory_share),
            memory_used_bytes: p.memory_used,
            swap_used_bytes: p.swap_used,
            pressure: p.pressure,
            down_bytes_per_second: p.down as u64,
            up_bytes_per_second: p.up as u64,
            read_bytes_per_second: p.disk_read as u64,
            write_bytes_per_second: p.disk_write as u64,
            battery_percent: p.battery,
            thermal_state: p.thermal,
            cpu_celsius: p.cpu_celsius.map(rounded),
            fan_rpm: p.fan_rpm,
            top_app: p.top_app,
        }
    }
}

#[derive(Serialize)]
struct Pasts {
    range: &'static str,
    points: Vec<Past>,
}

fn past(range: Range, output: &Output) -> Result<()> {
    let most = if output.json { 140 } else { 24 };
    let points = History::default().points(range, most, sync::unix_now())?;
    let times: Vec<i64> = points.iter().map(|p| p.at).collect();
    let answer = Pasts { range: range.title(), points: points.into_iter().map(Past::new).collect() };
    output.show(&answer, |a| {
        if a.points.is_empty() {
            println!("Nothing was measured in the last {}. `ballast monitor --watch` keeps a history.", a.range);
            return;
        }
        for (point, at) in a.points.iter().zip(times) {
            println!(
                "{:>14}  CPU {:>3.0}%  memory {:>3.0}%  {}",
                dates::ago(at),
                point.cpu_percent,
                point.memory_percent,
                point.top_app.as_deref().unwrap_or("")
            );
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_and_ranges_have_limits() {
        assert_eq!((interval("1"), interval("2.5")), (Ok(1.0), Ok(2.5)));
        assert!(["0.2", "0", "-1", "NaN", "9999", "x"].iter().all(|t| interval(t).is_err()));
        assert_eq!(range("24h"), Ok(Range::Day));
        assert!(range("1y").is_err());
    }

    #[test]
    fn cores_are_drawn_as_high_as_they_are_busy() {
        assert_eq!(bars(&[0.0, 0.5, 0.99, 1.0]), "▁▅██");
    }

    #[test]
    fn a_snapshot_is_one_line_of_json() {
        let json = serde_json::to_value(Answer::new(&Snapshot::default(), 5, Vec::new())).unwrap();
        assert_eq!(json["thermal_state"], "nominal");
        assert!(json.get("battery").is_none() && json.get("alerts").is_none());
        assert!(!json.to_string().contains('\n'));
    }
}
