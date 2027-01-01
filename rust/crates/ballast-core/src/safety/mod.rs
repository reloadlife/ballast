//! What may be removed, and why. The goal is that cleaning never breaks an
//! app or loses data someone didn't mean to lose.
//!
//! The rules for all three systems are always compiled in, and take the
//! system, the home folder, the open apps and the drives as values, so each
//! system's rules are tested on every system.

mod bundles;
mod leftovers;
mod linux;
mod macos;
#[cfg(test)]
mod tests;
mod uninstall;
mod versions;
mod windows;

use std::borrow::Cow;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::apps::{Inventory, RunningApp};
use crate::artifacts::{self, ArtifactKind};
use crate::catalog::{CleanAction, DOCKER_BUILDER_PRUNE, DOCKER_IMAGE_PRUNE, DOCKER_PRUNE};
use crate::knowledge::{Knowledge, Match};
use crate::paths::{self, join};
use crate::preferences::Preferences;
use crate::system::System;
use crate::temporary;
use crate::volumes::DriveFacts;

pub use bundles::{LibraryBundle, held_library_bundle, library_bundle};
pub use macos::is_system_owned;
pub use versions::{newer as newer_version, newer_sibling};

/// How risky removing something is. The stricter one wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    /// Comes back on its own, or is a file of no use.
    Safe,
    /// Fine once an app that's open now is closed.
    QuitFirst,
    /// Only once the person has looked at it and said so.
    Caution,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Safety {
    pub level: Level,
    pub reason: String,
    /// The app to quit, for `QuitFirst`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<RunningApp>,
}

impl Level {
    /// The verdict in a word a program can match on.
    pub fn word(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::QuitFirst => "quit_app_first",
            Self::Caution => "check_first",
            Self::Blocked => "blocked",
        }
    }
}

impl Safety {
    pub fn safe(reason: impl Into<String>) -> Self {
        Self { level: Level::Safe, reason: reason.into(), app: None }
    }
    pub fn caution(reason: impl Into<String>) -> Self {
        Self { level: Level::Caution, reason: reason.into(), app: None }
    }
    pub fn blocked(reason: impl Into<String>) -> Self {
        Self { level: Level::Blocked, reason: reason.into(), app: None }
    }
    /// `what` is what the app uses: "this cache".
    pub fn quit(app: &RunningApp, what: &str) -> Self {
        Self::quit_because(app, format!("{} is open and uses {what}. Quit it first so nothing breaks.", app.name))
    }
    pub fn quit_because(app: &RunningApp, reason: String) -> Self {
        Self { level: Level::QuitFirst, reason, app: Some(app.clone()) }
    }
    /// The more careful of two verdicts. An app to quit comes before a look:
    /// with it open nothing goes at all, and once it's closed both are asked
    /// again.
    pub fn stricter(self, other: Self) -> Self {
        let rank = |s: &Self| match s.level {
            Level::Safe => 0,
            Level::Caution => 1,
            Level::QuitFirst => 2,
            Level::Blocked => 3,
        };
        if rank(&other) > rank(&self) { other } else { self }
    }
    /// Can't be cleaned as things are.
    pub fn stops(&self) -> bool {
        matches!(self.level, Level::Blocked | Level::QuitFirst)
    }
}

/// Folders in home that hold what people make themselves. What Ballast
/// doesn't recognize in them needs a tick: it can't tell a stale download
/// from a thesis.
const PERSONAL_FOLDERS: [&str; 6] = ["Documents", "Desktop", "Music", "Movies", "Videos", "Pictures"];

/// Folders holding keys or credentials, wherever they are.
const SECRET_FOLDERS: [&str; 9] =
    [".ssh", ".gnupg", ".aws", ".kube", ".gcloud", ".azure", ".password-store", ".pki", "keyrings"];

const VERSION_CONTROL: [&str; 4] = [".git", ".svn", ".hg", ".jj"];

