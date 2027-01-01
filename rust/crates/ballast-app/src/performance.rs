//! The Performance page's figures: what it says about now, which apps it
//! lists, and the last minutes of each reading.

use std::collections::VecDeque;

use ballast_core::monitor::groups::Group;
use ballast_core::monitor::history::History;
use ballast_core::monitor::snapshot::{Battery, Cpu, Memory, Pressure, Snapshot};
use ballast_core::monitor::stop::{self, Action};
use ballast_core::monitor::thermal::{Fan, Sensor};
use ballast_core::monitor::{Monitor, text as words};
use ballast_core::{Result, format};

use crate::text::{self, plural};

pub const TITLE: &str = "Performance";
pub const WATCHING: &str = "Measured every two seconds, only while you're looking.";
pub const PAUSED: &str = "Paused while another window is in front.";
pub const MEASURING: &str = "Measuring…";
pub const CULPRITS: &str = "Slowing it down";
pub const CORES: &str = "Each core";
pub const APPS: &str = "Apps";
pub const HEAT: &str = "Temperatures and fans";
pub const NO_HEAT: &str = "This computer reports no temperatures or fans.";
pub const HOLD: &str = "Fans follow the temperature. The ballast command can hold one for as long as it runs:";

/// Measures, and notes it in the history the command line reads too: that's
/// how load that lasts is told from a spike. It writes once in a while.
pub struct Watch {
    monitor: Monitor,
    history: History,
}

impl Default for Watch {
    fn default() -> Self {
        Self { monitor: Monitor::new(), history: History::default() }
    }
}

impl Watch {
    /// The first one has nothing to compare with, and isn't worth a note.
    pub fn sample(&mut self, notes: bool) -> Snapshot {
        let now = self.monitor.sample();
        if notes {
            // Without a history the figures are as good.
            let _ = self.history.record(&now);
        }
        now
    }

    /// Writes what waits. Nobody is looking any more.
    pub fn save(&mut self) {
        let _ = self.history.flush();
    }
}

/// One of the small figures: "Disk", "4.2 MB/s read", "1 MB/s written".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Figure {
    pub name: &'static str,
    pub value: String,
    pub note: String,
}

pub fn figures(now: &Snapshot) -> Vec<Figure> {
    let figure = |name, value, note| Figure { name, value, note };
    let rate = |value, what| format!("{} {what}", words::rate(value));
    let (memory, network, disk) = (&now.memory, &now.network, &now.disk);
    let mut all = vec![
        figure("Disk", rate(disk.read, "read"), rate(disk.write, "written")),
        figure("Network", rate(network.down, "down"), rate(network.up, "up")),
    ];
    if memory.swap_total > 0 {
        all.push(figure("Swap", words::memory(memory.swap_used), format!("of {}", words::memory(memory.swap_total))));
    }
    if let Some(gpu) = now.gpu {
        all.push(figure("Graphics", format!("{:.0}%", gpu * 100.), String::new()));
    }
    if let Some(celsius) = now.thermals.cpu() {
        all.push(figure("Processor heat", format!("{celsius:.0} °C"), String::new()));
    }
    if let Some(battery) = now.battery {
        all.push(figure("Battery", format!("{}%", battery.percent), charge(&battery)));
    }
    all.push(figure("Running for", words::uptime(now.uptime), String::new()));
    all
}

fn charge(battery: &Battery) -> String {
    match (battery.charging, battery.plugged_in, battery.minutes_left) {
        (true, ..) => "charging".into(),
        (_, true, _) => "plugged in".into(),
        (.., Some(minutes)) => format!("{} left", words::uptime(minutes as f64 * 60.)),
        _ => "on battery".into(),
    }
}

/// Under the processor's figure.
pub fn cores(cpu: &Cpu) -> String {
    let cores = plural(cpu.per_core.len(), "core");
    cpu.load.map_or(cores.clone(), |[one, ..]| format!("{cores} · load {one:.1}"))
}

/// Under the memory's figure.
pub fn used(memory: &Memory) -> String {
    let used = format!("{} of {}", words::memory(memory.used), words::memory(memory.total));
    match memory.pressure {
        Pressure::Normal => used,
        other => format!("{used} · pressure {}", other.title().to_lowercase()),
    }
}

