//! Words the pages share.

use ballast_core::paths;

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

/// Whether what was typed is the word a question asks for, as the command
/// line takes it.
pub fn is_typed(word: &str, typed: &str) -> bool {
    !word.is_empty() && typed.trim() == word
}

/// A folder as someone types it: `~` is their home, and either slash will do.
pub fn typed_folder(typed: &str) -> String {
    let typed = typed.trim();
    let full = match typed.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("{}{rest}", paths::home()),
        _ => typed.to_owned(),
    };
    paths::normalize_separators(&full).into_owned()
}

/// The `ballast` command that came with the app, for lines to be run by
/// hand. An administrator's PATH may not have it.
pub fn command() -> String {
    let name = if cfg!(windows) { "ballast.exe" } else { "ballast" };
    let beside = std::env::current_exe().ok().and_then(|app| {
        let folder = app.parent()?;
        [folder.join(name), folder.join("cli").join(name)].into_iter().find(|p| p.is_file())
    });
    beside.and_then(|p| p.into_os_string().into_string().ok()).unwrap_or_else(|| "ballast".into())
}

/// A line for a terminal that belongs to an administrator.
pub fn as_administrator(program: &str, arguments: &[&str]) -> String {
    let is_plain = |c: char| c.is_alphanumeric() || "/\\:._-@+=".contains(c);
    let quoted = |part: &&str| match () {
        // A backslash means something else to a shell than to Windows.
        () if part.chars().all(|c| is_plain(c) && (cfg!(windows) || c != '\\')) => (*part).to_owned(),
        () if cfg!(windows) => format!("\"{part}\""),
        () => format!("'{}'", part.replace('\'', r"'\''")),
    };
    let line: Vec<String> = [&program].into_iter().chain(arguments).map(quoted).collect();
    format!("{}{}", if cfg!(windows) { "" } else { "sudo " }, line.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_whole_word_counts() {
        assert!(is_typed("remove 3", " remove 3 "));
        assert!(!is_typed("remove 3", "remove") && !is_typed("delete", "Delete") && !is_typed("", ""));
    }

    #[test]
    fn a_line_for_a_terminal_keeps_its_parts_together() {
        let line = as_administrator("/opt/my apps/ballast", &["snapshots", "remove", "snapper:root:12", "it's $x"]);
        let expected = if cfg!(windows) {
            r#""/opt/my apps/ballast" snapshots remove snapper:root:12 "it's $x""#
        } else {
            r"sudo '/opt/my apps/ballast' snapshots remove snapper:root:12 'it'\''s $x'"
        };
        assert_eq!(line, expected);
    }

    #[test]
    fn a_typed_folder_can_start_at_home() {
        let home = paths::home();
        assert_eq!(typed_folder(" ~/Pictures "), format!("{home}/Pictures"));
        assert_eq!((typed_folder("~"), typed_folder("/a~b")), (home.to_owned(), "/a~b".into()));
    }

    #[test]
    fn reads_like_a_sentence() {
        assert_eq!((plural(1, "item"), plural(1200, "item")), ("1 item".into(), "1,200 items".into()));
        assert_eq!((plural(2, "copy"), plural(2, "day")), ("2 copies".into(), "2 days".into()));
        assert_eq!([percent(0, 10), percent(1, 1000), percent(1, 3), percent(1, 0)], ["0%", "<1%", "33%", "0%"]);
        assert_eq!((changed(0), changed(315_532_801)), ("—".into(), "—".into()));
    }
}
