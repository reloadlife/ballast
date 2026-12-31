//! history.json: free space over time, and what each cleanup gave back.

use serde::{Deserialize, Serialize};

use crate::locks::FileLock;
use crate::sync::unix_now_f64;
use crate::{Error, Result, paths, storage};

const SINCE_2001: f64 = 978_307_200.0;
const LIMIT: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// Seconds since 2001, as the app writes it.
    date: f64,
    pub free: i64,
    /// Bytes a cleanup gave back at this moment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freed: Option<i64>,
}

impl Reading {
    pub fn unix_date(&self) -> i64 {
        (self.date + SINCE_2001) as i64
    }
}

fn file() -> String {
    paths::join(paths::support_dir(), "history.json")
}

pub fn load() -> Vec<Reading> {
    load_from(&file()).unwrap_or_default()
}

fn load_from(path: &str) -> Option<Vec<Reading>> {
    match std::fs::read(paths::native(path)) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(e) => (e.kind() == std::io::ErrorKind::NotFound).then(Vec::new),
    }
}

/// What cleanups gave back in the last `days`.
pub fn freed(readings: &[Reading], days: i64) -> i64 {
    let since = unix_now_f64() - days as f64 * 86_400.0;
    readings.iter().filter(|r| r.date + SINCE_2001 >= since).filter_map(|r| r.freed).sum()
}

pub fn clear() -> Result<()> {
    match std::fs::remove_file(paths::native(&file())) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Adds a reading, unless it says nothing new: within an hour and 1 GB of
/// the last one. Cleanups are always kept.
pub fn record(free: i64, freed: Option<i64>) -> Result<()> {
    record_in(&file(), free, freed)
}

fn record_in(path: &str, free: i64, freed: Option<i64>) -> Result<()> {
    let _lock = FileLock::acquire(path)?;
    let mut readings = load_from(path).unwrap_or_default();
    let now = unix_now_f64() - SINCE_2001;
    let is_news = |last: &Reading| now - last.date >= 3600.0 || (last.free - free).abs() >= 1 << 30;
    if freed.is_none() && !readings.last().is_none_or(is_news) {
        return Ok(());
    }
    readings.push(Reading { date: now, free, freed });
    let extra = readings.len().saturating_sub(LIMIT);
    let text = serde_json::to_vec(&readings[extra..]).map_err(|e| Error::other(e.to_string()))?;
    storage::write_atomic(path, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_readings_that_say_something() {
        let dir = tempfile::tempdir().unwrap();
        let path = paths::from_native(&dir.path().join("history.json")).unwrap();
        for (free, freed) in
            [(100 << 30, None), (100 << 30, None), (90 << 30, None), (90 << 30, Some(5)), (90 << 30, Some(7))]
        {
            record_in(&path, free, freed).unwrap();
        }
        let readings = load_from(&path).unwrap();
        assert_eq!((readings.len(), super::freed(&readings, 7)), (4, 12));
    }

    #[test]
    fn freed_counts_only_the_last_week() {
        let now = unix_now_f64() - SINCE_2001;
        let reading = |ago: f64, freed| Reading { date: now - ago, free: 0, freed };
        let days = 86_400.0;
        let readings =
            [reading(10.0 * days, Some(5)), reading(2.0 * days, Some(2)), reading(60.0, None), reading(60.0, Some(1))];
        assert_eq!(super::freed(&readings, 7), 3);
    }
}
