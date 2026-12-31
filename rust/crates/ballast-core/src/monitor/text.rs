//! The monitor's numbers as people read them.

/// "0 B/s", "420 KB/s", "14.2 MB/s", "1.10 GB/s".
pub fn rate(value: f64) -> String {
    let value = value.max(0.0);
    let short = |value: f64, unit: &str| {
        if value >= 100.0 { format!("{value:.0} {unit}") } else { format!("{value:.1} {unit}") }
    };
    match value {
        v if v < 1e3 => format!("{v:.0} B/s"),
        v if v < 1e6 => short(v / 1e3, "KB/s"),
        v if v < 1e9 => short(v / 1e6, "MB/s"),
        v => format!("{:.2} GB/s", v / 1e9),
    }
}

/// Memory counts in 1024s, as Activity Monitor and memory makers do: a 16 GB
/// computer has "16 GB", not 17.2.
pub fn memory(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let value = bytes as f64;
    let (mb, gb) = (value / KB / KB, value / KB / KB / KB);
    if gb >= 1.0 {
        let is_whole = (gb - gb.round()).abs() < 0.04 && gb >= 8.0;
        return if is_whole || gb >= 100.0 { format!("{} GB", gb.round()) } else { format!("{gb:.1} GB") };
    }
    if mb >= 1.0 {
        return if mb >= 10.0 { format!("{} MB", mb.round()) } else { format!("{mb:.1} MB") };
    }
    if value >= KB { format!("{} KB", (value / KB).round()) } else { "0 MB".into() }
}

/// "3d 14h", "5h 22m", "41m".
pub fn uptime(seconds: f64) -> String {
    let minutes = (seconds / 60.0).max(0.0) as u64;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short_and_readable() {
        for (value, expected) in [
            (0.0, "0 B/s"),
            (512.0, "512 B/s"),
            (12_500.0, "12.5 KB/s"),
            (420_000.0, "420 KB/s"),
            (4_200_000.0, "4.2 MB/s"),
            (1.5e9, "1.50 GB/s"),
        ] {
            assert_eq!(rate(value), expected);
        }
        const GB: u64 = 1 << 30;
        for (value, expected) in [
            (0, "0 MB"),
            (512 << 20, "512 MB"),
            (16 * GB, "16 GB"),
            ((13.4 * GB as f64) as u64, "13.4 GB"),
            (5 << 10, "5 KB"),
        ] {
            assert_eq!(memory(value), expected);
        }
        let minute = 60.0;
        assert_eq!(uptime(41.0 * minute), "41m");
        assert_eq!(uptime((5.0 * 60.0 + 22.0) * minute), "5h 22m");
        assert_eq!(uptime((3.0 * 1440.0 + 14.0 * 60.0 + 5.0) * minute), "3d 14h");
    }
}
