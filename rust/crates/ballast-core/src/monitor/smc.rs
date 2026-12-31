//! AppleSMC, the chip that knows a Mac's temperatures and runs its fans:
//! which keys there are and what they mean. Anyone may read; writing needs
//! root. The connection itself is a `Wire`, so all of this is tested
//! without a Mac.

use std::collections::HashMap;

use super::thermal::{Fan, FanControl, Sensor, SensorGroup, Speed, Thermals, is_plausible};
use crate::{Error, Result};

/// A key's size and type.
pub type Info = (u32, u32);

pub trait Wire {
    fn info(&mut self, key: u32) -> Option<Info>;
    fn read(&mut self, key: u32, info: Info) -> Option<[u8; 32]>;
    fn write(&mut self, key: u32, info: Info, bytes: &[u8]) -> Result<()>;
}

pub struct Smc<W> {
    wire: W,
    info: HashMap<u32, Info>,
    /// The sensors this Mac has.
    sensors: Option<Vec<&'static (&'static str, &'static str, SensorGroup)>>,
}

pub fn code(key: &str) -> u32 {
    key.bytes().take(4).fold(0, |code, byte| code << 8 | u32::from(byte))
}

impl<W: Wire> Smc<W> {
    pub fn new(wire: W) -> Self {
        Self { wire, info: HashMap::new(), sensors: None }
    }

    fn info(&mut self, key: &str) -> Option<Info> {
        let code = code(key);
        if let Some(info) = self.info.get(&code) {
            return Some(*info);
        }
        let info = self.wire.info(code).filter(|(size, _)| (1..=32).contains(size))?;
        self.info.insert(code, info);
        Some(info)
    }

    fn bytes(&mut self, key: &str) -> Option<([u8; 32], Info)> {
        let info = self.info(key)?;
        Some((self.wire.read(code(key), info)?, info))
    }

    fn number(&mut self, key: &str) -> Option<f64> {
        let (bytes, (size, kind)) = self.bytes(key)?;
        decode(kind, &bytes[..size as usize])
    }

    fn byte(&mut self, key: &str) -> Option<u8> {
        self.bytes(key).map(|(bytes, _)| bytes[0])
    }

    /// One bit for each fan that's held, on older Macs.
    fn held_mask(&mut self) -> u16 {
        self.bytes(HELD).filter(|(_, (size, _))| *size >= 2).map_or(0, |(b, _)| u16::from_be_bytes([b[0], b[1]]))
    }

    fn write(&mut self, key: &str, bytes: &[u8]) -> Result<()> {
        let info =
            self.info(key).ok_or_else(|| Error::other(format!("SMC key '{key}' is not available on this Mac.")))?;
        self.wire.write(code(key), info, bytes)
    }

    fn sensors(&mut self) -> Vec<Sensor> {
        let first = self.sensors.is_none();
        let known = self.sensors.take().unwrap_or_else(|| SENSORS.iter().collect());
        let mut readings = Vec::with_capacity(known.len());
        let mut found = Vec::with_capacity(known.len());
        for entry in known {
            let (key, label, group) = *entry;
            let celsius = self.number(key).filter(|c| is_plausible(*c));
            if let Some(celsius) = celsius {
                readings.push(Sensor { key: key.into(), label: label.into(), group, celsius, limit: None });
            }
            if celsius.is_some() || !first {
                found.push(entry);
            }
        }
        self.sensors = Some(found);
        readings
    }

    fn fans(&mut self) -> Vec<Fan> {
        let Some(count) = self.byte("FNum").filter(|n| (1..=8).contains(n)).map(usize::from) else { return Vec::new() };
        let mask = self.held_mask();
        (0..count)
            .map(|index| {
                let mut rpm = |what: &str| self.number(&format!("F{index}{what}")).map(|v| (v.round() as i64).max(0));
                let actual = rpm("Ac").unwrap_or(0);
                let (min_rpm, max_rpm) = (rpm("Mn").unwrap_or(0), rpm("Mx").unwrap_or(0).max(1));
                let target_rpm = rpm("Tg").unwrap_or(actual);
                Fan {
                    index,
                    name: match (count, index) {
                        (1, _) => "System Fan".into(),
                        (2, 0) => "Left Fan".into(),
                        (2, _) => "Right Fan".into(),
                        _ => format!("Fan {}", index + 1),
                    },
                    rpm: actual,
                    min_rpm,
                    max_rpm,
                    target_rpm,
                    duty: None,
                    manual: self.byte(&format!("F{index}Md")).map_or(mask & 1 << index != 0, |mode| mode != 0),
                    can_set: true,
                }
            })
            .collect()
    }
}

