//! What Linux drivers say under /sys: the battery, the graphics card,
//! temperatures and fans. Everything takes the folder to look in, so it's
//! tested against made-up ones on every system.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::snapshot::Battery;
use super::thermal::{Fan, FanControl, Sensor, SensorGroup, Speed, Thermals, is_plausible};
use crate::{Error, Result};

fn text(path: impl AsRef<Path>) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_owned()).filter(|t| !t.is_empty())
}

fn number(path: impl AsRef<Path>) -> Option<i64> {
    text(path)?.parse().ok()
}

/// In the order of their names, numbers by value.
fn entries(folder: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect();
    found.sort_by(|a, b| (a.0.len(), &a.0).cmp(&(b.0.len(), &b.0)));
    found
}

/// A file that's read over and over, and opened once.
struct Value(File);

impl Value {
    fn open(path: PathBuf) -> Option<Self> {
        File::open(path).ok().map(Self)
    }

    fn read(&mut self) -> Option<i64> {
        let mut buffer = [0; 32];
        self.0.rewind().ok()?;
        let length = self.0.read(&mut buffer).ok()?;
        std::str::from_utf8(&buffer[..length]).ok()?.trim().parse().ok()
    }
}

/// A graphics card that's switched off stays off: asking it would wake it.
struct Power(Option<PathBuf>);

impl Power {
    fn of(device: &Path) -> Self {
        Self(Some(device.join("power/runtime_status")).filter(|p| p.exists()))
    }
    fn is_off(&self) -> bool {
        self.0.as_ref().and_then(text).is_some_and(|state| state.starts_with("suspend"))
    }
}

// MARK: Battery

/// /sys/class/power_supply. Each supply's `uevent` holds all it knows, so
/// one read is enough.
pub fn battery(supplies: &Path) -> Option<Battery> {
    let supplies: Vec<String> = entries(supplies).iter().filter_map(|(_, p)| text(p.join("uevent"))).collect();
    parse_supplies(&supplies)
}

fn parse_supplies(supplies: &[String]) -> Option<Battery> {
    fn property<'a>(supply: &'a str, name: &str) -> Option<&'a str> {
        supply.lines().find_map(|l| l.strip_prefix("POWER_SUPPLY_")?.strip_prefix(name)?.strip_prefix('='))
    }
    let is_battery = |s: &&String| property(s, "TYPE") == Some("Battery");
    // A mouse has a battery too.
    let battery = supplies.iter().filter(is_battery).find(|s| property(s, "SCOPE") != Some("Device"))?;
    let value = |name: &str| property(battery, name)?.parse::<f64>().ok();
    // Drivers count in µWh and µW, or in µAh and µA.
    let either = |energy: &str, charge: &str| value(energy).or_else(|| value(charge));
    let (now, full) = (either("ENERGY_NOW", "CHARGE_NOW"), either("ENERGY_FULL", "CHARGE_FULL"));
    let flow = either("POWER_NOW", "CURRENT_NOW").map(f64::abs).filter(|f| *f > 0.0);
    let percent = value("CAPACITY").or_else(|| Some(now? / full.filter(|f| *f > 0.0)? * 100.0))?;
    let status = property(battery, "STATUS").unwrap_or("");
    let (charging, discharging) = (status == "Charging", status == "Discharging");
    let mut adapters = supplies.iter().filter(|s| !is_battery(s) && property(s, "ONLINE").is_some_and(|o| o != "0"));
    let adapter = adapters.next();
    let minutes = |amount: f64| Some((amount / flow? * 60.0).round() as i64).filter(|m| *m > 0);
    let volts = value("VOLTAGE_NOW").map(|v| v / 1e6);
    let watts = value("POWER_NOW").map(|w| w / 1e6).or_else(|| Some(value("CURRENT_NOW")? / 1e6 * volts?));
    let rating = |name: &str| property(adapter?, name)?.parse::<f64>().ok().map(|v| v / 1e6);
    Some(Battery {
        percent: (percent.round() as i64).clamp(0, 100),
        charging,
        plugged_in: adapter.is_some() || (!discharging && !status.is_empty() && status != "Unknown"),
        minutes_left: if charging {
            full.zip(now).and_then(|(full, now)| minutes(full - now))
        } else if discharging {
            now.and_then(minutes)
        } else {
            None
        },
        cycles: value("CYCLE_COUNT").map(|c| c as i64).filter(|c| *c > 0),
        health: either("ENERGY_FULL_DESIGN", "CHARGE_FULL_DESIGN")
            .zip(full)
            .filter(|(design, full)| *design > 0.0 && *full > 0.0)
            .map(|(design, full)| ((full / design * 100.0).round() as i64).clamp(1, 100)),
        celsius: value("TEMP").map(|t| t / 10.0),
        // Most drivers give no direction.
        watts: watts.map(|w| if discharging { -w.abs() } else { w.abs() }),
        adapter_watts: rating("VOLTAGE_MAX")
            .zip(rating("CURRENT_MAX"))
            .map(|(volts, amps)| (volts * amps).round() as i64)
            .filter(|w| *w > 0),
    })
}

