use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::{InstalledApp, RunningApp};
use crate::paths;

/// Shells and session plumbing: always running, and no folder is "theirs".
const PLUMBING: [&str; 26] = [
    "sh",
    "bash",
    "dash",
    "zsh",
    "fish",
    "tmux",
    "screen",
    "login",
    "su",
    "sudo",
    "sshd",
    "sshd-session",
    "systemd",
    "init",
    "dbus-daemon",
    "dbus-broker",
    "dbus-broker-launch",
    "dbus-launch",
    "at-spi-bus-launcher",
    "gpg-agent",
    "ssh-agent",
    "Xorg",
    "Xwayland",
    "cat",
    "sleep",
    "bwrap",
];

/// This account's programs, once per program, named after their desktop file
/// or Flatpak where they have one.
pub(super) fn running() -> Vec<RunningApp> {
    named(&desktop_files())
}

/// The same with no desktop file read: each has its Flatpak's or program's
/// own name.
pub(super) fn open_programs() -> Vec<RunningApp> {
    named(&Desktop { by_id: HashMap::new(), by_program: HashMap::new() })
}

fn named(desktop: &Desktop) -> Vec<RunningApp> {
    // SAFETY: takes no arguments and can't fail.
    let user = unsafe { libc::getuid() };
    let mut found: Vec<RunningApp> = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        if pid == std::process::id() || !entry.metadata().is_ok_and(|m| m.uid() == user) {
            continue;
        }
        let folder = entry.path();
        // The kernel's name for it is cut at 15 characters, and scripts have
        // their interpreter's program.
        let Ok(comm) = std::fs::read_to_string(folder.join("comm")) else { continue };
        let comm = comm.trim();
        let program = std::fs::read_link(folder.join("exe")).ok();
        let program = program.as_deref().and_then(Path::to_str).unwrap_or("").trim_end_matches(" (deleted)").to_owned();
        let file = paths::name(&program);
        let name = if file.is_empty() || (file.starts_with(comm) && comm.len() == 15) { file } else { comm };
        let name = if name.is_empty() { comm } else { name };
        if name.is_empty() || PLUMBING.contains(&name) {
            continue;
        }
        // Started from its own script, an IDE is only "java".
        if file == "java"
            && let Some((name, id)) = std::fs::read(folder.join("cmdline")).ok().and_then(|line| ide(&line))
        {
            found.push(RunningApp { name, id, pid, path: program });
            continue;
        }
        let flatpak = flatpak_id(&folder);
        let known = flatpak
            .as_deref()
            .and_then(|id| desktop.by_id.get(&id.to_lowercase()))
            .or_else(|| desktop.by_program.get(file))
            .or_else(|| desktop.by_program.get(name));
        let app = RunningApp {
            name: known.map_or_else(|| name.to_owned(), |a| a.name.clone()),
            id: flatpak.or_else(|| known.map(|a| a.id.clone())).unwrap_or_else(|| name.to_owned()),
            pid,
            path: program,
        };
        // One browser is dozens of processes.
        if !found.iter().any(|a| a.id == app.id && a.path == app.path && a.name == app.name) {
            found.push(app);
        }
    }
    found
}

/// "JetBrains PyCharm2025.1" and the name of the folders that version uses,
/// from the options its launcher passes to Java.
fn ide(command_line: &[u8]) -> Option<(String, String)> {
    let options = command_line.split(|b| *b == 0).filter_map(|o| std::str::from_utf8(o).ok());
    let folder = options.filter_map(|o| o.strip_prefix("-Didea.paths.selector=")).next()?;
    let vendor = if folder.starts_with("AndroidStudio") { "Android Studio" } else { "JetBrains" };
    Some((format!("{vendor} {folder}"), folder.to_owned()))
}

fn flatpak_id(process: &Path) -> Option<String> {
    let info = std::fs::read_to_string(process.join("root/.flatpak-info")).ok()?;
    info.lines().find_map(|l| l.strip_prefix("name=")).map(str::to_owned)
}

struct Desktop {
    by_id: HashMap<String, InstalledApp>,
    by_program: HashMap<String, InstalledApp>,
}

fn desktop_files() -> Desktop {
    let mut found = Desktop { by_id: HashMap::new(), by_program: HashMap::new() };
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let mut roots = vec![
        paths::join(paths::home(), ".local/share"),
        paths::join(paths::home(), ".local/share/flatpak/exports/share"),
    ];
    roots.extend(data.split(':').filter(|d| d.starts_with('/')).map(str::to_owned));
    roots.extend(
        ["/usr/local/share", "/usr/share", "/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"]
            .map(str::to_owned),
    );
    for root in roots {
        let folder = paths::join(&root, "applications");
        for file in paths::names_in(&folder) {
            let Some(id) = file.strip_suffix(".desktop") else { continue };
            let Ok(text) = std::fs::read_to_string(paths::join(&folder, &file)) else { continue };
            let Some((name, program)) = parse_desktop(&text) else { continue };
            let app = InstalledApp { name, id: id.to_owned() };
            if let Some(program) =
                program.filter(|p| !matches!(p.as_str(), "flatpak" | "env" | "sh" | "bash" | "python3"))
            {
                found.by_program.entry(program).or_insert_with(|| app.clone());
            }
            found.by_id.entry(id.to_lowercase()).or_insert(app);
        }
    }
    found
}

/// The name and the program of a desktop file, unless it's hidden.
fn parse_desktop(text: &str) -> Option<(String, Option<String>)> {
    let mut lines =
        text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['));
    let (mut name, mut program) = (None, None);
    for (key, value) in lines.by_ref().filter_map(|l| l.split_once('=')) {
        match key.trim() {
            "Name" => name = name.or(Some(value.trim().to_owned())),
            "Exec" => {
                let first = value.split_whitespace().find(|w| !w.contains('=') && *w != "env")?;
                program = Some(paths::name(first.trim_matches('"')).to_owned());
            }
            "Hidden" if value.trim() == "true" => return None,
            _ => {}
        }
    }
    Some((name?, program))
}

pub(super) fn installed() -> Vec<InstalledApp> {
    let mut apps: Vec<InstalledApp> = desktop_files().by_id.into_values().collect();
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_desktop_files() {
        let text = "[Desktop Entry]\nName=Firefox\nName[de]=Feuerfuchs\nExec=env A=1 /usr/lib/firefox/firefox %u\n[Desktop Action new]\nName=New\nExec=x\n";
        assert_eq!(parse_desktop(text), Some(("Firefox".into(), Some("firefox".into()))));
        assert_eq!(parse_desktop("[Desktop Entry]\nName=X\nHidden=true\n"), None);
        let line = b"java\0-Xmx2g\0-Didea.paths.selector=PyCharm2025.1\0com.intellij.idea.Main\0";
        assert_eq!(ide(line), Some(("JetBrains PyCharm2025.1".into(), "PyCharm2025.1".into())));
        assert_eq!(ide(b"java\0-jar\0x.jar\0"), None);
    }
}