const HELD: &str = "FS! ";
/// Newer Macs take fan speeds only while this is on.
const UNLOCK: &str = "Ftst";

impl<W: Wire> FanControl for Smc<W> {
    fn read(&mut self) -> Thermals {
        Thermals { sensors: self.sensors(), fans: self.fans() }
    }

    fn hold(&mut self, index: usize, speed: Speed) -> Result<()> {
        let fans = self.fans();
        let fan = fans.get(index).ok_or_else(|| Error::other("There's no fan with that number."))?;
        let rpm = speed.rpm(fan);
        if self.info(UNLOCK).is_some() {
            let _ = self.write(UNLOCK, &[1]);
        }
        let mode = format!("F{index}Md");
        if self.info(&mode).is_some() {
            self.write(&mode, &[1])?;
        } else if self.info(HELD).is_some() {
            let mask = self.held_mask() | 1 << index;
            self.write(HELD, &mask.to_be_bytes())?;
        }
        let target = format!("F{index}Tg");
        let kind = self.info(&target).map_or(0, |(_, kind)| kind);
        self.write(&target, &encode(kind, rpm as f64))
    }

    fn release(&mut self, only: Option<&[usize]>) -> Result<()> {
        let count = usize::from(self.byte("FNum").unwrap_or(0));
        let fans: Vec<usize> = (0..count).filter(|i| only.is_none_or(|only| only.contains(i))).collect();
        let mut result = Ok(());
        let mask = only.map_or(0, |_| fans.iter().fold(self.held_mask(), |mask, i| mask & !(1 << i))).to_be_bytes();
        let modes = fans.iter().map(|i| (format!("F{i}Md"), &[0][..]));
        let all = [(UNLOCK.to_owned(), &[0][..]), (HELD.to_owned(), &mask[..])].into_iter().chain(modes);
        for (key, value) in all.filter(|_| !fans.is_empty()) {
            if self.info(&key).is_some() {
                let written = self.write(&key, value);
                if key != UNLOCK {
                    result = result.and(written);
                }
            }
        }
        result
    }

    /// Automatic is one thing here, so the number is all there is to know.
    fn note(&self, index: usize) -> String {
        index.to_string()
    }

    fn recall(&mut self, note: &str) -> Option<usize> {
        note.parse().ok()
    }
}

const FLT: u32 = u32::from_be_bytes(*b"flt ");
const FPE2: u32 = u32::from_be_bytes(*b"fpe2");
const SP78: u32 = u32::from_be_bytes(*b"sp78");
const UI8: u32 = u32::from_be_bytes(*b"ui8 ");
const UI16: u32 = u32::from_be_bytes(*b"ui16");

fn decode(kind: u32, bytes: &[u8]) -> Option<f64> {
    let short = || Some(u16::from_be_bytes([*bytes.first()?, *bytes.get(1)?]));
    match kind {
        FLT => Some(f64::from(f32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))).filter(|v| v.is_finite()),
        FPE2 => Some(f64::from(short()?) / 4.0),
        SP78 => Some(f64::from(short()? as i16) / 256.0),
        UI8 => bytes.first().map(|b| f64::from(*b)),
        UI16 => short().map(f64::from),
        _ => None,
    }
}

/// A fan speed as the key stores it.
fn encode(kind: u32, rpm: f64) -> Vec<u8> {
    if kind == FPE2 {
        // `as` keeps it within the type.
        ((rpm * 4.0).round() as u16).to_be_bytes().to_vec()
    } else {
        (rpm as f32).to_le_bytes().to_vec()
    }
}

