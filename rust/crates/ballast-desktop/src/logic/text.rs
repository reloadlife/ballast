//! Words the pages share.

/// What this system calls it.
pub const TRASH: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

pub fn plural(count: usize, one: &str) -> String {
    let number = ballast_core::format::count(count as i64);
    match one.strip_suffix('y') {
        _ if count == 1 => format!("1 {one}"),
        // "copies", but "days".
        Some(stem) if !stem.ends_with(['a', 'e', 'o', 'u']) => format!("{number} {stem}ies"),
        _ => format!("{number} {one}s"),
    }
}

/// "12 of 40", for a share of a whole that can be zero.
pub fn percent(part: i64, whole: i64) -> String {
    if whole <= 0 {
        return "0%".into();
    }
    let share = part.max(0) as f64 / whole as f64 * 100.0;
    if share > 0.0 && share < 1.0 { "<1%".into() } else { format!("{share:.0}%") }
}

/// Folder names with the drive's own separator, as people know them.
pub fn path(path: &str) -> String {
    let short = ballast_core::paths::abbreviated(path);
    if cfg!(windows) { short.replace('/', "\\") } else { short }
}

/// When something changed. 1970 and 1980 are how package managers and
/// archives say "unknown".
pub fn changed(unix: i64) -> String {
    known(unix).map_or("—".into(), ballast_core::dates::ago)
}

pub fn known(unix: i64) -> Option<i64> {
    Some(unix).filter(|at| *at >= 631_152_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_like_a_sentence() {
        assert_eq!((plural(1, "item"), plural(1200, "item")), ("1 item".into(), "1,200 items".into()));
        assert_eq!((plural(2, "copy"), plural(2, "day")), ("2 copies".into(), "2 days".into()));
        assert_eq!([percent(0, 10), percent(1, 1000), percent(1, 3), percent(1, 0)], ["0%", "<1%", "33%", "0%"]);
        assert_eq!((changed(0), changed(315_532_801)), ("—".into(), "—".into()));
    }
}