// MARK: Graphics

/// How busy the graphics card is, from drivers that say (AMD's, and a few
/// others). NVIDIA's own answers only to its library.
pub struct Gpu {
    busy: Value,
    power: Power,
}

impl Gpu {
    /// `cards` is /sys/class/drm.
    pub fn find(cards: &Path) -> Option<Self> {
        entries(cards).into_iter().filter(|(name, _)| name.starts_with("card") && !name.contains('-')).find_map(
            |(_, card)| {
                let device = card.join("device");
                Some(Self { busy: Value::open(device.join("gpu_busy_percent"))?, power: Power::of(&device) })
            },
        )
    }

    pub fn load(&mut self) -> Option<f64> {
        if self.power.is_off() { Some(0.0) } else { Some((self.busy.read()? as f64 / 100.0).clamp(0.0, 1.0)) }
    }
}

// MARK: Temperatures and fans

struct Chip {
    inputs: Vec<(Sensor, Value)>,
    /// None for chips that are always on.
    power: Option<Power>,
    /// A drive's last answers. Each question is a command to the drive, and
    /// an idle one should get to sleep.
    kept: Option<(Instant, Vec<Sensor>)>,
}

/// How long a drive's temperature stays good enough.
const DRIVE_PAUSE: Duration = Duration::from_secs(60);

struct FanFiles {
    fan: Fan,
    /// "hwmon2/pwm1_enable".
    key: String,
    /// A graphics card follows its own temperature, which nothing here can
    /// judge as well.
    is_graphics: bool,
    speed: Option<Value>,
    target: Option<Value>,
    /// How hard it's driven, 0 to 255, and who decides that.
    duty: Option<PathBuf>,
    mode: Option<PathBuf>,
    /// The mode it was found in.
    automatic: Option<i64>,
}

/// /sys/class/hwmon: everything drivers measure, found once and then read
/// from files kept open.
pub struct Hwmon {
    chips: Vec<Chip>,
    fans: Vec<FanFiles>,
}

/// `pwmN_enable` for "the program decides".
const MANUAL: i64 = 1;
/// And for the plainest of the automatic modes. Every driver has it.
const AUTOMATIC: i64 = 2;
/// Fans may stall when driven less, and then cool nothing.
const LEAST_DUTY: f64 = 0.30;

