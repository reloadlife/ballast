//! Rates and shares out of two readings of counters.

/// One core's time, in whatever unit the system counts. The counters wrap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ticks {
    pub user: u32,
    pub system: u32,
    pub idle: u32,
    pub nice: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Load {
    pub total: f64,
    pub user: f64,
    pub system: f64,
    pub per_core: Vec<f64>,
}

pub fn load(previous: &[Ticks], current: &[Ticks]) -> Load {
    // A core that came or went moves the others: start over.
    if previous.len() != current.len() {
        return Load { per_core: vec![0.0; current.len()], ..Load::default() };
    }
    let (mut user, mut system, mut idle) = (0u64, 0u64, 0u64);
    let mut per_core = Vec::with_capacity(current.len());
    for (p, c) in previous.iter().zip(current) {
        let used = u64::from(c.user.wrapping_sub(p.user)) + u64::from(c.nice.wrapping_sub(p.nice));
        let kernel = u64::from(c.system.wrapping_sub(p.system));
        let rest = u64::from(c.idle.wrapping_sub(p.idle));
        per_core.push(share(used + kernel, used + kernel + rest));
        user += used;
        system += kernel;
        idle += rest;
    }
    let all = user + system + idle;
    Load { total: share(user + system, all), user: share(user, all), system: share(system, all), per_core }
}

fn share(part: u64, whole: u64) -> f64 {
    if whole == 0 { 0.0 } else { part as f64 / whole as f64 }
}

/// Bytes a second. A counter that went back started over, and two readings
/// close together say nothing.
pub fn rate(previous: u64, current: u64, elapsed: f64) -> f64 {
    if elapsed > 0.05 && current >= previous { (current - previous) as f64 / elapsed } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticks(user: u32, system: u32, idle: u32) -> Ticks {
        Ticks { user, system, idle, nice: 0 }
    }
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn load_is_per_core_and_together() {
        let load = load(&[ticks(100, 50, 850), ticks(200, 100, 700)], &[ticks(150, 75, 875), ticks(210, 115, 775)]);
        assert!(close(load.per_core[0], 0.75) && close(load.per_core[1], 0.25));
        assert!(close(load.total, 0.5) && close(load.user, 0.3) && close(load.system, 0.2));
    }

    #[test]
    fn counters_may_wrap_and_cores_may_come_and_go() {
        assert_eq!(load(&[], &[]), Load::default());
        assert!(close(load(&[ticks(u32::MAX - 10, 0, 0)], &[ticks(9, 20, 60)]).total, 0.4));
        assert_eq!(load(&[ticks(1, 1, 1)], &[ticks(9, 9, 9); 2]).per_core, [0.0, 0.0]);
    }

    #[test]
    fn rates_survive_resets_and_short_gaps() {
        assert_eq!(rate(1_000, 6_000, 2.0), 2_500.0);
        assert_eq!(rate(6_000, 1_000, 2.0), 0.0);
        assert_eq!(rate(0, 100_000, 0.01), 0.0);
    }
}