/// The question before an app is ended, and what its button is called.
pub fn question(group: &Group, action: Action) -> (String, Vec<String>, String) {
    let name = &group.name;
    let program = group.processes.iter().find(|p| p.pid == group.primary).map(|p| text::path(&p.program.path));
    // Several can have one name.
    let which = format!("{} · process {}", program.unwrap_or_default(), group.primary);
    if action == Action::Force {
        let text = "It ends at once, and what isn't saved in it is lost.";
        (format!("Force {name} to quit?"), vec![text.into(), which], "Force Quit".into())
    } else {
        let text = "It's asked to close, so it can save first. If it doesn't close, you can force it.";
        (format!("Quit {name}?"), vec![text.into(), which], "Quit".into())
    }
}

pub fn end(group: &Group, action: Action) -> Result<()> {
    stop::act_all(&stop::targets(group), action)
}

/// Two minutes, at a reading every two seconds.
const KEPT: usize = 60;

/// The last readings of the processor and the memory, each 0 to 1.
#[derive(Debug, Clone, Default)]
pub struct Trail {
    pub cpu: VecDeque<f32>,
    pub memory: VecDeque<f32>,
}

impl Trail {
    pub fn add(&mut self, snapshot: &Snapshot) {
        let cpu = snapshot.cpu.total as f32;
        for (list, value) in [(&mut self.cpu, cpu), (&mut self.memory, snapshot.memory.used_share() as f32)] {
            if list.len() == KEPT {
                list.pop_front();
            }
            list.push_back(value.clamp(0., 1.));
        }
    }
}

/// Where a trail's points go in a box this big, the newest at the right end.
pub fn points(trail: &VecDeque<f32>, width: f32, height: f32) -> Vec<(f32, f32)> {
    let step = width / (KEPT - 1) as f32;
    let start = width - step * trail.len().saturating_sub(1) as f32;
    trail.iter().enumerate().map(|(i, v)| (start + step * i as f32, height * (1. - v))).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Processor,
    Memory,
}

/// The apps that use the most, as places in the snapshot, and how many there
/// are besides. `find` is part of a name or of a path, or a process's number.
pub fn busiest(groups: &[Group], sort: Sort, find: &str, count: usize) -> (Vec<usize>, usize) {
    let find = find.trim().to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&find);
    let is_it = |group: &Group| {
        find.is_empty()
            || has(&group.name)
            || group.processes.iter().any(|p| has(p.name()) || has(&p.program.path) || p.pid.to_string() == find)
    };
    let mut order: Vec<usize> = (0..groups.len()).filter(|i| is_it(&groups[*i])).collect();
    if sort == Sort::Memory {
        order.sort_by_key(|i| std::cmp::Reverse(groups[*i].memory));
    }
    let more = order.len().saturating_sub(count);
    order.truncate(count);
    (order, more)
}

/// Under the title of the list.
pub fn listed(shown: usize, more: usize, find: &str) -> String {
    match (shown, find.trim()) {
        (0, "") => MEASURING.into(),
        (0, find) => format!("Nothing that runs is called \u{201c}{find}\u{201d}."),
        _ if more > 0 => format!("The {shown} busiest, with their helpers. 100% is one core."),
        (_, "") => "With their helpers. 100% is one core.".into(),
        _ => format!("{} found. 100% is one core.", plural(shown, "app")),
    }
}

/// Next to a sensor: what it's on, and when that gets too hot.
pub fn sensor(sensor: &Sensor) -> String {
    let limit = sensor.limit.map_or(String::new(), |limit| format!(", critical at {limit:.0} °C"));
    format!("{}{limit}", sensor.group.title())
}

/// "held at 1,200 RPM, 600 to 2,400", or "automatic".
pub fn mode(fan: &Fan) -> String {
    let duty = fan.duty.map_or(String::new(), |d| format!(", driven at {d}%"));
    let range = if fan.max_rpm > 1 {
        format!(", {} to {} RPM", format::count(fan.min_rpm), format::count(fan.max_rpm))
    } else {
        String::new()
    };
    format!("{}{duty}{range}", if fan.manual { "held" } else { "automatic" })
}