/// What systems keep at the top of a drive to manage it.
const DRIVE_HOUSEKEEPING: [&str; 21] = [
    ".fseventsd",
    ".Spotlight-V100",
    ".DocumentRevisions-V100",
    ".TemporaryItems",
    ".MobileBackups",
    "Backups.backupdb",
    ".PKInstallSandboxManager",
    ".PKInstallSandboxManager-SystemSoftware",
    ".journal",
    ".journal_info_block",
    "System Volume Information",
    "$RECYCLE.BIN",
    "lost+found",
    ".snapshots",
    "timeshift",
    "FileHistory",
    "WindowsImageBackup",
    "WindowsApps",
    "WpSystem",
    "Program Files",
    "Program Files (x86)",
];

/// What installs programs. On a Mac an .iso or .msi was kept for something
/// else, a virtual machine perhaps.
const MAC_INSTALLERS: [&str; 4] = ["dmg", "pkg", "mpkg", "xip"];
const OTHER_INSTALLERS: [&str; 6] = ["msi", "msix", "appx", "deb", "rpm", "iso"];

/// Virtual disks, the memory and state files kept beside them, and the
/// bundles that hold both.
const VIRTUAL_MACHINE_EXTENSIONS: [&str; 17] = [
    "utm", "pvm", "vmwarevm", "avd", "vmdk", "vdi", "vhd", "vhdx", "hdd", "hds", "qcow2", "qcow", "vbox", "vmem",
    "vmsn", "vmss", "sav",
];
/// Folders holding a virtual machine's or container engine's disks, whatever
/// the files in them are called.
const VIRTUAL_MACHINE_FOLDERS: [&str; 6] = [".orbstack", ".lima", ".colima", ".tart", "com.docker.docker", "podman"];

/// A virtual machine, or part of one.
fn is_virtual_machine(path: &str) -> bool {
    path.split('/').any(|part| VIRTUAL_MACHINE_EXTENSIONS.contains(&paths::extension(part).as_str()))
        || paths::name(path) == "Docker.raw"
        || path.rsplit('/').skip(1).any(|folder| VIRTUAL_MACHINE_FOLDERS.contains(&folder))
}

/// Apps that run virtual machines or containers from disk images.
const VM_APPS: [&str; 14] = [
    "com.utmapp.UTM",
    "com.parallels.desktop.console",
    "com.vmware.fusion",
    "org.virtualbox.app.VirtualBox",
    "com.docker.docker",
    "dev.kdrag0n.MacVirt",
    "VirtualBoxVM",
    "VBoxSVC",
    "vmware-vmx",
    "qemu-system-x86_64",
    "qemu-system-aarch64",
    "vmwp",
    "vmmem",
    "Docker Desktop",
];

const LOGS: &str = "Logs. Most can go, but some programs, chats above all, keep what you wrote in theirs.";

/// "logs": usually nobody's, but chat programs call conversations that too.
fn is_log_name(component: &str) -> bool {
    matches!(component.to_lowercase().as_str(), "logs" | "log")
}

/// "Cache", "Code Cache", "tmp": a cache whatever app it belongs to.
fn is_plain_cache_name(component: &str) -> bool {
    is_cache_name(component) && !is_log_name(component)
}

/// The app `path` is inside of. The name alone doesn't make one: a project
/// can be called "site.app", and an app's container "com.example.app".
fn app_around(path: &str) -> Option<&str> {
    let is_app = |folder: &&str| {
        paths::extension(folder) == "app" && ["Contents", "Info.plist"].iter().any(|f| paths::exists(&join(folder, f)))
    };
    std::iter::successors(paths::parent(path), |p| paths::parent(p)).find(is_app)
}

/// Where IDEs on the IntelliJ platform keep every change to a file, commits
/// or not. It's beside their caches, and nothing makes it again.
const LOCAL_HISTORY: &str = "LocalHistory";