impl Hwmon {
    /// `with_disks` includes hard disks: asking one for its temperature can
    /// keep it from going to sleep, so that's for a single look only.
    pub fn find(folder: &Path, with_disks: bool) -> Self {
        let mut found = Self { chips: Vec::new(), fans: Vec::new() };
        for (id, path) in entries(folder) {
            let name = text(path.join("name")).unwrap_or_default();
            if name == "drivetemp" && !with_disks {
                continue;
            }
            let files = entries(&path);
            let numbered = |kind: &str, end: &str| -> Vec<usize> {
                let number = |f: &str| f.strip_prefix(kind)?.strip_suffix(end)?.parse().ok();
                files.iter().filter_map(|(f, _)| number(f)).collect()
            };
            let device = path.join("device");
            let mut chip = Chip { inputs: Vec::new(), power: None, kept: None };
            for n in numbered("temp", "_input") {
                let label = text(path.join(format!("temp{n}_label")));
                let group = group(&name, label.as_deref().unwrap_or(""));
                if group == SensorGroup::Gpu {
                    chip.power = Some(Power::of(&device));
                }
                let Some(value) = Value::open(path.join(format!("temp{n}_input"))) else { continue };
                let limit = number(path.join(format!("temp{n}_crit"))).map(|c| c as f64 / 1000.0);
                let sensor = Sensor {
                    key: format!("{id}/temp{n}"),
                    label: title(&name, label.as_deref(), n),
                    group,
                    celsius: 0.0,
                    limit: limit.filter(|c| is_plausible(*c)),
                };
                chip.inputs.push((sensor, value));
            }
            found.chips.push(chip);
            for n in numbered("fan", "_input") {
                let file = |end: &str| path.join(format!("fan{n}_{end}"));
                let index = found.fans.len();
                let mode = Some(path.join(format!("pwm{n}_enable"))).filter(|p| p.exists());
                let duty = Some(path.join(format!("pwm{n}"))).filter(|p| p.exists());
                let is_writable = |p: &Option<PathBuf>| {
                    p.as_ref().is_some_and(|p| p.metadata().is_ok_and(|m| !m.permissions().readonly()))
                };
                let is_graphics = group(&name, "") == SensorGroup::Gpu;
                found.fans.push(FanFiles {
                    key: format!("{id}/pwm{n}_enable"),
                    is_graphics,
                    fan: Fan {
                        index,
                        name: text(file("label")).unwrap_or_else(|| format!("Fan {}", index + 1)),
                        min_rpm: number(file("min")).unwrap_or(0).max(0),
                        max_rpm: number(file("max")).unwrap_or(0).max(0),
                        can_set: !is_graphics && is_writable(&mode) && is_writable(&duty),
                        ..Fan::default()
                    },
                    speed: Value::open(file("input")),
                    target: Value::open(file("target")),
                    automatic: mode.as_ref().and_then(number).filter(|m| *m != MANUAL),
                    duty,
                    mode,
                });
            }
        }
        found
    }

    fn sensors(&mut self) -> Vec<Sensor> {
        let mut readings = Vec::new();
        for chip in &mut self.chips {
            if chip.power.as_ref().is_some_and(Power::is_off) {
                continue;
            }
            if let Some((_, kept)) = chip.kept.as_ref().filter(|(at, _)| at.elapsed() < DRIVE_PAUSE) {
                readings.extend_from_slice(kept);
                continue;
            }
            let start = readings.len();
            for (sensor, value) in &mut chip.inputs {
                let celsius = value.read().map(|v| v as f64 / 1000.0).filter(|c| is_plausible(*c));
                readings.extend(celsius.map(|celsius| Sensor { celsius, ..sensor.clone() }));
            }
            if chip.inputs.iter().any(|(s, _)| s.group == SensorGroup::Storage) {
                chip.kept = Some((Instant::now(), readings[start..].to_vec()));
            }
        }
        readings
    }

    fn fans(&mut self) -> Vec<Fan> {
        let read = |f: &mut FanFiles| {
            // A header with nothing on it reads as 0, like a fan at rest.
            let rpm = f.speed.as_mut()?.read()?.max(0);
            let duty = f.duty.as_ref().and_then(number).map(|d| (d as f64 / 2.55).round() as i64);
            Some(Fan {
                rpm,
                target_rpm: f.target.as_mut().and_then(Value::read).unwrap_or(rpm),
                duty,
                manual: f.mode.as_ref().and_then(number) == Some(MANUAL),
                ..f.fan.clone()
            })
        };
        self.fans.iter_mut().filter_map(read).collect()
    }
}

impl FanControl for Hwmon {
    fn read(&mut self) -> Thermals {
        Thermals { sensors: self.sensors(), fans: self.fans() }
    }

    fn hold(&mut self, index: usize, speed: Speed) -> Result<()> {
        let fan = self.fans.get(index).ok_or_else(|| Error::other("There's no fan with that number."))?;
        let (Some(duty), Some(mode)) = (&fan.duty, &fan.mode) else {
            return Err(Error::other("This fan's driver doesn't let programs set its speed."));
        };
        let share = match speed {
            Speed::Preset(preset) => LEAST_DUTY + (1.0 - LEAST_DUTY) * preset.share(),
            Speed::Rpm(rpm) if fan.fan.max_rpm > 0 => rpm as f64 / fan.fan.max_rpm as f64,
            Speed::Rpm(_) => {
                return Err(Error::other("This fan's driver doesn't say how fast it can go. Use a preset instead."));
            }
        };
        let share = share.clamp(LEAST_DUTY, 1.0);
        write(mode, MANUAL)?;
        write(duty, (share * 255.0).round() as i64)
    }

