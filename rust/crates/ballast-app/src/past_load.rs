//! What the computer was busy with before: a chart of the readings every
//! monitor of Ballast's writes down, and the apps that stood out.

use ballast_core::monitor::history::{Event, History, INTERVAL, Point, Range};
use ballast_core::monitor::text as words;
use ballast_core::sync::unix_now;
use ballast_core::{Result, dates, format};

use crate::scale;

pub const TITLE: &str = "History";
pub const COLLECTING: &str =
    "Nothing to draw yet. A reading is kept every 15 seconds while this page is open, or the ballast command watches.";
pub const STOOD_OUT: &str = "Stood out";
/// Readings in the chart; more wouldn't show.
const POINTS: usize = 400;
const EVENTS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Processor,
    Memory,
    Heat,
    Network,
    Disk,
    Battery,
}

impl Metric {
    const ALL: [Self; 6] = [Self::Processor, Self::Memory, Self::Heat, Self::Network, Self::Disk, Self::Battery];

    pub fn title(self) -> &'static str {
        match self {
            Self::Processor => "Processor",
            Self::Memory => "Memory",
            Self::Heat => "Heat",
            Self::Network => "Network",
            Self::Disk => "Disk",
            Self::Battery => "Battery",
        }
    }

    /// What its lines are, where there are two.
    pub fn lines(self) -> Option<[&'static str; 2]> {
        match self {
            Self::Network => Some(["Down", "Up"]),
            Self::Disk => Some(["Read", "Written"]),
            _ => None,
        }
    }

    /// In per cent, degrees or bytes a second. None where it wasn't known.
    fn of(self, point: &Point) -> [Option<f64>; 2] {
        match self {
            Self::Processor => [Some(point.cpu * 100.), None],
            Self::Memory => [Some(point.memory_share * 100.), None],
            Self::Heat => [point.cpu_celsius, None],
            Self::Network => [Some(point.down), Some(point.up)],
            Self::Disk => [Some(point.disk_read), Some(point.disk_write)],
            Self::Battery => [point.battery.map(|percent| percent as f64), None],
        }
    }

    pub fn amount(self, value: f64) -> String {
        match self {
            Self::Processor | Self::Memory | Self::Battery => format!("{value:.0}%"),
            Self::Heat => format!("{value:.0} °C"),
            Self::Network | Self::Disk => words::rate(value),
        }
    }
}

/// What was written down in the last hour, or whatever was asked for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Past {
    /// Oldest first.
    points: Vec<Point>,
    /// The newest first.
    pub events: Vec<Event>,
}

pub fn read(range: Range) -> Result<Past> {
    let (history, now) = (History::default(), unix_now());
    Ok(Past { points: history.points(range, POINTS, now)?, events: history.events(range, EVENTS, now)? })
}

impl Past {
    pub fn of(points: Vec<Point>, events: Vec<Event>) -> Self {
        Self { points, events }
    }

    /// From when to when. None until there's something to compare.
    fn ends(&self) -> Option<(i64, i64)> {
        let (first, last) = (self.points.first()?.at, self.points.last()?.at);
        (last > first).then_some((first, last))
    }

    /// What there is a line of. Nothing until there are two times.
    pub fn metrics(&self) -> Vec<Metric> {
        let is_known = |metric: &Metric| self.points.iter().filter(|p| metric.of(p)[0].is_some()).count() > 1;
        if self.ends().is_none() { Vec::new() } else { Metric::ALL.into_iter().filter(is_known).collect() }
    }

    fn values(&self, metric: Metric, line: usize) -> impl Iterator<Item = f64> {
        self.points.iter().filter_map(move |point| metric.of(point)[line])
    }

    fn peak(&self, metric: Metric) -> f64 {
        self.values(metric, 0).chain(self.values(metric, 1)).fold(0., f64::max)
    }

