/// Which system's rules, tables and folders apply. Everything that decides
/// what may be cleaned takes it as a value, so each system's rules are
/// tested on all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum System {
    Mac,
    Linux,
    Windows,
}

impl System {
    pub const CURRENT: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Linux
    };

    /// "Foo" and "foo" are one file.
    pub fn ignores_case(self) -> bool {
        self != Self::Linux
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Mac => "macOS",
            Self::Linux => "Linux",
            Self::Windows => "Windows",
        }
    }
}

/// One path component against a pattern with `*`, `?` and `[…]`.
pub fn glob(pattern: &str, name: &str, ignore_case: bool) -> bool {
    let fold = |c: char| if ignore_case { c.to_lowercase().next().unwrap_or(c) } else { c };
    let pattern: Vec<char> = pattern.chars().map(fold).collect();
    let name: Vec<char> = name.chars().map(fold).collect();
    let (mut p, mut n) = (0, 0);
    // Where to come back to when the characters after a `*` don't fit.
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        let next = match pattern.get(p) {
            Some('*') => {
                star = Some((p + 1, n));
                p += 1;
                continue;
            }
            Some('?') => Some(p + 1),
            Some('[') => class(&pattern[p..], name[n]).map(|used| p + used),
            Some(c) => (*c == name[n]).then_some(p + 1),
            None => None,
        };
        match (next, star) {
            (Some(next), _) => (p, n) = (next, n + 1),
            (None, Some((after, from))) => {
                star = Some((after, from + 1));
                (p, n) = (after, from + 1);
            }
            (None, None) => return false,
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// The length of the `[…]` at the start of `pattern` if it accepts `c`.
fn class(pattern: &[char], c: char) -> Option<usize> {
    let end = 2 + pattern.get(2..)?.iter().position(|c| *c == ']')?;
    let negated = matches!(pattern[1], '!' | '^');
    let set = &pattern[1 + usize::from(negated)..end];
    let mut found = false;
    let mut at = 0;
    while at < set.len() {
        if at + 2 < set.len() && set[at + 1] == '-' {
            found |= (set[at]..=set[at + 2]).contains(&c);
            at += 3;
        } else {
            found |= set[at] == c;
            at += 1;
        }
    }
    (found != negated).then_some(end + 1)
}

/// Text for "1 item" and "2 items".
pub(crate) fn plural(count: usize, one: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {one}s") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_one_component() {
        for (pattern, name, expected) in [
            ("*", "", true),
            ("*.photoslibrary", "My.photoslibrary", true),
            ("*.photoslibrary", "x.photos", false),
            ("PyCharm*", "PyCharmCE2024.1", true),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("[0-9]*", "12.3", true),
            ("[0-9]*", "x1", false),
            ("[!a]b", "cb", true),
            ("*a*b", "xaybab", true),
            ("abc", "ABC", false),
        ] {
            assert_eq!(glob(pattern, name, false), expected, "{pattern} {name}");
        }
        assert!(glob("cache*", "CacheStorage", true));
    }
}