/// Whether an IDE's folder for one version, or one around those, has it.
fn holds_local_history(path: &str) -> bool {
    let has = |folder: &str| paths::exists(&join(folder, LOCAL_HISTORY));
    let in_versions = |vendor: &str| paths::names_in(vendor).iter().any(|name| has(&join(vendor, name)));
    let is_vendor = |name: &str| name.eq_ignore_ascii_case("JetBrains") || name.eq_ignore_ascii_case("Google");
    if has(path) || (is_vendor(paths::name(path)) && in_versions(path)) {
        return true;
    }
    // A sandboxed IDE has a cache folder of its own.
    (path.contains("/.var/app/") || path.contains("/snap/"))
        && ["", "cache", ".cache", "common/.cache"].iter().any(|below| {
            let folder = if below.is_empty() { path.to_owned() } else { join(path, below) };
            ["JetBrains", "Google"].iter().any(|vendor| in_versions(&join(&folder, vendor)))
        })
}

/// "Cache", "Code Cache", "tmp", "logs": what apps call things they can
/// make again.
pub fn is_cache_name(component: &str) -> bool {
    let name = component.to_lowercase();
    name.contains("cache") || matches!(name.as_str(), "tmp" | "temp" | "logs" | "log" | "crashpad" | "crash reports")
}

type DriveLookup<'a> = Box<dyn Fn(&str) -> Option<DriveFacts> + Send + Sync + 'a>;

/// Another engine's verdict on a path, whether it's a folder, and whether
/// folders protected in Settings count.
pub type SecondOpinion<'a> = Box<dyn Fn(&str, bool, bool) -> Safety + Send + Sync + 'a>;

/// The same about doing something other than removing a path.
pub type ActionOpinion<'a> = Box<dyn Fn(&str, &CleanAction) -> Safety + Send + Sync + 'a>;

/// A second engine in this process, with rules of its own.
pub trait OtherEngine: Send + Sync {
    /// As [`SecondOpinion`].
    fn judge(&self, path: &str, is_directory: bool, minds_protection: bool) -> Safety;
    /// As [`ActionOpinion`].
    fn judge_action(&self, path: &str, action: &CleanAction) -> Safety;
}

static OTHER_ENGINE: OnceLock<Box<dyn OtherEngine>> = OnceLock::new();

/// From here on [`Rules::current`] asks `engine` too. The first one stays.
pub fn ask_too(engine: Box<dyn OtherEngine>) {
    let _ = OTHER_ENGINE.set(engine);
}

/// Everything a verdict depends on besides the path.
pub struct Rules<'a> {
    pub system: System,
    /// Display path.
    pub home: String,
    pub apps: Inventory,
    /// What Settings says is never cleaned, as saved and with links resolved.
    protected: Vec<String>,
    /// This account's temporary folder.
    pub temporary: String,
    pub drives: DriveLookup<'a>,
    /// The Mac app asks its own rules too while both engines exist; the
    /// stricter verdict stands.
    pub second_opinion: Option<SecondOpinion<'a>>,
    pub second_opinion_on_actions: Option<ActionOpinion<'a>>,
}

impl<'a> Rules<'a> {
    pub fn new(system: System, home: &str, apps: Inventory, protected: &[String]) -> Self {
        let mut rules = Self {
            system,
            home: home.to_owned(),
            apps,
            protected: Vec::new(),
            temporary: temporary::user_directory(),
            drives: Box::new(|_| None),
            second_opinion: None,
            second_opinion_on_actions: None,
        };
        rules.protect(protected);
        rules
    }

    /// This computer, this account, and what's protected in Settings.
    pub fn current(apps: Inventory, preferences: &Preferences) -> Self {
        let mut rules = Self::new(System::CURRENT, paths::home(), apps, &preferences.protected_folders);
        let mounts = crate::volumes::MountTable::read();
        rules.drives = Box::new(move |path| mounts.drive(path));
        if let Some(other) = OTHER_ENGINE.get() {
            rules.second_opinion = Some(Box::new(|path, folder, minds| other.judge(path, folder, minds)));
            rules.second_opinion_on_actions = Some(Box::new(|path, action| other.judge_action(path, action)));
        }
        rules
    }

