//! Temperatures and fans, whatever they were read from.

use serde::Serialize;

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ThermalLevel {
    #[default]
    Nominal = 0,
    Fair = 1,
    Serious = 2,
    Critical = 3,
}

impl ThermalLevel {
    pub fn from_level(level: i64) -> Self {
        match level {
            1 => Self::Fair,
            2 => Self::Serious,
            3 => Self::Critical,
            _ => Self::Nominal,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Nominal => "Nominal",
            Self::Fair => "Warm",
            Self::Serious => "Hot",
            Self::Critical => "Throttling",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SensorGroup {
    #[serde(rename = "cpu")]
    Cpu,
    #[serde(rename = "gpu")]
    Gpu,
    #[serde(rename = "storage")]
    Storage,
    #[serde(rename = "battery")]
    Battery,
    #[serde(rename = "system")]
    System,
}

impl SensorGroup {
    pub fn title(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
            Self::Storage => "Storage",
            Self::Battery => "Battery",
            Self::System => "Enclosure & Power",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sensor {
    pub key: String,
    pub label: String,
    pub group: SensorGroup,
    pub celsius: f64,
    /// Where the part itself calls it critical, if it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
}

/// Anything outside is a sensor that isn't connected or doesn't work.
pub(super) fn is_plausible(celsius: f64) -> bool {
    (5.0..=125.0).contains(&celsius)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Fan {
    pub index: usize,
    pub name: String,
    pub rpm: i64,
    /// 0 when unknown, like `max_rpm`.
    pub min_rpm: i64,
    pub max_rpm: i64,
    pub target_rpm: i64,
    /// How hard it's driven, in percent, where that's what the driver sets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duty: Option<i64>,
    /// Held at a speed instead of following the temperature.
    pub manual: bool,
    pub can_set: bool,
}

impl Fan {
    pub fn percent(&self) -> i64 {
        if self.max_rpm <= 0 || self.rpm < 50 {
            return 0;
        }
        ((self.rpm as f64 / self.max_rpm as f64 * 100.0).round() as i64).clamp(1, 100)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Thermals {
    pub sensors: Vec<Sensor>,
    pub fans: Vec<Fan>,
}

impl Thermals {
    fn hottest(&self, group: SensorGroup) -> Option<f64> {
        self.sensors.iter().filter(|s| s.group == group).map(|s| s.celsius).max_by(f64::total_cmp)
    }
    fn first(&self, group: SensorGroup) -> Option<f64> {
        self.sensors.iter().find(|s| s.group == group).map(|s| s.celsius)
    }
    /// The hottest of the processor's.
    pub fn cpu(&self) -> Option<f64> {
        self.hottest(SensorGroup::Cpu)
    }
    pub fn gpu(&self) -> Option<f64> {
        self.hottest(SensorGroup::Gpu)
    }
    pub fn storage(&self) -> Option<f64> {
        self.first(SensorGroup::Storage)
    }
    pub fn battery(&self) -> Option<f64> {
        self.first(SensorGroup::Battery)
    }
    pub fn fastest_fan(&self) -> Option<i64> {
        self.fans.iter().map(|f| f.rpm).max()
    }

    /// For systems that report no state of their own: how close the
    /// processor is to what it calls critical.
    pub fn level(&self) -> ThermalLevel {
        let left = |s: &Sensor| Some(s.limit? - s.celsius);
        let cpu = self.sensors.iter().filter(|s| s.group == SensorGroup::Cpu);
        match cpu.filter_map(left).min_by(f64::total_cmp) {
            Some(left) if left <= 0.0 => ThermalLevel::Critical,
            Some(left) if left <= 5.0 => ThermalLevel::Serious,
            Some(left) if left <= 15.0 => ThermalLevel::Fair,
            _ => ThermalLevel::Nominal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Preset {
    Quiet,
    Balanced,
    Cool,
    FullBlast,
}

impl Preset {
    /// How far up a fan's range.
    pub fn share(self) -> f64 {
        match self {
            Self::Quiet => 0.25,
            Self::Balanced => 0.55,
            Self::Cool => 0.80,
            Self::FullBlast => 1.0,
        }
    }
}

/// A speed to hold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speed {
    Rpm(i64),
    Preset(Preset),
}

impl Speed {
    /// What it means for a fan, never outside what the fan is made for.
    pub fn rpm(self, fan: &Fan) -> i64 {
        let rpm = match self {
            Self::Rpm(rpm) => rpm,
            Self::Preset(preset) => {
                fan.min_rpm + ((fan.max_rpm - fan.min_rpm).max(0) as f64 * preset.share()).round() as i64
            }
        };
        rpm.clamp(fan.min_rpm, fan.max_rpm.max(fan.min_rpm))
    }
}

/// Something that can hold fans at a speed and let go again.
pub trait FanControl {
    fn read(&mut self) -> Thermals;
    fn hold(&mut self, index: usize, speed: Speed) -> Result<()>;
    /// Gives every fan back, trying each even when one fails.
    fn release(&mut self) -> Result<()>;
}

/// A processor hotter than this gets its fans back, whatever was asked for.
pub const TOO_HOT: f64 = 92.0;

/// Fans held at a speed. However this ends, they follow the temperature
/// again; the command line also guards against being killed.
pub struct Held<'a> {
    control: &'a mut dyn FanControl,
    full: bool,
}

impl<'a> Held<'a> {
    /// Holds `fan`, or all of them.
    pub fn new(control: &'a mut dyn FanControl, fan: Option<usize>, speed: Speed) -> Result<Self> {
        let now = control.read();
        // Otherwise nothing would notice that it's too slow.
        let Some(cpu) = now.cpu() else {
            return Err(Error::other("The processor's temperature can't be read here, so holding a fan isn't safe."));
        };
        let fans: Vec<&Fan> = now.fans.iter().filter(|f| fan.is_none_or(|i| i == f.index)).collect();
        if fans.is_empty() {
            return Err(Error::other(if now.fans.is_empty() {
                "No fans found."
            } else {
                "There's no fan with that number."
            }));
        }
        if !fans.iter().any(|f| f.can_set) {
            return Err(Error::other("This computer's driver doesn't let programs set the fan speed."));
        }
        let full = speed == Speed::Preset(Preset::FullBlast);
        if !full && cpu >= TOO_HOT {
            return Err(Error::other(format!(
                "The processor is at {cpu:.0}°C. Its fans stay automatic until it cools."
            )));
        }
        // From here on, going out of scope releases.
        let held = Self { control, full };
        for fan in fans.iter().filter(|f| f.can_set) {
            held.control.hold(fan.index, speed)?;
        }
        Ok(held)
    }

    /// The readings, or an error once it isn't safe to go on. Dropping
    /// `self` then gives the fans back.
    pub fn check(&mut self) -> Result<Thermals> {
        let now = self.control.read();
        match now.cpu() {
            None => {
                Err(Error::other("The processor's temperature can't be read any more. The fans are automatic again."))
            }
            Some(cpu) if cpu >= TOO_HOT && !self.full => {
                Err(Error::other(format!("The processor reached {cpu:.0}°C. The fans are automatic again.")))
            }
            _ => Ok(now),
        }
    }

    /// Lets go, and says if that failed.
    pub fn release(self) -> Result<()> {
        let released = self.control.release();
        if released.is_ok() {
            std::mem::forget(self);
        }
        released
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self.control.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fan(index: usize) -> Fan {
        Fan { index, rpm: 2400, min_rpm: 2000, max_rpm: 6000, can_set: true, ..Fan::default() }
    }

    #[test]
    fn speeds_stay_within_the_fans_range() {
        for (speed, expected) in [
            (Speed::Preset(Preset::Quiet), 3000),
            (Speed::Preset(Preset::FullBlast), 6000),
            (Speed::Rpm(4500), 4500),
            (Speed::Rpm(100), 2000),
            (Speed::Rpm(99_999), 6000),
        ] {
            assert_eq!(speed.rpm(&fan(0)), expected);
        }
        assert_eq!(fan(0).percent(), 40);
    }

    struct Fake {
        celsius: Option<f64>,
        held: Vec<usize>,
        fails_on: Option<usize>,
        releases: usize,
    }

    fn fake(celsius: f64) -> Fake {
        Fake { celsius: Some(celsius), held: Vec::new(), fails_on: None, releases: 0 }
    }

    impl FanControl for Fake {
        fn read(&mut self) -> Thermals {
            let sensor = |celsius| Sensor {
                key: "Tp01".into(),
                label: "CPU".into(),
                group: SensorGroup::Cpu,
                celsius,
                limit: Some(100.0),
            };
            Thermals { sensors: self.celsius.map(sensor).into_iter().collect(), fans: vec![fan(0), fan(1)] }
        }
        fn hold(&mut self, index: usize, _speed: Speed) -> Result<()> {
            if self.fails_on == Some(index) {
                return Err(Error::other("no"));
            }
            self.held.push(index);
            Ok(())
        }
        fn release(&mut self) -> Result<()> {
            self.held.clear();
            self.releases += 1;
            Ok(())
        }
    }

    #[test]
    fn fans_are_given_back_however_it_ends() {
        let quiet = Speed::Preset(Preset::Quiet);
        let mut control = fake(50.0);
        drop(Held::new(&mut control, None, quiet).unwrap());
        assert_eq!((control.held.len(), control.releases), (0, 1));

        let mut failing = Fake { fails_on: Some(1), ..fake(50.0) };
        assert!(Held::new(&mut failing, None, quiet).is_err());
        assert_eq!((failing.held.len(), failing.releases), (0, 1), "the first fan too");

        let mut control = fake(50.0);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = Held::new(&mut control, Some(1), quiet).unwrap();
            panic!("stop");
        }));
        assert!(panicked.is_err());
        assert_eq!((control.held.len(), control.releases), (0, 1));
    }

    #[test]
    fn a_hot_processor_ends_or_prevents_it() {
        let quiet = Speed::Preset(Preset::Quiet);
        assert!(Held::new(&mut fake(95.0), None, quiet).is_err());
        assert!(Held::new(&mut fake(95.0), None, Speed::Preset(Preset::FullBlast)).is_ok(), "more air never hurts");
        assert!(Held::new(&mut Fake { celsius: None, ..fake(0.0) }, None, quiet).is_err());
        assert!(Held::new(&mut fake(50.0), Some(7), quiet).is_err());

        let mut control = fake(TOO_HOT);
        assert!(Held { control: &mut control, full: false }.check().is_err());
        assert_eq!(control.releases, 1);
    }

    #[test]
    fn the_level_follows_what_the_processor_calls_critical() {
        for (celsius, expected) in [
            (60.0, ThermalLevel::Nominal),
            (90.0, ThermalLevel::Fair),
            (96.0, ThermalLevel::Serious),
            (100.0, ThermalLevel::Critical),
        ] {
            assert_eq!(fake(celsius).read().level(), expected);
        }
    }
}
