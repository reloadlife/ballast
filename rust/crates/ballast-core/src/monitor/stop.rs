//! Quitting, stopping and pausing. A person decides that; this only makes
//! sure it hits the process they saw, and never one of the system's.

use serde::Serialize;

use super::groups::Group;
use super::snapshot::Process;
use super::{Details, system as os};
use crate::system::System;
use crate::{Error, Result, paths};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Asks: the app may offer to save first.
    Quit,
    /// Unsaved changes are lost.
    Force,
    Pause,
    Resume,
}

/// Programs the session or the whole system depends on.
const LINUX_SYSTEM: [&str; 34] = [
    "init",
    "systemd",
    "dbus-daemon",
    "dbus-broker",
    "dbus-broker-launch",
    "dbus-launch",
    "sshd",
    "sshd-session",
    "login",
    "agetty",
    "Xorg",
    "Xwayland",
    "gnome-shell",
    "gnome-session-binary",
    "gdm-session-worker",
    "mutter",
    "kwin_wayland",
    "kwin_x11",
    "plasmashell",
    "ksmserver",
    "startplasma-wayland",
    "xfce4-session",
    "xfwm4",
    "cinnamon-session",
    "sway",
    "Hyprland",
    "pipewire",
    "pipewire-pulse",
    "wireplumber",
    "pulseaudio",
    "NetworkManager",
    "polkitd",
    "containerd",
    "containerd-shim-runc-v2",
];

/// Whether a program is part of the operating system. One whose path can't
/// be read counts as such: better not to touch what isn't known.
pub fn is_system(system: System, name: &str, path: &str) -> bool {
    let within = |folders: &[&str]| folders.iter().any(|f| path.starts_with(f));
    match system {
        _ if path.is_empty() => true,
        System::Mac => {
            // Mail and Notes are apps like any other.
            let is_app =
                path.starts_with("/System/Applications/") || path.starts_with("/System/Volumes/Preboot/Cryptexes/App/");
            !is_app && within(&["/System/", "/usr/libexec/", "/usr/sbin/", "/sbin/", "/Library/Apple/"])
        }
        System::Linux => {
            let file = paths::name(path);
            within(&["/usr/lib/systemd/", "/lib/systemd/", "/usr/libexec/", "/usr/sbin/", "/sbin/"])
                || LINUX_SYSTEM.contains(&name)
                || LINUX_SYSTEM.contains(&file)
        }
        System::Windows => {
            let path = path.to_lowercase();
            path.get(1..).is_some_and(|p| p.starts_with(":/windows/"))
        }
    }
}

/// The processes to end so that the whole app does: its own, which takes
/// its helpers with it.
pub fn targets(group: &Group) -> Vec<&Process> {
    let is_helper = |p: &Process| group.bundle.is_some() && group.processes.iter().any(|o| o.pid == p.parent);
    let mut targets: Vec<&Process> = group.processes.iter().filter(|p| p.can_stop() && !is_helper(p)).collect();
    // On macOS a helper's parent is launchd, so only the app's own counts.
    if System::CURRENT == System::Mac && group.bundle.is_some() {
        targets.retain(|p| p.pid == group.primary);
    }
    if targets.is_empty() {
        targets.extend(group.processes.iter().filter(|p| p.can_stop()).take(1));
    }
    targets
}

pub fn act(process: &Process, action: Action) -> Result<()> {
    if !process.can_stop() {
        let why = if process.pid == std::process::id() {
            "it's this command"
        } else if process.program.system {
            "it's part of the system"
        } else {
            "it belongs to another account"
        };
        return Err(Error::other(format!("{} (PID {}) stays: {why}.", process.name(), process.pid)));
    }
    if !is_running(process) {
        return Err(Error::other(format!("{} (PID {}) has already ended.", process.name(), process.pid)));
    }
    os::signal(process.pid, process.started, action)
}

/// The same for all of an app's processes. Those that end meanwhile don't
/// matter while any is left, and a pause works for all of them or for none.
pub fn act_all(processes: &[&Process], action: Action) -> Result<()> {
    each(processes, action, act, is_running)
}

