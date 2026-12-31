//! Text for people: in the order they expect, and safe to print.

use std::cmp::Ordering;

use crate::system::System;

/// "go@1.9" before "go@1.20", and "Zed" after "age": how file managers sort.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let (Some(x), Some(y)) = (left.peek().copied(), right.peek().copied()) else {
            // The same but for capitals or leading zeros: still one order.
            return left.peek().is_some().cmp(&right.peek().is_some()).then_with(|| a.cmp(b));
        };
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let number = |from: &mut std::iter::Peekable<std::str::Chars>| {
                let mut digits = String::new();
                while let Some(digit) = from.next_if(char::is_ascii_digit) {
                    digits.push(digit);
                }
                digits.trim_start_matches('0').to_owned()
            };
            let (x, y) = (number(&mut left), number(&mut right));
            x.len().cmp(&y.len()).then_with(|| x.cmp(&y))
        } else {
            left.next();
            right.next();
            x.to_lowercase().cmp(y.to_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// Names that others chose (a branch, a photo, a path) for a terminal: a
/// control character in one could rewrite what's on screen.
pub fn plain(text: &str) -> String {
    let is_unsafe = |c: char| {
        c.is_control() || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    };
    text.chars().map(|c| if is_unsafe(c) { '\u{FFFD}' } else { c }).collect()
}

/// "Safari", "Safari and Xcode", "Safari, Xcode, and Mail".
pub fn list<S: AsRef<str>>(names: &[S]) -> String {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [one, two] => format!("{one} and {two}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// A line for a terminal that belongs to an administrator: a Command Prompt
/// on Windows. PowerShell wants an `&` before a program in quotes.
pub fn as_administrator(program: &str, arguments: &[&str]) -> String {
    line_for(System::CURRENT, program, arguments)
}

fn line_for(system: System, program: &str, arguments: &[&str]) -> String {
    let is_windows = system == System::Windows;
    let is_plain = |c: char| c.is_alphanumeric() || "/\\:._-@+=".contains(c);
    let quoted = |part: &&str| match () {
        // A backslash means something else to a shell than to Windows.
        () if part.chars().all(|c| is_plain(c) && (is_windows || c != '\\')) => (*part).to_owned(),
        () if is_windows => format!("\"{part}\""),
        () => format!("'{}'", part.replace('\'', r"'\''")),
    };
    let line: Vec<String> = [&program].into_iter().chain(arguments).map(quoted).collect();
    format!("{}{}", if is_windows { "" } else { "sudo " }, line.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_for_an_administrator_works_where_it_is_pasted() {
        let line = ["snapshots", "remove", "restore-point:12", "shadow:{1-2}"];
        assert_eq!(
            line_for(System::Windows, r"C:\Program Files\ballast.exe", &line),
            r#""C:\Program Files\ballast.exe" snapshots remove restore-point:12 "shadow:{1-2}""#
        );
        assert_eq!(
            line_for(System::Linux, "/opt/ballast", &["remove", "it's $x"]),
            r"sudo /opt/ballast remove 'it'\''s $x'"
        );
    }

    #[test]
    fn sorts_as_people_do() {
        let mut names = ["node@22", "Zed", "node@8", "age", "node", "a10", "a9", "a09"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["a09", "a9", "a10", "age", "node", "node@8", "node@22", "Zed"]);
    }

    #[test]
    fn names_cannot_draw_on_the_terminal() {
        assert_eq!(plain("a\x1b[2Jb\nc\u{202E}d é"), "a\u{FFFD}[2Jb\u{FFFD}c\u{FFFD}d é");
        assert_eq!((list(&["a", "b"]), list(&["a", "b", "c"])), ("a and b".into(), "a, b, and c".into()));
    }
}
