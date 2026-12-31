//! `.desktop` files, and GNOME's record of what was opened.

use std::collections::HashMap;

use super::Opened;
use crate::paths::{self, join};
use crate::walker;

/// An app as a menu shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    /// The file's name, without ".desktop".
    pub id: String,
    pub path: String,
    pub name: String,
    /// The program it starts, without its folder.
    pub program: String,
    /// It runs in a terminal, where people start it by name too.
    pub in_terminal: bool,
    pub snap: Option<String>,
}

/// The apps in `folder` that a menu shows.
pub(super) fn entries(folder: &str) -> Vec<Entry> {
    let mut files: Vec<String> = paths::names_in(folder).into_iter().filter(|n| n.ends_with(".desktop")).collect();
    files.sort();
    files
        .iter()
        .filter_map(|file| {
            let path = join(folder, file);
            parse(&path, &std::fs::read_to_string(paths::native(&path)).ok()?)
        })
        .collect()
}

pub(super) fn parse(path: &str, text: &str) -> Option<Entry> {
    let mut lines =
        text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['));
    let mut entry = Entry {
        id: paths::name(path).strip_suffix(".desktop")?.to_owned(),
        path: path.to_owned(),
        name: String::new(),
        program: String::new(),
        in_terminal: false,
        snap: None,
    };
    for (key, value) in lines.by_ref().filter_map(|l| l.split_once('=')) {
        let value = value.trim();
        match key.trim() {
            "Name" => entry.name = value.to_owned(),
            "Type" if value != "Application" => return None,
            "Hidden" | "NoDisplay" if value == "true" => return None,
            "Terminal" => entry.in_terminal = value == "true",
            "X-SnapInstanceName" => entry.snap = Some(value.to_owned()),
            "Exec" => entry.program = started(value),
            _ => {}
        }
    }
    (!entry.name.is_empty()).then_some(entry)
}

/// "firefox" for "env A=1 /usr/lib/firefox/firefox %u".
fn started(line: &str) -> String {
    let first = line.split_whitespace().find(|w| !w.contains('=') && *w != "env").unwrap_or("");
    let name = paths::name(first.trim_matches('"'));
    // Every script's interpreter is somebody's.
    if matches!(name, "sh" | "bash" | "flatpak" | "snap" | "java") || name.starts_with("python") {
        String::new()
    } else {
        name.to_owned()
    }
}

/// What GNOME Shell keeps for its list of often used apps: when a window of
/// each was last in front. Absent while "app usage" is off in Privacy.
#[derive(Debug, Default)]
pub(super) struct Seen {
    by_id: HashMap<String, i64>,
    /// When the file was last saved, which GNOME does while it's used.
    saved: Option<i64>,
}

const GNOME: &str = "GNOME, which notes the apps whose windows you use";

impl Seen {
    pub fn read(data: &str) -> Self {
        let path = join(data, "gnome-shell/application_state");
        let Ok(text) = std::fs::read_to_string(&path) else { return Self::default() };
        let saved = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        let saved = saved.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|t| t.as_secs() as i64);
        Self { by_id: parse_seen(&text), saved }
    }

    /// For a package with these apps in it. The record is only complete when
    /// it has all of them: one it lacks may be opened daily in a terminal.
    pub fn of(&self, apps: &[&Entry]) -> Option<Opened> {
        let seen: Vec<i64> = apps.iter().filter_map(|a| self.by_id.get(&a.id).copied()).collect();
        let at = seen.iter().copied().max()?;
        let has_all = seen.len() == apps.len() && !apps.iter().any(|a| a.in_terminal);
        Some(Opened { at, from: GNOME, is_complete: has_all && super::is_kept_up(self.saved) })
    }
}

/// `<application id="org.gnome.Maps.desktop" score="3" last-seen="1700000000"/>`
pub(super) fn parse_seen(text: &str) -> HashMap<String, i64> {
    let attribute = |tag: &str, name: &str| -> Option<String> {
        let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
        Some(rest.split_once('"')?.0.to_owned())
    };
    let mut seen = HashMap::new();
    for tag in text.split("<application ").skip(1).filter_map(|t| t.split_once('>')).map(|(tag, _)| format!(" {tag}")) {
        let id = attribute(&tag, "id").and_then(|id| id.strip_suffix(".desktop").map(str::to_owned));
        let at = attribute(&tag, "last-seen").and_then(|at| at.parse().ok()).map(walker::plausible);
        if let (Some(id), Some(at)) = (id, at.filter(|at| *at > 0)) {
            let latest = seen.entry(id).or_insert(at);
            *latest = at.max(*latest);
        }
    }
    seen
}
