//! Numbers as people read them.

/// Decimal, as Finder and drive makers count: "1.5 GB", "312 MB", "0 KB".
pub fn bytes(bytes: i64) -> String {
    const UNITS: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];
    let sign = if bytes < 0 { "-" } else { "" };
    let mut value = bytes.unsigned_abs() as f64 / 1000.0;
    if value == 0.0 {
        return "0 KB".into();
    }
    if value < 1.0 {
        return format!("{sign}{} bytes", bytes.unsigned_abs());
    }
    let mut unit = 0;
    // 999.95 MB would print as "1000.0 MB".
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    let decimals = match unit {
        0 => 0,
        1 => 1,
        _ => 2,
    };
    let text = format!("{value:.decimals$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    format!("{sign}{text} {}", UNITS[unit])
}

/// 1234567 → "1,234,567".
pub fn count(number: i64) -> String {
    let digits = number.unsigned_abs().to_string();
    let mut out = String::from(if number < 0 { "-" } else { "" });
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_counts_read_naturally() {
        for (value, expected) in [
            (0, "0 KB"),
            (500, "500 bytes"),
            (1_000, "1 KB"),
            (12_345, "12 KB"),
            (1_500_000, "1.5 MB"),
            (999_999_999, "1 GB"),
            (1_234_000_000, "1.23 GB"),
            (2_000_000_000_000, "2 TB"),
            (-1_500_000, "-1.5 MB"),
        ] {
            assert_eq!(bytes(value), expected);
        }
        assert_eq!(
            (count(1_234_567).as_str(), count(999).as_str(), count(-1000).as_str()),
            ("1,234,567", "999", "-1,000")
        );
    }
}