    /// The amounts to draw a line at; the last is the top.
    pub fn amounts(&self, metric: Metric) -> Vec<f64> {
        match metric {
            Metric::Processor | Metric::Memory | Metric::Battery => vec![0., 50., 100.],
            Metric::Heat => vec![0., 50., self.peak(metric).max(100.)],
            // Less than a kilobyte a second is nothing, and not a mountain.
            _ => scale::steps(self.peak(metric).max(1_000.) as i64).into_iter().map(|step| step as f64).collect(),
        }
    }

    /// Where a line goes, from 0 to 1 both ways. In parts: where nobody was
    /// watching there's no line.
    pub fn line(&self, metric: Metric, line: usize) -> Vec<Vec<[f64; 2]>> {
        let Some((first, last)) = self.ends() else { return Vec::new() };
        let top = self.amounts(metric).last().copied().unwrap_or(1.);
        // Each point can stand for several readings, so a pause is what's
        // much longer than they are apart on the whole.
        let mut apart: Vec<i64> = self.points.windows(2).map(|pair| pair[1].at - pair[0].at).collect();
        apart.sort_unstable();
        let pause = (apart[apart.len() / 2] * 4).max(INTERVAL as i64 * 6);
        let (mut parts, mut before) = (Vec::<Vec<[f64; 2]>>::new(), None);
        for point in &self.points {
            let Some(value) = metric.of(point)[line] else { continue };
            if before.is_none_or(|before| point.at - before > pause) {
                parts.push(Vec::new());
            }
            before = Some(point.at);
            let across = (point.at - first) as f64 / (last - first) as f64;
            parts.last_mut().unwrap().push([across, (value / top).clamp(0., 1.)]);
        }
        parts
    }

    pub fn across(&self, at: i64) -> f64 {
        self.ends().map_or(0., |(first, last)| (at - first) as f64 / (last - first) as f64)
    }

    pub fn times(&self, most: usize) -> Vec<(i64, String)> {
        self.ends().map_or(Vec::new(), |(first, last)| scale::times(first, last, most))
    }

    /// The reading closest to a place on the chart, and where that is.
    pub fn nearest(&self, metric: Metric, across: f64) -> Option<(f64, [Option<f64>; 2], String)> {
        let point = &self.points[scale::nearest(&self.points, |point| point.at, self.ends()?, across)];
        let top = self.amounts(metric).last().copied().unwrap_or(1.);
        let heights = metric.of(point).map(|value| value.map(|value| (value / top).clamp(0., 1.)));
        Some((self.across(point.at), heights, self.says(metric, point)))
    }

    fn says(&self, metric: Metric, point: &Point) -> String {
        let local = point.at + dates::local_offset(point.at);
        let amounts = metric.of(point).map(|value| value.map(|value| metric.amount(value)));
        let what = match (metric.lines(), amounts) {
            (Some([a, b]), [Some(first), Some(second)]) => {
                format!("{first} {}, {second} {}", a.to_lowercase(), b.to_lowercase())
            }
            (_, [Some(amount), _]) if metric == Metric::Memory => {
                format!("{amount}, {}", words::memory(point.memory_used.max(0) as u64))
            }
            (_, [Some(amount), _]) => amount,
            _ => "not known".into(),
        };
        let fan = point.fan_rpm.filter(|rpm| metric == Metric::Heat && *rpm > 0);
        let fan = fan.map_or(String::new(), |rpm| format!(", fan at {} RPM", format::count(rpm)));
        let top = point.top_app.as_ref().filter(|_| matches!(metric, Metric::Processor | Metric::Memory));
        let top = top.map_or(String::new(), |app| format!(" · mostly {app}"));
        format!("{}, {} · {what}{fan}{top}", dates::day(local), scale::clock(local))
    }