/// Every key known from M1 to M4 and Intel Macs. A Mac has some of them.
const SENSORS: [(&str, &str, SensorGroup); 58] = {
    use SensorGroup::{Battery, Cpu, Gpu, Storage, System};
    [
        ("Tp01", "CPU P-Core 1", Cpu),
        ("Tp05", "CPU P-Core 2", Cpu),
        ("Tp09", "CPU P-Core 3", Cpu),
        ("Tp0D", "CPU P-Core 4", Cpu),
        ("Tp0b", "CPU P-Core 5", Cpu),
        ("Tp0f", "CPU P-Core 6", Cpu),
        ("Tp0j", "CPU P-Core 7", Cpu),
        ("Tp0n", "CPU P-Core 8", Cpu),
        ("Tp0r", "CPU P-Core 9", Cpu),
        ("Tp0v", "CPU P-Core 10", Cpu),
        ("Tp0z", "CPU P-Core 11", Cpu),
        ("Tp0~", "CPU P-Core 12", Cpu),
        ("Tp0H", "CPU P-Core Cluster A", Cpu),
        ("Tp0L", "CPU P-Core Cluster B", Cpu),
        ("Tp0P", "CPU P-Core Cluster C", Cpu),
        ("Tp0T", "CPU P-Core Cluster D", Cpu),
        ("Tp0X", "CPU P-Core Cluster E", Cpu),
        ("Te04", "CPU E-Core 1", Cpu),
        ("Te05", "CPU E-Core 1", Cpu),
        ("Te09", "CPU E-Core 2", Cpu),
        ("Te0H", "CPU E-Core 3", Cpu),
        ("Te0L", "CPU E-Core 4", Cpu),
        ("Te0P", "CPU E-Core Cluster A", Cpu),
        ("Te0S", "CPU E-Core Cluster B", Cpu),
        ("Te0T", "CPU E-Core Cluster C", Cpu),
        ("TC0P", "CPU Proximity", Cpu),
        ("TC0D", "CPU Die", Cpu),
        ("TC0E", "CPU Core Avg", Cpu),
        ("TC0F", "CPU Core Peak", Cpu),
        ("Tg05", "GPU Cluster 1", Gpu),
        ("Tg0D", "GPU Cluster 2", Gpu),
        ("Tg0L", "GPU Cluster 3", Gpu),
        ("Tg0T", "GPU Cluster 4", Gpu),
        ("Tg0f", "GPU Core 1", Gpu),
        ("Tg0j", "GPU Core 2", Gpu),
        ("Tg04", "GPU Core 3", Gpu),
        ("Tg0d", "GPU Core 4", Gpu),
        ("Tg0g", "GPU Core 5", Gpu),
        ("Tg0k", "GPU Core 6", Gpu),
        ("TG0P", "GPU Proximity", Gpu),
        ("TG0D", "GPU Die", Gpu),
        ("TH0a", "NAND SSD 1", Storage),
        ("TH0b", "NAND SSD 2", Storage),
        ("TH0x", "NAND SSD", Storage),
        ("TH0A", "SSD A", Storage),
        ("TH0B", "SSD B", Storage),
        ("TB0T", "Battery", Battery),
        ("TB1T", "Battery Sensor 1", Battery),
        ("TB2T", "Battery Sensor 2", Battery),
        ("Ts0P", "Palm Rest", System),
        ("Ts1P", "Trackpad / Left Rest", System),
        ("Ts0S", "Chassis Sensor", System),
        ("TaLP", "Airflow Left", System),
        ("TaRF", "Airflow Right", System),
        ("Tw0P", "Wireless / Airport", System),
        ("TD0P", "DC-In Power", System),
        ("TPCD", "Platform Hub", System),
        ("TA0P", "Ambient", System),
    ]
};

#[cfg(test)]
mod tests {
    use super::super::thermal::{Held, Preset};
    use super::*;

    #[derive(Default)]
    struct Fake {
        keys: HashMap<u32, (u32, Vec<u8>)>,
        writes: Vec<(String, Vec<u8>)>,
        refuses: Option<&'static str>,
    }

    impl Fake {
        fn with(keys: &[(&str, u32, &[u8])]) -> Self {
            let keys = keys.iter().map(|(key, kind, bytes)| (code(key), (*kind, bytes.to_vec()))).collect();
            Self { keys, ..Self::default() }
        }
    }

    impl Wire for &mut Fake {
        fn info(&mut self, key: u32) -> Option<Info> {
            self.keys.get(&key).map(|(kind, bytes)| (bytes.len() as u32, *kind))
        }
        fn read(&mut self, key: u32, _info: Info) -> Option<[u8; 32]> {
            let mut out = [0; 32];
            let bytes = &self.keys.get(&key)?.1;
            out[..bytes.len()].copy_from_slice(bytes);
            Some(out)
        }
        fn write(&mut self, key: u32, _info: Info, bytes: &[u8]) -> Result<()> {
            let name = String::from_utf8(key.to_be_bytes().to_vec()).unwrap();
            if self.refuses == Some(name.as_str()) {
                return Err(Error::other("refused"));
            }
            self.keys.get_mut(&key).unwrap().1 = bytes.to_vec();
            self.writes.push((name, bytes.to_vec()));
            Ok(())
        }
    }

    fn flt(value: f32) -> [u8; 4] {
        value.to_le_bytes()
    }

