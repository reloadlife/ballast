//! The Performance page's figures: which apps it lists, and the last minutes
//! of each reading.

use std::collections::VecDeque;

use ballast_core::monitor::groups::Group;
use ballast_core::monitor::snapshot::Snapshot;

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

/// The apps that use the most, as places in the snapshot.
pub fn busiest(groups: &[Group], sort: Sort, count: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..groups.len()).collect();
    if sort == Sort::Memory {
        order.sort_by_key(|i| std::cmp::Reverse(groups[*i].memory));
    }
    order.truncate(count);
    order
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let group = |cpu: f64, memory: u64| Group { cpu, memory, ..Group::default() };
        let groups = [group(9., 1), group(5., 7), group(1., 3)];
        assert_eq!(busiest(&groups, Sort::Processor, 2), [0, 1]);
        assert_eq!(busiest(&groups, Sort::Memory, 9), [1, 2, 0]);
    }
}
