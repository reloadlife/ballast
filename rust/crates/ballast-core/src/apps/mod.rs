//! Which apps are installed and which are open right now.

mod bundle;
mod data;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

use serde::Serialize;

use crate::paths;

pub use bundle::{AppBundle, Lock, bundles};
pub use data::data_folders;
#[cfg(target_os = "macos")]
pub use macos::last_used;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningApp {
    pub name: String,
    /// Bundle identifier, desktop file or Flatpak id, or the program's name.
    pub id: String,
    pub pid: u32,
    /// The app bundle on macOS, the program elsewhere.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledApp {
    pub name: String,
    pub id: String,
}

/// Where apps and their data live on macOS. Tests point it at a temporary
/// folder.
#[derive(Debug, Clone)]
pub struct Locations {
    /// Folders holding apps, searched one level of subfolders deep.
    pub roots: Vec<String>,
    /// The Library folder app data is looked up in.
    pub library: String,
}

impl Locations {
    pub fn of(home: &str) -> Self {
        Self {
            roots: vec!["/Applications".into(), paths::join(home, "Applications")],
            library: paths::join(home, "Library"),
        }
    }
}

/// A snapshot. Take a new one right before removing anything.
#[derive(Debug, Clone, Default)]
pub struct Inventory {
    pub running: Vec<RunningApp>,
    pub installed: Vec<InstalledApp>,
}

impl Inventory {
    pub fn current() -> Self {
        Self { running: system::running(), installed: system::installed() }
    }

    /// The same apps, with what's open looked up again.
    pub fn refreshed(&self) -> Self {
        Self { running: system::running(), installed: self.installed.clone() }
    }

    /// The open app a folder name refers to: an identifier
    /// ("com.google.Chrome", "6N38VWS5BX.ru.keepcoder.Telegram") or an app or
    /// vendor name ("Google", "Code"). Deliberately generous: a false match
    /// only means "quit first".
    pub fn running_owner<S: AsRef<str>>(&self, keys: &[S]) -> Option<&RunningApp> {
        owner(keys, &self.running, |a| (&a.name, &a.id))
    }

    pub fn installed_owner<S: AsRef<str>>(&self, keys: &[S]) -> Option<&InstalledApp> {
        owner(keys, &self.installed, |a| (&a.name, &a.id))
    }
}

fn owner<'a, A, S: AsRef<str>>(keys: &[S], apps: &'a [A], names: impl Fn(&A) -> (&str, &str)) -> Option<&'a A> {
    keys.iter().map(|k| normalized(k.as_ref())).filter(|k| k.chars().count() >= 3).find_map(|key| {
        apps.iter().find(|app| {
            let (name, id) = names(app);
            matches(key, name, id)
        })
    })
}

/// Without the team id and "group." container names start with.
fn normalized(key: &str) -> &str {
    let key = match key.split_once('.') {
        Some((team, rest))
            if team.len() == 10 && team.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) =>
        {
            rest
        }
        _ => key,
    };
    key.strip_prefix("group.").unwrap_or(key)
}

fn matches(key: &str, name: &str, id: &str) -> bool {
    let (key, name, id) = (key.to_lowercase(), name.to_lowercase(), id.to_lowercase());
    let squashed = |text: &str| -> String { text.chars().filter(|c| !matches!(c, ' ' | '-' | '_')).collect() };
    let whole = squashed(&name);
    let is_word = |word: &str| name.split(' ').any(|w| w == word) || whole == word;
    if key.contains('.') {
        // Identifiers, including helpers (com.google.Chrome.helper) and
        // shared containers (com.google.Chrome.shared).
        if !id.is_empty() && (id == key || id.starts_with(&format!("{key}.")) || key.starts_with(&format!("{id}."))) {
            return true;
        }
        // Containers don't always use the app's identifier: OrbStack is
        // dev.kdrag0n.MacVirt but keeps its data in "dev.orbstack". Fall
        // back to the reverse-DNS parts naming the app.
        const GENERIC: [&str; 7] = ["group", "shared", "helper", "apps", "macos", "desktop", "apple"];
        return key.split('.').skip(1).any(|p| p.chars().count() >= 4 && !GENERIC.contains(&p) && is_word(p));
    }
    // "google-chrome" and "Google Chrome" are one app.
    name == key || is_word(&key) || squashed(&key) == whole || id.ends_with(&format!(".{key}")) || id == key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_find_their_app() {
        for (key, name, id, expected) in [
            ("com.google.Chrome", "Google Chrome", "com.google.Chrome", true),
            ("com.google.Chrome.helper", "Google Chrome", "com.google.Chrome", true),
            ("Google", "Google Chrome", "com.google.Chrome", true),
            ("HUAQ24HBR6.dev.orbstack", "OrbStack", "dev.kdrag0n.MacVirt", true),
            ("group.com.apple.notes", "Mail", "com.apple.mail", false),
            ("google-chrome", "Google Chrome", "google-chrome", true),
            ("Code", "Visual Studio Code", "com.microsoft.VSCode", true),
            ("firefox", "Firefox", "org.mozilla.firefox", true),
            ("uv", "uv", "uv", false), // too short to mean anything
            ("Slack", "Discord", "discord", false),
            ("com.example.none", "", "", false),
        ] {
            let app = RunningApp { name: name.into(), id: id.into(), pid: 1, path: String::new() };
            let apps = Inventory { running: vec![app], installed: vec![] };
            assert_eq!(apps.running_owner(&[key]).is_some(), expected, "{key} {name}");
        }
    }

    #[test]
    fn this_computer_can_be_asked() {
        let apps = Inventory::current();
        assert!(apps.running.iter().all(|a| a.pid != std::process::id() && !a.name.is_empty()));
    }
}
