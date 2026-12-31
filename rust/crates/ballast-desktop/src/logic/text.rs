//! Words the pages share.

/// What this system calls it.
pub const TRASH: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

pub fn plural(count: usize, one: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        _ => format!("{} {one}s", ballast_core::format::count(count as i64)),
    }
}

/// "a", "a and b", "a, b and c".
pub fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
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
    if unix < 631_152_000 { "—".into() } else { ballast_core::dates::ago(unix) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_like_a_sentence() {
        assert_eq!((plural(1, "item"), plural(1200, "item")), ("1 item".into(), "1,200 items".into()));
        assert_eq!(list(&["Chrome", "Slack", "Code"]), "Chrome, Slack and Code");
        assert_eq!((list(&["Chrome"]), list(&[])), ("Chrome".into(), String::new()));
        assert_eq!([percent(0, 10), percent(1, 1000), percent(1, 3), percent(1, 0)], ["0%", "<1%", "33%", "0%"]);
        assert_eq!((changed(0), changed(315_532_801)), ("—".into(), "—".into()));
    }
}
