//! Dates as text: "2026-12-31T10:00:00Z". Whole seconds since 1970 inside.

/// Days since 1970 → year, month, day.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day = z.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let in_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * in_year + 2) / 153;
    let (d, m) = (in_year - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    (year + era * 400 + i64::from(m <= 2), m, d)
}

fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let in_era = year.rem_euclid(400);
    let in_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    era * 146_097 + in_era * 365 + in_era / 4 - in_era / 100 + in_year - 719_468
}

pub fn to_iso(seconds: i64) -> String {
    let (year, month, day) = civil(seconds.div_euclid(86_400));
    let time = seconds.rem_euclid(86_400);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", time / 3600, time / 60 % 60, time % 60)
}

/// "Dec 31, 2026".
pub fn day(seconds: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (year, month, day) = civil(seconds.div_euclid(86_400));
    format!("{} {day}, {year}", MONTHS[month as usize - 1])
}

/// "2026-12-31T10:00:00Z", with fractions and offsets understood.
pub fn from_iso(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let rest = text.get(19..)?;
    let rest = rest.strip_prefix('.').map_or(rest, |r| r.trim_start_matches(|c: char| c.is_ascii_digit()));
    let offset = match rest.as_bytes() {
        [b'Z'] => 0,
        [sign @ (b'+' | b'-'), ..] => {
            let digits: String = rest[1..].chars().filter(char::is_ascii_digit).collect();
            let minutes = digits.get(..2)?.parse::<i64>().ok()? * 60 + digits.get(2..4)?.parse::<i64>().ok()?;
            if *sign == b'+' { minutes } else { -minutes }
        }
        _ => return None,
    };
    let date = days(number(0..4)?, number(5..7)?, number(8..10)?);
    Some(date * 86_400 + number(11..13)? * 3600 + number(14..16)? * 60 + number(17..19)? - offset * 60)
}

/// How far local time is ahead of UTC at that moment, in seconds.
pub fn local_offset(seconds: i64) -> i64 {
    crate::platform::local_offset(seconds)
}

/// "3 hours ago".
pub fn ago(seconds: i64) -> String {
    let passed = (crate::sync::unix_now() - seconds).max(0);
    let (number, unit) = match passed {
        0..60 => return "just now".into(),
        60..3600 => (passed / 60, "minute"),
        3600..86_400 => (passed / 3600, "hour"),
        86_400..2_592_000 => (passed / 86_400, "day"),
        2_592_000..31_536_000 => (passed / 2_592_000, "month"),
        _ => (passed / 31_536_000, "year"),
    };
    format!("{} ago", crate::system::plural(number as usize, unit))
}

/// For serde: `#[serde(with = "dates::iso")]`.
pub mod iso {
    use serde::{Deserialize, Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(seconds: &i64, output: S) -> Result<S::Ok, S::Error> {
        output.serialize_str(&super::to_iso(*seconds))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<i64, D::Error> {
        let text = String::deserialize(input)?;
        super::from_iso(&text).ok_or_else(|| de::Error::custom("not a date"))
    }
}

/// The same for a date that may be missing.
pub mod iso_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(seconds: &Option<i64>, output: S) -> Result<S::Ok, S::Error> {
        seconds.map(super::to_iso).serialize(output)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Option<i64>, D::Error> {
        Ok(Option::<String>::deserialize(input)?.and_then(|t| super::from_iso(&t)))
    }
}

/// Seconds between 1970 and 2001, where Swift's own dates start.
pub const SINCE_2001: f64 = 978_307_200.0;

/// For files the app writes with Swift's plain date format: seconds since
/// 2001, in and out.
pub mod since_2001 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(seconds: &i64, output: S) -> Result<S::Ok, S::Error> {
        output.serialize_f64(*seconds as f64 - super::SINCE_2001)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<i64, D::Error> {
        Ok((f64::deserialize(input)? + super::SINCE_2001) as i64)
    }
}

/// The same for a date that may be missing.
pub mod since_2001_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(seconds: &Option<i64>, output: S) -> Result<S::Ok, S::Error> {
        seconds.map(|s| s as f64 - super::SINCE_2001).serialize(output)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Option<i64>, D::Error> {
        Ok(Option::<f64>::deserialize(input)?.map(|s| (s + super::SINCE_2001) as i64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip() {
        for (seconds, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_798_711_200, "2026-12-31T10:00:00Z"),
            (-1, "1969-12-31T23:59:59Z"),
            (4_102_444_800, "2100-01-01T00:00:00Z"),
        ] {
            assert_eq!(to_iso(seconds), text);
            assert_eq!(from_iso(text), Some(seconds));
        }
        assert_eq!(from_iso("2026-12-31T12:30:00.123+02:30"), Some(1_798_711_200));
        assert_eq!((from_iso("yesterday"), from_iso("2026-12-31")), (None, None));
    }
}
