use ballast_core::monitor::thermal::{Fan, Sensor, Thermals};
use ballast_core::{Result, monitor};
use serde::Serialize;

use super::fans;
use crate::output::Output;

#[derive(Serialize)]
struct Answer {
    sensors: Vec<Sensor>,
    fans: Vec<Fan>,
    /// Why something, or everything, is missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'static str>,
}

pub fn run(output: &Output) -> Result<()> {
    // No connection means no sensors, and the note says why.
    let now = monitor::fan_control().map_or_else(|_| Thermals::default(), |mut c| c.read());
    let answer = Answer { sensors: now.sensors, fans: now.fans, note: monitor::missing_sensors() };
    output.show(&answer, |a| {
        let mut group = None;
        for sensor in &a.sensors {
            if group.replace(sensor.group) != Some(sensor.group) {
                println!("{}", sensor.group.title());
            }
            println!("{:>8.1} °C  {}", sensor.celsius, sensor.label);
        }
        if !a.fans.is_empty() {
            println!("Fans");
        }
        for fan in &a.fans {
            println!("{}", fans::line(fan));
        }
        if let Some(note) = a.note {
            println!("{note}");
        }
    })
}