    fn release(&mut self, only: Option<&[usize]>) -> Result<()> {
        let mut result = Ok(());
        let wanted = |f: &&FanFiles| !f.is_graphics && only.is_none_or(|only| only.contains(&f.fan.index));
        for fan in self.fans.iter().filter(wanted) {
            let Some(mode) = fan.mode.as_ref().filter(|m| number(m) == Some(MANUAL)) else { continue };
            let released = write(mode, fan.automatic.unwrap_or(AUTOMATIC));
            if let (Err(_), Some(duty)) = (&released, &fan.duty) {
                // Full speed is the safe answer where automatic isn't one.
                let _ = write(duty, 255);
            }
            result = result.and(released);
        }
        result
    }

    fn note(&self, index: usize) -> String {
        let fan = self.fans.get(index);
        fan.map_or_else(String::new, |f| format!("{} {}", f.key, f.automatic.unwrap_or(AUTOMATIC)))
    }

    fn recall(&mut self, note: &str) -> Option<usize> {
        let (key, mode) = note.split_once(' ')?;
        let mode = mode.parse().ok().filter(|m| *m >= AUTOMATIC)?;
        let fan = self.fans.iter_mut().find(|f| f.key == key)?;
        fan.automatic = Some(mode);
        Some(fan.fan.index)
    }
}

fn write(path: &Path, value: i64) -> Result<()> {
    std::fs::write(path, value.to_string()).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            Error::other("Administrator privileges are required to change fan speed.")
        } else {
            Error::other(format!("Couldn't write {}: {e}", path.display()))
        }
    })
}

fn group(chip: &str, label: &str) -> SensorGroup {
    let label = label.to_lowercase();
    match chip {
        "coretemp" | "k10temp" | "k8temp" | "zenpower" | "cpu_thermal" | "cpu-thermal" | "soc_thermal" => {
            SensorGroup::Cpu
        }
        "amdgpu" | "radeon" | "nouveau" | "i915" | "xe" | "gpu_thermal" => SensorGroup::Gpu,
        "nvme" | "drivetemp" => SensorGroup::Storage,
        _ if chip.starts_with("BAT") || chip.starts_with("macsmc_battery") => SensorGroup::Battery,
        _ if label.starts_with("cpu") => SensorGroup::Cpu,
        _ if label.starts_with("gpu") => SensorGroup::Gpu,
        _ => SensorGroup::System,
    }
}

fn title(chip: &str, label: Option<&str>, number: usize) -> String {
    let part = match chip {
        "coretemp" | "k10temp" | "zenpower" => "CPU",
        "amdgpu" | "radeon" | "nouveau" | "i915" | "xe" => "GPU",
        "nvme" => "NVMe SSD",
        "drivetemp" => "Disk",
        "" => "Sensor",
        _ => chip,
    };
    match label {
        Some(label) if label.to_lowercase().starts_with(&part.to_lowercase()) => label.to_owned(),
        Some(label) => format!("{part} {label}"),
        None if number == 1 => part.to_owned(),
        None => format!("{part} {number}"),
    }
}

pub fn is_empty(folder: &Path) -> bool {
    entries(folder).is_empty()
}

/// Performance and efficiency cores, on processors with both. `devices` is
/// /sys/devices.
pub fn core_kinds(devices: &Path) -> (usize, usize) {
    let count = |kind: &str| text(devices.join(kind).join("cpus")).map_or(0, |t| super::procfs::cpu_list(&t));
    (count("cpu_core"), count("cpu_atom"))
}

#[cfg(test)]
mod tests {
    use super::super::thermal::{Held, Preset, ThermalLevel};
    use super::*;

    fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("{content}\n")).unwrap();
        }
        dir
    }

    const MAINS: &str = "POWER_SUPPLY_NAME=AC\nPOWER_SUPPLY_TYPE=Mains\nPOWER_SUPPLY_ONLINE=0";

    #[test]
    fn reads_the_battery() {
        let dir = tree(&[
            ("AC/uevent", MAINS),
            ("hidpp_battery_0/uevent", "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_SCOPE=Device\nPOWER_SUPPLY_CAPACITY=5"),
            (
                "BAT0/uevent",
                "POWER_SUPPLY_NAME=BAT0\nPOWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Discharging\nPOWER_SUPPLY_CYCLE_COUNT=212\nPOWER_SUPPLY_VOLTAGE_NOW=12000000\nPOWER_SUPPLY_POWER_NOW=10000000\nPOWER_SUPPLY_ENERGY_FULL_DESIGN=60000000\nPOWER_SUPPLY_ENERGY_FULL=48000000\nPOWER_SUPPLY_ENERGY_NOW=24000000\nPOWER_SUPPLY_CAPACITY=50",
            ),
        ]);
        let expected = Battery {
            percent: 50,
            minutes_left: Some(144),
            cycles: Some(212),
            health: Some(80),
            watts: Some(-10.0),
            ..Battery::default()
        };
        assert_eq!(battery(dir.path()), Some(expected));
        assert_eq!(battery(tree(&[("AC/uevent", MAINS)]).path()), None);
    }

    #[test]
    fn reads_a_battery_that_counts_in_amperes() {
        let supplies = [
            "POWER_SUPPLY_TYPE=USB\nPOWER_SUPPLY_ONLINE=1\nPOWER_SUPPLY_VOLTAGE_MAX=20000000\nPOWER_SUPPLY_CURRENT_MAX=3250000".into(),
            "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Charging\nPOWER_SUPPLY_VOLTAGE_NOW=11000000\nPOWER_SUPPLY_CURRENT_NOW=2000000\nPOWER_SUPPLY_CHARGE_FULL=4000000\nPOWER_SUPPLY_CHARGE_NOW=3000000\nPOWER_SUPPLY_TEMP=315".into(),
        ];
        let battery = parse_supplies(&supplies).unwrap();
        assert_eq!((battery.percent, battery.charging, battery.plugged_in), (75, true, true));
        assert_eq!((battery.minutes_left, battery.watts), (Some(30), Some(22.0)));
        assert_eq!((battery.celsius, battery.adapter_watts), (Some(31.5), Some(65)));
    }

    #[test]
    fn a_graphics_card_that_is_off_is_left_alone() {
        let dir = tree(&[
            ("card0-HDMI-A-1/status", "connected"),
            ("card1/device/gpu_busy_percent", "37"),
            ("card1/device/power/runtime_status", "active"),
        ]);
        let mut gpu = Gpu::find(dir.path()).unwrap();
        assert_eq!(gpu.load(), Some(0.37));
        std::fs::write(dir.path().join("card1/device/power/runtime_status"), "suspended").unwrap();
        assert_eq!(gpu.load(), Some(0.0));
        assert!(Gpu::find(tree(&[]).path()).is_none());
    }

    fn board() -> tempfile::TempDir {
        tree(&[
            ("hwmon0/name", "coretemp"),
            ("hwmon0/temp1_input", "71000"),
            ("hwmon0/temp1_label", "Package id 0"),
            ("hwmon0/temp1_crit", "100000"),
            ("hwmon0/temp2_input", "68000"),
            ("hwmon0/temp2_label", "Core 0"),
            ("hwmon1/name", "nvme"),
            ("hwmon1/temp1_input", "41850"),
            ("hwmon1/temp1_label", "Composite"),
            ("hwmon2/name", "nct6775"),
            ("hwmon2/temp1_input", "-128000"),
            ("hwmon2/fan1_input", "900"),
            ("hwmon2/pwm1", "100"),
            ("hwmon2/pwm1_enable", "5"),
            ("hwmon2/fan2_input", "1200"),
            ("hwmon2/fan2_max", "2000"),
            ("hwmon2/fan2_label", "Pump"),
            ("hwmon3/name", "drivetemp"),
            ("hwmon3/temp1_input", "33000"),
            ("hwmon10/name", "amdgpu"),
            ("hwmon10/temp1_input", "50000"),
            ("hwmon10/temp1_label", "edge"),
            ("hwmon10/device/power/runtime_status", "suspended"),
        ])
    }

    #[test]
    fn reads_temperatures_and_fans() {
        let dir = board();
        let now = Hwmon::find(dir.path(), false).read();
        let labels: Vec<&str> = now.sensors.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["CPU Package id 0", "CPU Core 0", "NVMe SSD Composite"]);
        assert_eq!((now.cpu(), now.gpu(), now.storage()), (Some(71.0), None, Some(41.85)));
        assert_eq!(now.level(), ThermalLevel::Nominal);
        assert_eq!((now.fans[0].rpm, now.fans[0].duty, now.fans[0].manual), (900, Some(39), false));
        assert_eq!((now.fans[1].name.as_str(), now.fans[1].percent(), now.fans[1].can_set), ("Pump", 60, false));
        assert_eq!(Hwmon::find(dir.path(), true).read().sensors.len(), 4);
    }

    #[test]
    fn fans_go_back_to_the_mode_they_were_in() {
        let dir = board();
        let file = |name: &str| text(dir.path().join("hwmon2").join(name)).unwrap();
        let mut hwmon = Hwmon::find(dir.path(), false);
        let held = Held::new(&mut hwmon, None, Speed::Preset(Preset::Balanced)).unwrap();
        assert_eq!((file("pwm1_enable"), file("pwm1")), ("1".into(), "175".into()));
        held.release().unwrap();
        assert_eq!(file("pwm1_enable"), "5");
        assert!(Held::new(&mut hwmon, Some(0), Speed::Rpm(900)).is_err(), "no way to tell what that means");

        // Left behind by something else: any automatic mode is better.
        std::fs::write(dir.path().join("hwmon2/pwm1_enable"), "1").unwrap();
        Hwmon::find(dir.path(), false).release(None).unwrap();
        assert_eq!(file("pwm1_enable"), "2");

        // Unless the hold that crashed noted which one it was.
        let note = hwmon.note(0);
        assert_eq!(note, "hwmon2/pwm1_enable 5");
        std::fs::write(dir.path().join("hwmon2/pwm1_enable"), "1").unwrap();
        let mut later = Hwmon::find(dir.path(), false);
        assert_eq!(
            (later.recall(&note), later.recall("hwmon2/pwm1_enable 1"), later.recall("x 5")),
            (Some(0), None, None)
        );
        later.release(Some(&[0])).unwrap();
        assert_eq!(file("pwm1_enable"), "5");
    }

    #[test]
    fn a_graphics_card_looks_after_its_own_fan() {
        let dir = board();
        let write = |file: &str, value: &str| std::fs::write(dir.path().join("hwmon10").join(file), value).unwrap();
        for (file, value) in
            [("device/power/runtime_status", "active"), ("fan1_input", "1500"), ("pwm1", "90"), ("pwm1_enable", "2")]
        {
            write(file, value);
        }
        let mut hwmon = Hwmon::find(dir.path(), false);
        let quiet = Speed::Preset(Preset::Quiet);
        let held = Held::new(&mut hwmon, None, quiet).unwrap();
        assert_eq!(text(dir.path().join("hwmon10/pwm1_enable")).unwrap(), "2");
        assert_eq!(text(dir.path().join("hwmon2/pwm1_enable")).unwrap(), "1");
        held.release().unwrap();

        // Any part near its own limit needs the air, not just the processor.
        write("temp1_crit", "100000");
        let mut hwmon = Hwmon::find(dir.path(), false);
        let mut held = Held::new(&mut hwmon, None, quiet).unwrap();
        write("temp1_input", "97000");
        assert!(held.check().is_err());
        drop(held);
        assert_eq!(text(dir.path().join("hwmon2/pwm1_enable")).unwrap(), "5");
        assert!(Held::new(&mut hwmon, None, quiet).is_err());
    }

    #[test]
    fn a_hold_notices_when_someone_else_changes_the_fan() {
        for (file, value) in [("pwm1_enable", "5"), ("pwm1", "255")] {
            let dir = board();
            let mut hwmon = Hwmon::find(dir.path(), false);
            let mut held = Held::new(&mut hwmon, None, Speed::Preset(Preset::Quiet)).unwrap();
            held.check().unwrap();
            std::fs::write(dir.path().join("hwmon2").join(file), value).unwrap();
            assert!(held.check().is_err(), "{file}");
        }
    }

    #[test]
    fn counts_both_kinds_of_cores() {
        let dir = tree(&[("cpu_core/cpus", "0-11"), ("cpu_atom/cpus", "12-19")]);
        assert_eq!(core_kinds(dir.path()), (12, 8));
        assert_eq!(core_kinds(tree(&[]).path()), (0, 0));
    }
}
