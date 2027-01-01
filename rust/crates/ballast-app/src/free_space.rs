//! Free space over time: a chart of what scans and cleanups wrote down.

use ballast_core::{dates, format, readings};

use crate::scale;

pub const TITLE: &str = "Free space over time";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    /// Unix seconds.
    pub at: i64,
    pub free: i64,
    /// What a cleanup gave back at that moment.
    pub freed: i64,
}

impl Point {
    pub fn says(&self) -> String {
        let local = self.at + dates::local_offset(self.at);
        let (day, time, free) = (dates::day(local), scale::clock(local), format::bytes(self.free));
        let freed = if self.freed > 0 { format!(" · {} freed", format::bytes(self.freed)) } else { String::new() };
        format!("{day}, {time} · {free} free{freed}")
    }
}

/// Oldest first, and never fewer than two at different times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeSpace {
    points: Vec<Point>,
}

/// None until there's something to compare.
pub fn read() -> Option<FreeSpace> {
    let point = |r: &readings::Reading| Point { at: r.unix_date(), free: r.free, freed: r.freed.unwrap_or(0) };
    FreeSpace::of(readings::load().iter().map(point).collect())
}

impl FreeSpace {
    pub fn of(mut points: Vec<Point>) -> Option<Self> {
        // A clock that was put right can have written them out of order.
        points.sort_by_key(|point| point.at);
        (points.last()?.at > points.first()?.at).then_some(Self { points })
    }

    pub fn points(&self) -> &[Point] {
        &self.points
    }

    fn ends(&self) -> (Point, Point) {
        (self.points[0], self.points[self.points.len() - 1])
    }

    /// Under the title, while nothing is pointed at.
    pub fn note(&self) -> String {
        match self.points.iter().map(|point| point.freed).sum::<i64>() {
            0 => "Each scan and each cleanup writes it down.".into(),
            freed => format!("{} freed with Ballast", format::bytes(freed)),
        }
    }

    /// For who can't see the line.
    pub fn summary(&self) -> String {
        let (first, last) = self.ends();
        let day = dates::day(first.at + dates::local_offset(first.at));
        format!("{TITLE}: {} on {day}, {} now", format::bytes(first.free), format::bytes(last.free))
    }

    /// Where a time is, from 0 at the left to 1 at the right.
    pub fn across(&self, at: i64) -> f64 {
        let (first, last) = self.ends();
        (at - first.at) as f64 / (last.at - first.at) as f64
    }

    /// The reading closest to a place on the line.
    pub fn nearest(&self, across: f64) -> usize {
        let (first, last) = self.ends();
        scale::nearest(&self.points, |point| point.at, (first.at, last.at), across)
    }

    /// The sizes to draw a line at.
    pub fn sizes(&self) -> Vec<i64> {
        scale::steps(self.points.iter().map(|point| point.free).max().unwrap_or(0))
    }

    /// What a line is called.
    pub fn size(size: i64) -> String {
        if size == 0 { "0".into() } else { format::bytes(size) }
    }

    /// The times to name under the line.
    pub fn times(&self, most: usize) -> Vec<(i64, String)> {
        let (first, last) = self.ends();
        scale::times(first.at, last.at, most)
    }

    /// Which readings the line has to go through when it's so many dots
    /// wide: the ends, and the lowest and the highest at each place.
    pub fn line(&self, width: usize) -> Vec<usize> {
        let mut kept: Vec<usize> = Vec::new();
        let place = |i: &usize| (self.across(self.points[*i].at) * width as f64) as usize;
        let all: Vec<usize> = (0..self.points.len()).collect();
        for here in all.chunk_by(|a, b| place(a) == place(b)) {
            let lowest = here.iter().copied().min_by_key(|i| self.points[*i].free);
            let highest = here.iter().copied().max_by_key(|i| self.points[*i].free);
            kept.extend([lowest, highest].into_iter().flatten());
        }
        kept.extend([0, self.points.len() - 1]);
        kept.sort_unstable();
        kept.dedup();
        kept
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const GB: i64 = 1_000_000_000;
    const HOUR: i64 = 3_600;

    /// One reading an hour.
    pub fn hourly(free: &[i64]) -> FreeSpace {
        let point = |(i, free): (usize, &i64)| Point { at: 1_798_000_000 + i as i64 * HOUR, free: *free, freed: 0 };
        FreeSpace::of(free.iter().enumerate().map(point).collect()).unwrap()
    }

    #[test]
    fn a_line_needs_two_times() {
        let point = |at| Point { at, free: GB, freed: 0 };
        assert!(FreeSpace::of(Vec::new()).is_none() && FreeSpace::of(vec![point(5), point(5)]).is_none());
        let two = FreeSpace::of(vec![point(9), point(5)]).unwrap();
        assert_eq!(two.points()[0].at, 5, "oldest first");
    }

    #[test]
    fn sizes_are_round_and_hold_the_highest() {
        for (most, step) in [(9_420, 5_000), (100, 50), (101, 50), (10, 5), (195_400, 50_000), (62_000, 20_000)] {
            let sizes = hourly(&[0, most * 1_000_000]).sizes();
            assert_eq!(sizes[1], step * 1_000_000, "{most}");
            assert!(sizes[0] == 0 && *sizes.last().unwrap() >= most * 1_000_000 && sizes.len() <= 5, "{sizes:?}");
        }
        assert!(hourly(&[0, 0]).sizes().len() >= 2, "a full disk still has a scale");
    }

    #[test]
    fn times_fit_however_long_it_was() {
        for hours in [2, 5, 30, 24 * 9, 24 * 90, 24 * 800, 24 * 9_000] {
            for most in [2, 4, 6] {
                let times = hourly(&vec![GB; hours + 1]).times(most);
                assert!(times.len() <= most, "{hours} hours, at most {most}: {times:?}");
                assert!(times.windows(2).all(|pair| pair[0].0 < pair[1].0 && pair[0].1 != pair[1].1));
            }
        }
        assert!(!hourly(&[GB; 24 * 9]).times(6).is_empty());
        assert!(hourly(&[GB; 2]).times(6).len() > 2, "an hour has quarters");
    }

    #[test]
    fn what_is_pointed_at_is_the_closest_reading() {
        let space = hourly(&[GB, 2 * GB, 3 * GB]);
        let nearest = [-1., 0.2, 0.3, 0.7, 0.8, 2.].map(|across| space.nearest(across));
        assert_eq!(nearest, [0, 0, 1, 1, 2, 2]);
        assert!(space.points()[1].says().ends_with("2 GB free"));
        assert!(Point { freed: GB, ..space.points()[1] }.says().ends_with("2 GB free · 1 GB freed"));
    }

    #[test]
    fn a_long_line_keeps_its_ends_and_its_extremes() {
        let mut free = vec![5 * GB; 2_000];
        (free[700], free[1_300]) = (GB, 9 * GB);
        let space = hourly(&free);
        let line = space.line(300);
        assert!(line.len() <= 602 && line.is_sorted(), "{}", line.len());
        assert!([0, 700, 1_300, 1_999].iter().all(|i| line.contains(i)));
        assert_eq!(hourly(&[1, 2, 3]).line(300), [0, 1, 2]);
    }
}