fn each(
    processes: &[&Process],
    action: Action,
    mut act: impl FnMut(&Process, Action) -> Result<()>,
    is_running: impl Fn(&Process) -> bool,
) -> Result<()> {
    let mut done: Vec<&Process> = Vec::new();
    let (mut ended, mut failed) = (None, None);
    for process in processes {
        match act(process, action) {
            Ok(()) => done.push(process),
            Err(error) if !is_running(process) => ended = Some(error),
            Err(error) => {
                failed.get_or_insert(error);
                if action == Action::Pause {
                    break;
                }
            }
        }
    }
    if failed.is_some() && action == Action::Pause {
        for process in &done {
            let _ = act(process, Action::Resume);
        }
    }
    match failed.or(ended.filter(|_| done.is_empty())) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Whether this very process still runs, not a later one with its number.
pub fn is_running(process: &Process) -> bool {
    os::started(process.pid) == Some(process.started)
}

/// A closer look at one process.
pub fn inspect(process: &Process) -> Details {
    os::details(process.pid)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::snapshot::Program;
    use super::*;

    #[test]
    fn the_systems_own_programs_are_known() {
        for (system, name, path, expected) in [
            (System::Mac, "Notes", "/System/Applications/Notes.app/Contents/MacOS/Notes", false),
            (System::Mac, "Finder", "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder", true),
            (System::Mac, "WindowServer", "/System/Library/PrivateFrameworks/SkyLight.framework/WindowServer", true),
            (System::Mac, "node", "/opt/homebrew/bin/node", false),
            (System::Mac, "secret", "", true),
            (System::Linux, "node", "/usr/bin/node", false),
            (System::Linux, "sshd", "/usr/sbin/sshd", true),
            (System::Linux, "gnome-shell", "/usr/bin/gnome-shell", true),
            (System::Linux, "systemd", "/usr/lib/systemd/systemd", true),
            (System::Linux, "firefox", "/usr/lib/firefox/firefox", false),
            (System::Windows, "explorer", "C:/Windows/explorer.exe", true),
            (System::Windows, "slack", "C:/Users/me/AppData/Local/slack/slack.exe", false),
        ] {
            assert_eq!(is_system(system, name, path), expected, "{name}");
        }
    }

    #[test]
    fn what_may_not_be_stopped_is_refused() {
        let named = |own, system| Process {
            pid: std::process::id() + 1,
            program: Arc::new(Program { name: "x".into(), own, system, ..Program::default() }),
            ..Process::default()
        };
        let own = Process { pid: std::process::id(), ..named(true, false) };
        let first = Process { pid: 1, ..named(true, false) };
        for process in [named(false, false), named(true, true), own, first] {
            assert!(!process.can_stop() && act(&process, Action::Force).is_err());
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn an_app_ends_with_its_first_process() {
        use super::super::groups::{group, tests::process};
        let path = if cfg!(windows) { "C:/Program Files/App/app.exe" } else { "/opt/app/app" };
        let of = |pid, parent| process(System::CURRENT, pid, parent, path, 1.0, 1);
        let groups = group(System::CURRENT, &[of(900_002, 900_001), of(900_001, 5), of(900_003, 900_002)]);
        assert_eq!(targets(&groups[0]).iter().map(|p| p.pid).collect::<Vec<_>>(), [900_001]);
    }

    #[test]
    fn an_app_is_never_left_half_paused() {
        let app: Vec<Process> = (1..=3).map(|pid| Process { pid, ..Process::default() }).collect();
        let app: Vec<&Process> = app.iter().collect();
        let run = |ended: &[u32], refused: &[u32], action| {
            let mut paused = Vec::new();
            let result = each(
                &app,
                action,
                |p, action| {
                    if ended.contains(&p.pid) || refused.contains(&p.pid) {
                        return Err(Error::other("no"));
                    }
                    match action {
                        Action::Resume => paused.retain(|pid| *pid != p.pid),
                        _ => paused.push(p.pid),
                    }
                    Ok(())
                },
                |p| !ended.contains(&p.pid),
            );
            (result.is_ok(), paused)
        };
        assert_eq!(run(&[2], &[], Action::Pause), (true, vec![1, 3]), "one that ended doesn't matter");
        assert_eq!(run(&[], &[3], Action::Pause), (false, vec![]), "what was paused runs again");
        assert_eq!(run(&[], &[1], Action::Quit), (false, vec![2, 3]), "the rest is still asked");
        assert!(!run(&[1, 2, 3], &[], Action::Quit).0);
    }

    #[test]
    fn a_process_is_stopped_only_while_it_is_the_same_one() {
        let mut child = if cfg!(windows) {
            std::process::Command::new("ping")
                .args(["-n", "60", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
        } else {
            std::process::Command::new("sleep").arg("60").spawn()
        }
        .unwrap();
        let started = os::started(child.id()).unwrap();
        let program = Arc::new(Program { name: "sleep".into(), own: true, ..Program::default() });
        let process = Process { pid: child.id(), started, program, ..Process::default() };
        assert!(act(&Process { started: started + 1, ..process.clone() }, Action::Force).is_err());
        assert!(is_running(&process));
        act(&process, Action::Force).unwrap();
        child.wait().unwrap();
        assert!(!is_running(&process));
    }
}
