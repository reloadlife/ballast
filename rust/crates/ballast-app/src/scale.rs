//! Where a chart over time has its lines and its names, whatever it's of.

use ballast_core::dates;

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;
/// How far apart times under the chart can be.
const STEPS: [i64; 18] = [
    HOUR / 60,
    HOUR / 12,
    HOUR / 4,
    HOUR / 2,
    HOUR,
    2 * HOUR,
    3 * HOUR,
    6 * HOUR,
    12 * HOUR,
    DAY,
    2 * DAY,
    4 * DAY,
    7 * DAY,
    14 * DAY,
    30 * DAY,
    60 * DAY,
    120 * DAY,
    360 * DAY,
];

/// The amounts to draw a line at: from nothing, in up to four steps of a
/// round number, to just over the most there was.
pub fn steps(most: i64) -> Vec<i64> {
    let most = most.max(1);
    let round = (0..=18).flat_map(|zeros| [1, 2, 5].map(|digit| digit * 10i64.saturating_pow(zeros)));
    let step = round.into_iter().find(|step| *step > most / 4).unwrap_or(most);
    (0..=(most - 1) / step + 1).map(|i| i * step).collect()
}

/// Which of these, oldest first, is closest to a place between two times.
pub fn nearest<T>(list: &[T], at: impl Fn(&T) -> i64, (start, end): (i64, i64), across: f64) -> usize {
    let time = start + (across.clamp(0., 1.) * (end - start) as f64) as i64;
    let next = list.partition_point(|one| at(one) < time).min(list.len().saturating_sub(1));
    if next > 0 && time - at(&list[next - 1]) <= (at(&list[next]) - time).abs() { next - 1 } else { next }
}

/// The times to name between two, each with its name: round ones, and no
/// more than asked for.
pub fn times(first: i64, last: i64, most: usize) -> Vec<(i64, String)> {
    let offset = dates::local_offset(first);
    let (start, end) = (first + offset, last + offset);
    let fits = |step: &i64| end.div_euclid(*step) - (start - 1).div_euclid(*step) <= most as i64;
    let longest = STEPS[STEPS.len() - 1];
    let step = STEPS.into_iter().find(fits).unwrap_or_else(|| {
        let years = (2..).find(|years| fits(&(years * longest)));
        years.unwrap_or(1) * longest
    });
    let mut times = Vec::new();
    let mut local = (start - 1).div_euclid(step) * step + step;
    while local <= end {
        // Summer time can have begun or ended since the first.
        let at = local - dates::local_offset(local - offset);
        if (first..=last).contains(&at) {
            times.push((at, if local % DAY == 0 { short_day(local, step) } else { clock(local) }));
        }
        local += step;
    }
    times
}

/// "14:05", from local seconds.
pub fn clock(local: i64) -> String {
    let time = local.rem_euclid(DAY);
    format!("{:02}:{:02}", time / HOUR, time / 60 % 60)
}

/// "Dec 31", or "Dec 2026" where the days are far apart.
fn short_day(local: i64, step: i64) -> String {
    let day = dates::day(local);
    let (date, year) = day.split_once(", ").unwrap_or((&day, ""));
    let month = date.split(' ').next().unwrap_or(date);
    if step < 120 * DAY { date.to_owned() } else { format!("{month} {year}") }
}