    pub fn protect(&mut self, folders: &[String]) {
        for folder in folders {
            for form in [self.tidy(folder), self.canonical(folder)] {
                if !form.is_empty() && !self.protected.contains(&form) {
                    self.protected.push(form);
                }
            }
        }
    }

    pub fn knowledge(&self) -> &'static Knowledge {
        Knowledge::of(self.system)
    }

    pub fn known(&self, path: &str) -> Option<Match<'static>> {
        self.knowledge().lookup(path, &self.home)
    }

    fn fold<'p>(&self, text: &'p str) -> Cow<'p, str> {
        if self.system.ignores_case() { Cow::Owned(text.to_lowercase()) } else { Cow::Borrowed(text) }
    }

    fn same(&self, a: &str, b: &str) -> bool {
        self.fold(a) == self.fold(b)
    }

    /// `folder` itself, or anything inside it.
    pub(crate) fn within(&self, path: &str, folder: &str) -> bool {
        let (path, folder) = (self.fold(path), self.fold(folder));
        path == folder || paths::is_inside(&path, &folder)
    }

    fn is_absolute(&self, path: &str) -> bool {
        match self.system {
            System::Windows => {
                let bytes = path.as_bytes();
                bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":/"
            }
            _ => path.starts_with('/'),
        }
    }

    /// One spelling: single slashes, no ".", none at the end.
    fn tidy(&self, path: &str) -> String {
        let path = if self.system == System::Windows { path.replace('\\', "/") } else { path.to_owned() };
        let path = paths::display(&path);
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
        let joined = parts.join("/");
        if path.starts_with('/') {
            let path = format!("/{joined}");
            if self.system == System::Mac { paths::unaliased(&path).into_owned() } else { path }
        } else if self.system == System::Windows && joined.len() == 2 && joined.ends_with(':') {
            joined + "/"
        } else {
            joined
        }
    }

    pub(crate) fn canonical(&self, path: &str) -> String {
        // Another system's paths mean nothing to this one's disk: Windows
        // would read "/home/me" as "C:/home/me".
        if cfg!(windows) != (self.system == System::Windows) {
            return path.to_owned();
        }
        let path = paths::canonical(path);
        if self.system == System::Mac { paths::unaliased(&path).into_owned() } else { path }
    }

    // MARK: Verdicts

    /// Removing `path` (a display path) entirely.
    pub fn assess(&self, path: &str, is_directory: bool) -> Safety {
        self.judge(path, is_directory, true)
    }

    /// For emptying a folder, which spares protected folders inside it.
    pub(crate) fn assess_ignoring_protection(&self, path: &str, is_directory: bool) -> Safety {
        self.judge(path, is_directory, false)
    }

    fn judge(&self, path: &str, is_directory: bool, mind_protection: bool) -> Safety {
        let verdict = self.own_judgment(path, is_directory, mind_protection);
        match &self.second_opinion {
            Some(ask) if verdict.level != Level::Blocked => verdict.stricter(ask(path, is_directory, mind_protection)),
            _ => verdict,
        }
    }

    /// Another engine's word on `action`. None without one, and for a plain
    /// removal, which [`Self::assess`] asks about.
    pub(crate) fn other_opinion(&self, path: &str, action: &CleanAction) -> Option<Safety> {
        let ask = self.second_opinion_on_actions.as_ref().filter(|_| *action != CleanAction::Remove)?;
        Some(ask(path, action))
    }

    fn own_judgment(&self, path: &str, is_directory: bool, mind_protection: bool) -> Safety {
        let given = if self.system == System::Windows { path.replace('\\', "/") } else { path.to_owned() };
        if !self.is_absolute(&given) || given.contains('\0') || given.split('/').any(|p| p == "..") {
            return Safety::blocked("Choose an absolute path without parent-directory traversal.");
        }
        if !paths::is_exact(&given) {
            return Safety::blocked(
                "Its name isn't valid text, so Ballast can't be sure which file it is. Remove it in your file manager.",
            );
        }
        // The real destination counts too: a link must not turn a system
        // folder or a protected one into an apparently ordinary path.
        let original = self.tidy(&given);
        let resolved = self.canonical(&original);
        for path in [&original, &resolved] {
            if let Some(verdict) = self.user_protection(path).filter(|_| mind_protection) {
                return verdict;
            }
        }
        for part in resolved.split('/').chain(original.split('/')) {
            if SECRET_FOLDERS.iter().any(|s| self.same(s, part)) {
                return Safety::blocked(format!("{part} holds keys or credentials."));
            }
            if VERSION_CONTROL.iter().any(|v| self.same(v, part)) {
                return Safety::blocked(format!(
                    "{part} holds version history. Use the repository's tools to manage it."
                ));
            }
        }
        let judge = |path: &str| match (self.drives)(path) {
            Some(drive) => self.drive(&drive, path, is_directory),
            None => self.location(path, is_directory),
        };
        let mut verdict = judge(&resolved);
        if original != resolved {
            let given = judge(&original);
            if given.level > verdict.level {
                verdict = given;
            }
        }
        if verdict.stops() {
            return verdict;
        }
        if let Some(app) = app_around(&resolved).or_else(|| app_around(&original)) {
            return Safety::blocked(format!(
                "Part of {}. Removing pieces of an app breaks it; remove the whole app instead.",
                paths::name(app)
            ));
        }
        let is_ide = |part: &str| ["jetbrains", "androidstudio"].iter().any(|i| part.to_lowercase().contains(i));
        if resolved.split('/').any(|part| self.same(part, LOCAL_HISTORY)) && resolved.split('/').any(is_ide) {
            return Safety::blocked(
                "Your IDE's Local History: every change it saw, committed or not. Often the only copy of lost work.",
            );
        }
        if is_directory && verdict.level == Level::Safe && holds_local_history(&resolved) {
            verdict = Safety::caution(
                "Holds an IDE's Local History, which can have code you never committed. Its caches and index folders can go.",
            );
        }
        // Only ever stricter: protected stays protected.
        let inside = |app: &&RunningApp| !app.path.is_empty() && self.within(&app.path, &resolved);
        if let Some(app) = self.apps.running.iter().find(inside) {
            return Safety::quit(app, "files in here");
        }
        // A virtual machine's disk while the app that runs it is open.
        let is_machine = is_virtual_machine(&resolved);
        let runs_machines = |app: &&RunningApp| {
            VM_APPS.iter().any(|a| a.eq_ignore_ascii_case(&app.id) || a.eq_ignore_ascii_case(&app.name))
        };
        if let Some(app) = self.apps.running.iter().filter(|_| is_machine).find(runs_machines) {
            return Safety::quit(app, "this virtual machine's disk");
        }
        verdict
    }

    /// The person's word beats every rule: a protected folder, anything
    /// inside it, and anything containing it (removing a parent would take
    /// the protected folder with it).
    pub fn user_protection(&self, path: &str) -> Option<Safety> {
        self.protected.iter().find_map(|folder| {
            if self.within(path, folder) {
                let which = if self.same(path, folder) { "this folder" } else { paths::name(folder) };
                return Some(Safety::blocked(format!("You protected {which} in Settings.")));
            }
            self.within(folder, path).then(|| {
                Safety::blocked(format!("Contains {}, a folder you protected in Settings.", paths::name(folder)))
            })
        })
    }

    /// The same, for a path whose links haven't been followed yet.
    pub fn user_protection_of(&self, path: &str) -> Option<Safety> {
        self.user_protection(&self.tidy(path)).or_else(|| self.user_protection(&self.canonical(path)))
    }

    /// Emptying a folder spares protected folders inside it, but not one
    /// it's inside of.
    pub fn is_in_protected(&self, path: &str) -> bool {
        let forms = [self.tidy(path), self.canonical(path)];
        self.protected.iter().any(|folder| forms.iter().any(|path| self.within(path, folder)))
    }

    /// A tool's own cleanup command. Most only drop downloads the tool
    /// fetches again; one that can remove something people made says so.
    pub fn command(command: &str) -> Safety {
        match command {
            DOCKER_PRUNE => Safety::caution(
                "Runs `docker system prune`: removes stopped containers, networks no container uses, dangling images and the build cache. Volumes are kept, but anything saved inside a stopped container is lost.",
            ),
            DOCKER_IMAGE_PRUNE => Safety::caution(
                "Runs `docker image prune --all`: removes every image not used by a container. Images download again when needed, and volumes stay untouched.",
            ),
            DOCKER_BUILDER_PRUNE => Safety::safe(
                "Runs `docker builder prune --all`: clears Docker and Buildx build caches. Images and volumes stay untouched.",
            ),
            _ if command.contains("lfs prune") => Safety::caution(
                "Runs `git lfs prune`: removes old local copies of big files. The remote is asked about each one first, those no commit uses any more too, and if it's missing any, nothing is removed.",
            ),
            _ if command.starts_with("ollama rm ") => Safety::caution(format!(
                "Runs `{command}`: removes this Ollama model and frees any blobs no other model uses. Pull it again if you need it."
            )),
            _ if command.starts_with("xcrun simctl erase ") => Safety::caution(format!(
                "Runs `{command}`: resets all installed apps and data inside this simulator. Quit Simulator first."
            )),
            _ if command.contains("sdkmanager") && command.contains("--uninstall") => Safety::caution(format!(
                "Runs `{command}`: uninstalls this Android SDK component. Reinstall via Android Studio SDK Manager if needed."
            )),
            _ => Safety::safe(format!("Runs `{command}`, the tool's own cleanup.")),
        }
    }

    /// A path on a drive other than the startup disk. There's no app data
    /// to protect there, but there is the drive's own housekeeping, and
    /// drives Ballast mustn't write to at all.
    fn drive(&self, drive: &DriveFacts, path: &str, is_directory: bool) -> Safety {
        let name = &drive.name;
        if !drive.is_connected {
            return Safety::blocked(format!("{name} isn't connected."));
        }
        if !drive.is_local {
            return Safety::blocked("Ballast doesn't clean network drives.");
        }
        if drive.is_backup {
            return Safety::blocked("A Time Machine backup drive. Manage backups in Time Machine so they stay intact.");
        }
        if drive.is_read_only {
            return Safety::blocked("This drive is read-only.");
        }
        let rest = path.get(drive.mount.len()..).filter(|_| self.within(path, &drive.mount)).unwrap_or("");
        let Some(first) = rest.split('/').find(|p| !p.is_empty()) else {
            return Safety::blocked("That's the whole drive. Clean what's on it instead.");
        };
        if let Some(system) = &drive.holds_system {
            return Safety::blocked(format!(
                "{name} holds a {system} installation. Ballast only cleans drives that hold your own files."
            ));
        }
        if first == ".Trashes" || first.starts_with(".Trash-") || first == ".Trash" {
            return Safety::blocked("The drive's Trash. Empty the Trash to clear it.");
        }
        if DRIVE_HOUSEKEEPING.iter().any(|h| h.eq_ignore_ascii_case(first)) {
            return Safety::blocked(format!(
                "{first} is how the system keeps track of this drive or what's installed on it. Removing it can damage its index, backups or apps."
            ));
        }
        #[cfg(target_os = "linux")]
        if self.system == System::Linux && paths::exists(path) && !temporary::is_owned_by_user(path) {
            return Safety::blocked("Owned by another account or a system service.");
        }
        if let Some(bundle) = library_bundle(path).filter(|b| b.is_inside) {
            return Safety::blocked(bundle.inside_reason());
        }
        self.own_files(path, is_directory).unwrap_or_else(|| Safety::safe(format!("Your own files on {name}.")))
    }

    /// A path on the startup disk.
    fn location(&self, path: &str, is_directory: bool) -> Safety {
        // On a Mac the home folder is one of the roots outside it.
        if !self.within(path, &self.home) || (self.system == System::Mac && self.same(path, &self.home)) {
            return match self.system {
                System::Mac => self.outside_home_on_mac(path, is_directory),
                System::Linux => self.outside_home_on_linux(path, is_directory),
                System::Windows => self.outside_home_on_windows(path, is_directory),
            };
        }
        let parts: Vec<&str> = path[self.home.len()..].split('/').filter(|p| !p.is_empty()).collect();
        let Some(first) = parts.first() else { return Safety::blocked("That's your home folder.") };
        if parts.len() == 1 {
            if is_directory {
                return Safety::blocked(format!(
                    "{first} is one of your account's main folders. Clean what's inside it instead."
                ));
            }
            if first.starts_with('.') || (self.system == System::Windows && self.fold(first).starts_with("ntuser")) {
                return Safety::blocked(format!("{first} is a settings file apps and your shell rely on."));
            }
            return Safety::safe("Your file.");
        }

        // What Ballast knows about this exact location beats every general
        // rule below, except that nothing inside a library bundle may go
        // unless the entry explicitly marks a cache in there.
        let known = self.known(path);
        if let Some(bundle) = library_bundle(path).filter(|b| b.is_inside) {
            return match known {
                Some(known) if known.level() == Level::Blocked => Safety::blocked(known.reason()),
                Some(known) if known.entry.inside_library => self.verdict(&known, path, false),
                _ => Safety::blocked(bundle.inside_reason()),
            };
        }
        if let Some(verdict) = self.cursor_sandbox(path) {
            return verdict;
        }
        if let Some(known) = known {
            return self.verdict(&known, path, false);
        }
        let area = match self.system {
            System::Mac => self.library(&parts),
            System::Linux => self.xdg(&parts),
            System::Windows => self.app_data(&parts),
        };
        if let Some(verdict) = area {
            return verdict;
        }
        if let Some(tool) = first.strip_prefix('.') {
            return self.tool_folder(tool, &parts);
        }
        if let Some(verdict) = self.own_files(path, is_directory) {
            return verdict;
        }
        if PERSONAL_FOLDERS.iter().any(|f| self.same(f, first)) {
            return Safety::caution(format!(
                "In your {first} folder. Ballast can't tell what these files are, so check you don't need them."
            ));
        }
        Safety::safe("Your own files.")
    }

    /// `~/.tool/…`
    fn tool_folder(&self, tool: &str, parts: &[&str]) -> Safety {
        if tool == "Trash" {
            return Safety::safe("Already in the Trash.");
        }
        if tool == "cache" || tool == "npm" || parts[1..].iter().any(|p| is_plain_cache_name(p)) {
            return Safety::safe("Tool cache, downloaded again when needed.");
        }
        if let Some(app) = self.apps.running_owner(&[tool]) {
            return Safety::quit(app, &format!(".{tool}"));
        }
        if parts[1..].iter().any(|p| is_log_name(p)) {
            return Safety::caution(LOGS);
        }
        Safety::caution(format!("Belongs to {tool}. Removing it may break that tool until you reinstall it."))
    }

    /// What ordinary folders can turn out to be, the same on every disk.
    fn own_files(&self, path: &str, is_directory: bool) -> Option<Safety> {
        if let Some(verdict) = self.build_output(path) {
            return Some(verdict);
        }
        if is_directory && paths::exists(&join(path, ".git")) {
            return Some(Safety::caution("A git repository. Anything not pushed would be lost."));
        }
        if path.ends_with(".app") {
            return Some(Safety::caution("An app. Removing it uninstalls it."));
        }
        if let Some(bundle) = library_bundle(path) {
            return Some(Safety::caution(bundle.reason()));
        }
        let extension = paths::extension(path);
        let installs = |list: &[&str]| list.contains(&extension.as_str());
        if installs(&MAC_INSTALLERS) || (self.system != System::Mac && installs(&OTHER_INSTALLERS)) {
            return Some(Safety::safe("An installer or disk image. You can download it again if you need it."));
        }
        let held = if is_directory { held_library_bundle(path) } else { None };
        held.map(|held| Safety::caution(held.holder_reason()))
    }

    /// Project build output, or None when it isn't any. Most comes back
    /// with the next install or build; a virtualenv with no lockfile or
    /// committed Pods may not.
    pub fn build_output(&self, path: &str) -> Option<Safety> {
        if let Some(kind) = ArtifactKind::detect(path) {
            return Some(match kind.caveat(path) {
                Some(caveat) => Safety::caution(caveat),
                None => Safety::safe(format!("Build output ({}). Recreated by {}.", kind.title(), kind.rebuild())),
            });
        }
        if artifacts::is_project_derived_data(path) {
            return Some(match self.apps.running_owner(&["com.apple.dt.Xcode"]) {
                Some(app) => Safety::quit(app, "this build data"),
                None => Safety::safe("Xcode build data kept inside the project. Rebuilt on the next build."),
            });
        }
        None
    }

    /// The verdict a knowledge entry gives `path`. Outside home it's never
    /// more than caution: those folders are shared by every account. An
    /// older version's folder is left over even when the current version's
    /// is blocked (JetBrains settings), so that comes first.
    fn verdict(&self, known: &Match, path: &str, shared: bool) -> Safety {
        let entry = known.entry;
        if entry.older_versions_safe
            && !entry.never_touch
            && let Some(newer) = newer_sibling(&known.path)
        {
            if self.is_started_from(&known.path) {
                return Safety::blocked(format!(
                    "{}: a command in ~/.local/bin starts {}, though {newer} is newer.",
                    entry.name,
                    paths::name(&known.path)
                ));
            }
            let reason = format!(
                "{}: {} is for an older version than {newer} beside it, so nothing uses it now.",
                entry.name,
                paths::name(&known.path)
            );
            return if shared { Safety::caution(reason) } else { Safety::safe(reason) };
        }
        if known.level() == Level::Blocked {
            return Safety::blocked(known.reason());
        }
        if let Some(app) = self.apps.running_owner(&known.owner_keys(path)) {
            let reason =
                format!("{} is open and uses this ({}). Quit it first so nothing breaks.", app.name, entry.name);
            return Safety::quit_because(app, reason);
        }
        if shared || known.level() == Level::Caution {
            return Safety::caution(known.reason());
        }
        Safety::safe(known.reason())
    }

    /// Whether a command people start leads to this version: someone may have
    /// gone back to an older one.
    fn is_started_from(&self, path: &str) -> bool {
        let (commands, version) = (paths::join(&self.home, ".local/bin"), paths::canonical(path));
        paths::names_in(&commands).iter().any(|name| {
            let command = paths::join(&commands, name);
            let started = paths::canonical(&command);
            started != command && (started == version || paths::is_inside(&started, &version))
        })
    }

    /// `cursor-sandbox-cache` in this account's temporary folder: build
    /// caches that wait for Cursor to quit, and are safe once it has.
    fn cursor_sandbox(&self, path: &str) -> Option<Safety> {
        if !temporary::is_cursor_sandbox_cache(path, &self.temporary) {
            return None;
        }
        if !temporary::is_owned_by_user(path) {
            return Some(Safety::blocked("Temporary files owned by another account or a system service."));
        }
        // The app itself before its helpers, so quitting asks the app.
        let id = temporary::CURSOR_BUNDLE_ID;
        let running = &self.apps.running;
        let cursor = running
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case(id) || a.name.eq_ignore_ascii_case("cursor"))
            .or_else(|| running.iter().find(|a| a.id.to_lowercase().starts_with(&format!("{id}."))));
        Some(match cursor {
            Some(cursor) => Safety::quit_because(
                cursor,
                format!(
                    "{} is open and uses this (Cursor sandbox cache). Quit it first so nothing breaks.",
                    cursor.name
                ),
            ),
            None => Safety::safe(
                "Cursor sandbox cache. Redirected build caches Cursor's sandbox writes (Go, npm, Cargo, pip and similar tools). The next sandboxed command rebuilds them.",
            ),
        })
    }
}