    /// Under the title, while nothing is pointed at.
    pub fn note(&self, metric: Metric) -> String {
        let values: Vec<f64> = self.values(metric, 0).collect();
        let mean = values.iter().sum::<f64>() / values.len().max(1) as f64;
        match metric {
            Metric::Battery => {
                let least = values.iter().copied().fold(100., f64::min);
                format!("{} at most, {} at least", metric.amount(self.peak(metric)), metric.amount(least))
            }
            Metric::Network | Metric::Disk => format!("{} at most", metric.amount(self.peak(metric))),
            _ => format!("{} at most, {} on average", metric.amount(self.peak(metric)), metric.amount(mean)),
        }
    }

    /// For who can't see the line.
    pub fn summary(&self, metric: Metric) -> String {
        let since = self.points.first().map_or(String::new(), |point| dates::ago(point.at));
        format!("{} since {since}: {}", metric.title(), self.note(metric))
    }
}

#[cfg(test)]
pub mod tests {
    use ballast_core::monitor::groups::Severity;

    use super::*;

    const START: i64 = 1_798_000_000;

    fn point(at: i64, cpu: f64) -> Point {
        Point { at: START + at, cpu, top_app: Some("rustc".into()), ..Point::default() }
    }

    /// An hour with a pause in it, a laptop's battery, and an app that stood out.
    pub fn hour() -> Past {
        let list = (0..240).filter(|i| !(80..120).contains(i));
        let points = list.map(|i| Point {
            memory_share: 0.5,
            memory_used: 8 << 30,
            down: 4e6 * (i % 7) as f64,
            up: 1e6,
            battery: Some(90 - i / 10),
            ..point(i * 15, (i % 10) as f64 / 10.)
        });
        let event = Event {
            at: START + 900,
            app: "a compiler with a name that is longer than any window is wide, and then some".into(),
            summary: "312% CPU".into(),
            severity: Severity::Critical,
            cpu: 312.,
            memory: 1 << 30,
        };
        Past::of(points.collect(), vec![event])
    }

    #[test]
    fn only_what_was_measured_can_be_chosen() {
        use Metric::*;
        assert_eq!(hour().metrics(), [Processor, Memory, Network, Disk, Battery], "no sensor, no heat");
        assert!(Past::default().metrics().is_empty());
        assert!(Past::of(vec![point(0, 1.)], vec![]).metrics().is_empty(), "one reading is no line");
    }

    #[test]
    fn a_pause_breaks_the_line() {
        let past = hour();
        let line = past.line(Metric::Processor, 0);
        assert_eq!(line.iter().map(Vec::len).collect::<Vec<_>>(), [80, 120]);
        assert!((line[0][0][0], line[1].last().unwrap()[0]) == (0., 1.));
        assert!(line.iter().flatten().all(|[x, y]| (0. ..=1.).contains(x) && (0. ..=1.).contains(y)));
        // Readings that stand for many are as far apart as they always are.
        let week = Past::of((0..400).map(|i| point(i * 1_500, 0.5)).collect(), vec![]);
        assert_eq!(week.line(Metric::Processor, 0).len(), 1);
    }

    #[test]
    fn the_top_holds_the_highest() {
        let past = hour();
        assert_eq!(past.amounts(Metric::Network).last(), Some(&30e6));
        assert_eq!(past.amounts(Metric::Disk).last(), Some(&1e3), "nothing written is a flat line");
        assert_eq!(past.line(Metric::Network, 1)[0][0][1], 1e6 / 30e6);
    }

    #[test]
    fn what_is_pointed_at_says_what_it_was() {
        let past = hour();
        let says = |metric, across| past.nearest(metric, across).unwrap().2;
        assert!(says(Metric::Processor, 0.).ends_with("0% · mostly rustc"));
        assert!(says(Metric::Memory, 1.).ends_with("50%, 8 GB · mostly rustc"));
        assert!(says(Metric::Network, 15. / 3_585.).ends_with("4.0 MB/s down, 1.0 MB/s up"));
        assert_eq!(past.note(Metric::Battery), "90% at most, 67% at least");
        assert!(Past::default().nearest(Metric::Processor, 0.5).is_none());
    }
}