/// The line that holds a fan, where there's one that can be held.
pub fn hold_command(fans: &[Fan]) -> Option<String> {
    let fan = fans.iter().find(|f| f.can_set)?;
    Some(format!("sudo ballast fans --hold balanced --fan {}", fan.index + 1))
}

#[cfg(test)]
mod tests {
    use ballast_core::monitor::snapshot::{Process, Program};

    use super::*;

    #[test]
    fn only_a_fan_that_can_be_held_offers_the_command() {
        let fan = |index, can_set| Fan { index, can_set, max_rpm: 2400, duty: Some(40), ..Fan::default() };
        assert_eq!(hold_command(&[fan(0, false)]), None);
        assert_eq!(hold_command(&[fan(0, false), fan(1, true)]).unwrap(), "sudo ballast fans --hold balanced --fan 2");
        assert_eq!(mode(&fan(0, true)), "automatic, driven at 40%, 0 to 2,400 RPM");
    }

    #[test]
    fn a_trail_ends_at_the_right_and_stays_short() {
        let mut trail = Trail::default();
        let mut snapshot = Snapshot::default();
        for i in 0..KEPT + 5 {
            snapshot.cpu.total = i as f64;
            trail.add(&snapshot);
        }
        assert_eq!((trail.cpu.len(), trail.cpu[0]), (KEPT, 1.));
        let line = points(&VecDeque::from([0., 1.]), 59., 10.);
        assert_eq!(line, [(58., 10.), (59., 0.)]);
        assert!(points(&VecDeque::new(), 59., 10.).is_empty());
    }

    #[test]
    fn apps_are_listed_by_what_was_asked_for() {
        let group = |name: &str, cpu: f64, memory: u64| Group { name: name.into(), cpu, memory, ..Group::default() };
        let groups = [group("Files", 9., 1), group("rustc", 5., 7), group("files-sync", 1., 3)];
        assert_eq!(busiest(&groups, Sort::Processor, "", 2), (vec![0, 1], 1));
        assert_eq!(busiest(&groups, Sort::Memory, "", 9), (vec![1, 2, 0], 0));
        assert_eq!(busiest(&groups, Sort::Memory, " FILE ", 9), (vec![2, 0], 0));
        assert_eq!(listed(0, 0, "emacs"), "Nothing that runs is called “emacs”.");
    }

    #[test]
    fn an_app_is_found_by_a_process_and_named_by_it() {
        let program = Program { name: "helper".into(), path: "/opt/Mail/helper".into(), ..Program::default() };
        let process = Process { pid: 4_210, program: program.into(), ..Process::default() };
        let group = Group { name: "Mail".into(), primary: 4_210, processes: vec![process], ..Group::default() };
        for (find, is_found) in [("4210", true), ("421", false), ("opt/mail", true), ("HELP", true), ("x", false)] {
            let found = busiest(std::slice::from_ref(&group), Sort::Processor, find, 9).0;
            assert_eq!(!found.is_empty(), is_found, "{find}");
        }
        let (title, texts, confirm) = question(&group, Action::Force);
        assert_eq!((title.as_str(), confirm.as_str()), ("Force Mail to quit?", "Force Quit"));
        assert!(texts[1].ends_with("helper · process 4210"), "{texts:?}");
    }

    #[test]
    fn only_what_a_computer_has_is_a_figure() {
        let names = |now: &Snapshot| figures(now).iter().map(|figure| figure.name).collect::<Vec<_>>();
        let mut now = Snapshot::default();
        assert_eq!(names(&now), ["Disk", "Network", "Running for"]);
        (now.gpu, now.memory.swap_total) = (Some(0.25), 1 << 30);
        now.battery = Some(Battery { percent: 80, minutes_left: Some(95), ..Battery::default() });
        assert_eq!(names(&now), ["Disk", "Network", "Swap", "Graphics", "Battery", "Running for"]);
        assert_eq!(figures(&now)[4].note, "1h 35m left");
    }
}
