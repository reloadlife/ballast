//! Linux: the XDG folders, and what's outside the home folder.

use super::macos::CLAUDE_SESSION;
use super::*;

/// Top folders packages and the system own.
const SYSTEM: [&str; 20] = [
    "/bin",
    "/boot",
    "/dev",
    "/efi",
    "/etc",
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/lost+found",
    "/nix",
    "/proc",
    "/root",
    "/run",
    "/sbin",
    "/snap",
    "/sys",
    "/usr",
    "/var",
    "/opt",
];
const ROOTS: [&str; 9] = ["/", "/home", "/tmp", "/var/tmp", "/srv", "/mnt", "/media", "/run/media", "/usr/local"];

/// In /tmp, but part of the session that's running: sockets and locks.
const SESSION: [&str; 11] = [
    ".X",
    ".ICE-unix",
    ".font-unix",
    ".XIM-unix",
    "ssh-",
    "tmux-",
    "dbus-",
    "pulse-",
    "systemd-private-",
    ".mount_",
    "gpg-",
];

impl Rules<'_> {
    /// `~/.config`, `~/.local` and `~/.cache`; None for anywhere else.
    pub(super) fn xdg(&self, parts: &[&str]) -> Option<Safety> {
        let (owner, below) = match parts {
            [".cache", ..] => return Some(Safety::safe("App cache. The app rebuilds it when needed.")),
            [".config", owner, below @ ..] | [".local", "share" | "state", owner, below @ ..] => (owner, below),
            [".local", "share" | "state"] => {
                return Some(Safety::blocked("Where your apps keep their data. Clean what's inside it instead."));
            }
            [".local", ..] => {
                return Some(Safety::caution(
                    "Programs installed for your account. Removing them may break a tool until you reinstall it.",
                ));
            }
            _ => return None,
        };
        let keys: Vec<&str> = [*owner].into_iter().chain(below.first().copied()).collect();
        let running = self.apps.running_owner(&keys);
        if below.iter().any(|p| is_cache_name(p)) {
            return Some(match running {
                Some(app) => Safety::quit(app, "this cache"),
                None if !below.iter().any(|p| is_plain_cache_name(p)) => Safety::caution(LOGS),
                None => Safety::safe(format!("Cache inside {owner}'s data. Rebuilt when needed.")),
            });
        }
        let app = running.map(|a| &a.name).or_else(|| self.apps.installed_owner(&keys).map(|a| &a.name));
        Some(match app {
            Some(app) => self.app_data_reason(app),
            None => Safety::blocked(format!(
                "Ballast can't tell which app uses {owner}, so it stays protected. If you're sure the app is gone, delete it in your file manager."
            )),
        })
    }

    pub(super) fn outside_home_on_linux(&self, path: &str, is_directory: bool) -> Safety {
        let inside = |root: &str| self.within(path, root);
        if ROOTS.contains(&path) || self.within(&self.home, path) {
            return Safety::blocked(
                "This is a system, account or shared root folder. Clean individual items inside it instead.",
            );
        }
        let bundle = library_bundle(path);
        if let Some(bundle) = bundle.as_ref().filter(|b| b.is_inside) {
            return Safety::blocked(bundle.inside_reason());
        }
        if let Some(verdict) = self.cursor_sandbox(path) {
            return verdict;
        }
        if let Some(known) = self.known(path) {
            return self.verdict(&known, path, true);
        }
        let temporary = ["/tmp", "/var/tmp"].into_iter().find(|t| inside(t)).or_else(|| {
            // $TMPDIR somewhere else, such as /run/user/1000/tmp.
            Some(self.temporary.as_str()).filter(|t| paths::is_inside(path, t))
        });
        if let Some(root) = temporary {
            let first = path[root.len()..].split('/').find(|p| !p.is_empty()).unwrap_or("");
            if SESSION.iter().any(|s| first.starts_with(s)) {
                return Safety::blocked("Sockets and locks your running session uses. They go when you log out.");
            }
            if !temporary::is_owned_by_user(path) {
                return Safety::blocked("Temporary files owned by another account or a system service.");
            }
            if temporary::is_claude_session(path, root) {
                return Safety::caution(CLAUDE_SESSION);
            }
            return Safety::caution(
                "Temporary files. Stop the scripts, builds and tools using them, then review the contents before cleaning. Most systems also empty /tmp at every restart.",
            );
        }
        if SYSTEM.iter().any(|s| inside(s)) {
            return Safety::blocked(
                "Installed software and system files. Use your package manager or the owning tool to clean them.",
            );
        }
        if inside("/home") {
            return Safety::blocked("Another account's home folder. Clean files from that account instead.");
        }
        if !temporary::is_owned_by_user(path) {
            return Safety::blocked("Owned by another account or a system service.");
        }
        if path.split('/').any(|p| DRIVE_HOUSEKEEPING.contains(&p) || p.starts_with(".Trash-")) {
            return Safety::blocked("Disk bookkeeping or backup data. Use the system's cleanup tools.");
        }
        if let Some(bundle) = bundle {
            return Safety::caution(bundle.reason());
        }
        self.elsewhere(path, is_directory)
    }
}