    fn apple_silicon() -> Fake {
        Fake::with(&[
            ("Tp01", FLT, &flt(61.5)),
            ("Tp05", FLT, &flt(-3.0)),
            ("Tg05", FLT, &flt(48.0)),
            ("FNum", UI8, &[2]),
            ("F0Ac", FLT, &flt(2400.0)),
            ("F0Mn", FLT, &flt(2000.0)),
            ("F0Mx", FLT, &flt(6000.0)),
            ("F0Tg", FLT, &flt(2400.0)),
            ("F0Md", UI8, &[0]),
            ("F1Ac", FLT, &flt(2500.0)),
            ("F1Mn", FLT, &flt(2100.0)),
            ("F1Mx", FLT, &flt(6200.0)),
            ("F1Md", UI8, &[0]),
            ("F1Tg", FLT, &flt(2500.0)),
            ("Ftst", UI8, &[0]),
        ])
    }

    #[test]
    fn values_round_trip() {
        assert_eq!(decode(FLT, &encode(FLT, 4800.0)), Some(4800.0));
        assert_eq!(decode(FPE2, &encode(FPE2, 3200.0)), Some(3200.0));
        assert_eq!(encode(FPE2, 1e9), [0xFF, 0xFF]);
        assert_eq!(decode(SP78, &[0x40, 0x80]), Some(64.5));
        assert_eq!(decode(SP78, &[0xFF, 0x00]), Some(-1.0));
        assert_eq!((decode(FLT, &[1, 2]), decode(0, &[1, 2])), (None, None));
    }

    #[test]
    fn reads_the_sensors_and_fans_a_mac_has() {
        let mut fake = apple_silicon();
        let mut smc = Smc::new(&mut fake);
        for _ in 0..2 {
            let now = smc.read();
            assert_eq!(now.sensors.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["Tp01", "Tg05"]);
            assert_eq!((now.cpu(), now.gpu(), now.storage()), (Some(61.5), Some(48.0), None));
            assert_eq!((now.fans[0].name.as_str(), now.fans[1].name.as_str()), ("Left Fan", "Right Fan"));
            assert_eq!((now.fans[0].rpm, now.fans[0].min_rpm, now.fans[0].max_rpm), (2400, 2000, 6000));
            assert!(!now.fans[0].manual);
        }
        assert_eq!(smc.sensors.as_ref().unwrap().len(), 2, "absent keys aren't asked for again");
    }

    #[test]
    fn holds_within_limits_and_lets_go() {
        let mut fake = apple_silicon();
        let mut smc = Smc::new(&mut fake);
        let mut held = Held::new(&mut smc, Some(0), Speed::Rpm(9000)).unwrap();
        let fans = held.check().unwrap().fans;
        assert_eq!((fans[0].target_rpm, fans[0].manual, fans[1].manual), (6000, true, false));
        drop(held);
        assert_eq!(fake.keys[&code("F0Md")].1, [0]);
        assert_eq!(fake.keys[&code("Ftst")].1, [0]);

        // One that can't be given back doesn't keep the next one held.
        let mut fake = Fake { refuses: Some("F0Md"), ..apple_silicon() };
        fake.keys.get_mut(&code("F1Md")).unwrap().1 = vec![1];
        assert!(Smc::new(&mut fake).release(None).is_err());
        assert_eq!(fake.keys[&code("F1Md")].1, [0]);
    }

    #[test]
    fn older_macs_hold_with_a_mask() {
        let rpm = |v: f64| encode(FPE2, v);
        let mut fake = Fake::with(&[
            ("TC0P", SP78, &[0x32, 0]),
            ("FNum", UI8, &[1]),
            ("F0Ac", FPE2, &rpm(1200.0)),
            ("F0Mn", FPE2, &rpm(1200.0)),
            ("F0Mx", FPE2, &rpm(5200.0)),
            ("F0Tg", FPE2, &rpm(1200.0)),
            ("FS! ", UI16, &[0, 0]),
        ]);
        let mut smc = Smc::new(&mut fake);
        let held = Held::new(&mut smc, None, Speed::Preset(Preset::Quiet)).unwrap();
        held.release().unwrap();
        let writes: Vec<(&str, &[u8])> = fake.writes.iter().map(|(k, b)| (k.as_str(), b.as_slice())).collect();
        assert_eq!(writes[..3], [("FS! ", &[0, 1][..]), ("F0Tg", &rpm(2200.0)), ("FS! ", &[0, 0])]);
    }
}
