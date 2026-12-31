//! Snap, from the files snapd keeps: its desktop files, and the packages,
//! whose sizes anyone may see.

use super::desktop::{Entry, entries};
use super::*;

/// The other side of `name`'s slots, from `snap connections`: snaps that use
/// something it offers.
///
/// ```text
/// Interface  Plug            Slot         Notes
/// content    other:themes    name:themes  -
/// ```
pub(super) fn users(text: &str, name: &str) -> Vec<String> {
    let mut users: Vec<String> = Vec::new();
    for line in text.lines().skip(1) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [_, plug, slot, ..] = words[..] else { continue };
        let (Some((user, _)), Some((owner, _))) = (plug.split_once(':'), slot.split_once(':')) else { continue };
        if owner == name && user != name && !user.is_empty() && !users.iter().any(|u| u == user) {
            users.push(user.to_owned());
        }
    }
    users
}

fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Its kind and version, from meta/snap.yaml.
pub(super) fn parse_meta(text: &str) -> (String, String) {
    let value = |key: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(key));
        line.map(|v| v.trim().trim_matches(['"', '\'']).to_owned()).unwrap_or_default()
    };
    (value("type:"), value("version:"))
}

impl Programs {
    pub(super) fn add_snaps(&self, apps: &mut Vec<(Program, Vec<Entry>)>) {
        let mut found: Vec<(Program, Vec<Entry>)> = Vec::new();
        let packages = self.system_file("/var/lib/snapd/snaps");
        let files = paths::names_in(&packages);
        for entry in entries(&self.system_file("/var/lib/snapd/desktop/applications")) {
            let Some(name) = entry.snap.clone().filter(|n| is_name(n)) else { continue };
            if let Some((_, known)) = found.iter_mut().find(|(p, _)| p.package == name) {
                known.push(entry);
                continue;
            }
            let mut program = Program::new(Source::Snap, &name);
            let current = self.system_file(&format!("/snap/{name}/current"));
            let info = std::fs::read_to_string(join(&current, "meta/snap.yaml")).unwrap_or_default();
            let (kind, version) = parse_meta(&info);
            program.version = version;
            // Every version snapd keeps goes with it: "firefox_4173.snap".
            let start = format!("{name}_");
            let sizes = files.iter().filter(|f| f.strip_prefix(&start).is_some_and(|r| !r.contains('_')));
            let sizes = sizes.filter_map(|f| std::fs::metadata(join(&packages, f)).ok()).map(|m| m.len() as i64);
            program.bytes = sizes.reduce(|a, b| a + b);
            program.installed = std::fs::symlink_metadata(&current)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|t| t.as_secs() as i64);
            let is_part = !matches!(kind.as_str(), "" | "app")
                || name.starts_with("snapd")
                || matches!(name.as_str(), "desktop-security-center" | "prompting-client" | "firmware-updater");
            if info.is_empty() {
                program.refusal = Some("snapd doesn't show what kind of snap it is, so Ballast leaves it.".into());
            } else if is_part {
                program.refusal = Some("The system or your desktop needs it.".into());
            }
            found.push((program, vec![entry]));
        }
        apps.extend(found);
    }

    pub(super) fn preview_snap(&self, program: &Program) -> Result<Preview> {
        let tool = self.tool("snap").ok_or_else(|| Error::other("snap isn't where the system keeps it."))?;
        let name = &program.package;
        let inside = format!("/snap/{name}");
        if (self.open)().iter().any(|o| paths::is_inside(&o.path, &inside)) {
            return Err(Error::other(format!("{} is open. Quit it first.", program.name)));
        }
        let output = self.ask(&tool, &["connections", name]).map_err(|e| Error::other(e.to_string()))?;
        if !output.succeeded() {
            return Err(Error::other(format!(
                "snapd doesn't say who uses it, so Ballast leaves it: {}",
                output.tail()
            )));
        }
        let users = users(&output.text(), name);
        if !users.is_empty() {
            return Err(Error::other(format!("{} needs {name}. Remove that first.", crate::text::list(&users))));
        }
        let line = [&tool, "remove", name].map(str::to_owned);
        Ok(Preview {
            program: program.clone(),
            removes: vec![name.clone()],
            also: Vec::new(),
            notes: vec![format!(
                "snapd deletes its data in ~/snap/{name} with it. It usually keeps a copy for a month: `snap saved` lists them, and `snap restore` puts one back."
            )],
            command: self.as_root(line.to_vec()),
            by_hand: format!("sudo snap remove {name}"),
            confirmation: name.clone(),
        })
    }
}
