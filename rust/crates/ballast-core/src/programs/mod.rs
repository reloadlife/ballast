//! Apps on Linux and Windows: what's installed, when each was last opened
//! where the system says so, and uninstalling them. macOS has `apps::unused`.
//!
//! An app is removed by what installed it, never by deleting its folder: the
//! package manager on Linux, and on Windows the app's own uninstaller or, for
//! a packaged app, Windows. That can't be undone, so it goes in four steps:
//!
//! ```text
//! let programs = Programs::current();
//! let listing = programs.list(None);              // reads only
//! let preview = programs.preview(&app, &listing, &rules)?;
//!                                                 // reads only; an error says why it stays
//! // Show preview.removes, .also, .notes and .command. A person then types
//! // preview.confirmation.
//! let removed = programs.uninstall(&preview, &listing, &rules)?;
//!                                                 // checks again first; pkexec or UAC asks
//! let item = programs.leftovers(&app, &rules);    // its data, for the Trash
//! ```
//!
//! | What | Where from |
//! |---|---|
//! | Apps on Linux | `.desktop` files, and the package each belongs to: dpkg, rpm, pacman, Flatpak or Snap |
//! | Apps on Windows | The registry's uninstall keys (both views, computer and account), and its list of packages with their manifests |
//! | `last_opened` | GNOME's `application_state`, or Windows' UserAssist. Nothing else counts, access times least of all. |
//!
//! `list` starts at most three programs for each package manager there is, and
//! none on Windows. It writes nothing. `preview` of a packaged app starts one
//! PowerShell, which takes seconds: call it off the main thread. `Error::Cancelled` from
//! `uninstall` means that whoever was asked for a password said no.
//!
//! `leftovers` returns an item for `Cleaner::clean_logged`, to be agreed to
//! like any other. It's only there where the app's identifier names its data
//! folder exactly, and once the app is gone.

mod desktop;
mod flatpak;
mod linux;
mod native;
mod needed;
mod registry;
mod snap;
#[cfg(test)]
mod tests;
mod windows;

use std::collections::BTreeMap;

use crate::apps::{Inventory, RunningApp};
use crate::catalog::CleanAction;
use crate::cleaner::PlanItem;
use crate::command::{CommandError, Output, Run, environment};
use crate::paths::{self, join};
use crate::reader::Reader;
use crate::safety::{Level, Rules};
use crate::sync::unix_now;
use crate::system::System;
use crate::{Error, Result, platform, walker};

pub(crate) use flatpak::is_id as is_flatpak_id;
pub(crate) use windows::is_family;

/// What installed an app, and removes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Dpkg,
    Rpm,
    Pacman,
    Flatpak,
    Snap,
    /// An installer that's in the registry.
    Installer,
    /// A packaged app, from the Microsoft Store or not.
    Packaged,
}

impl Source {
    /// In a word a program can match on.
    pub fn word(self) -> &'static str {
        match self {
            Self::Dpkg => "dpkg",
            Self::Rpm => "rpm",
            Self::Pacman => "pacman",
            Self::Flatpak => "flatpak",
            Self::Snap => "snap",
            Self::Installer => "installer",
            Self::Packaged => "packaged",
        }
    }
}

/// The system's own record of an app being opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub at: i64,
    /// Who says so, for showing beside it.
    pub from: &'static str,
    /// Whether it would have noticed the app since then too. Without that,
    /// `at` is only the last time anybody knows of.
    pub is_complete: bool,
}

/// Something installed that has an app in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub name: String,
    /// Other apps in the same package, which go with it.
    pub others: Vec<String>,
    /// The desktop file's name, the registry key's or the package family.
    pub id: String,
    pub source: Source,
    /// The package's name, which is what people know it by.
    pub package: String,
    pub version: String,
    /// Its desktop file on Linux, its folder on Windows; empty when unknown.
    pub path: String,
    /// What the package manager or installer says it takes. None when it
    /// doesn't, and the index has no size for its folder either.
    pub bytes: Option<i64>,
    /// When it was installed or last updated: most only keep that.
    pub installed: Option<i64>,
    pub last_opened: Option<Opened>,
    /// It starts when someone logs in, so nobody has to open it.
    pub starts_by_itself: bool,
    pub is_open: bool,
    /// The folder its identifier names, with settings and sign-ins.
    pub data: Option<String>,
    /// Why Ballast doesn't uninstall it.
    pub refusal: Option<String>,
    /// What its remover calls it: one exact version of one package.
    target: String,
    /// Which Flatpak installation it's in.
    installation: String,
    /// The program a desktop file starts.
    program: String,
    /// The command line in the registry.
    uninstaller: String,
}

impl Program {
    fn new(source: Source, package: &str) -> Self {
        Self {
            name: package.to_owned(),
            others: Vec::new(),
            id: package.to_owned(),
            source,
            package: package.to_owned(),
            version: String::new(),
            path: String::new(),
            bytes: None,
            installed: None,
            last_opened: None,
            starts_by_itself: false,
            is_open: false,
            data: None,
            refusal: None,
            target: package.to_owned(),
            installation: String::new(),
            program: String::new(),
            uninstaller: String::new(),
        }
    }

    /// A made-up one, for the tests of a page. Nothing would find it to
    /// uninstall.
    pub fn example(name: &str, package: &str) -> Self {
        Self { name: name.to_owned(), ..Self::new(Source::Dpkg, package) }
    }

    /// Not opened in `months`, as far as a record goes that would know.
    pub fn is_unused(&self, months: i64, now: i64) -> bool {
        let cutoff = now - (months as f64 * 30.44 * 86_400.0) as i64;
        let is_old = self.last_opened.as_ref().is_some_and(|o| o.is_complete && o.at < cutoff);
        is_old && !self.starts_by_itself && !self.is_open
    }
}

#[derive(Debug, Clone, Default)]
pub struct Listing {
    /// By name.
    pub programs: Vec<Program>,
    /// Why some may be missing.
    pub problems: Vec<String>,
}

impl Listing {
    /// By what someone typed: a name, a package or an identifier, whole.
    pub fn find(&self, asked: &str) -> Vec<&Program> {
        let exact: Vec<&Program> =
            self.programs.iter().filter(|p| p.package == asked || p.id == asked || p.target == asked).collect();
        if !exact.is_empty() {
            return exact;
        }
        let asked = asked.to_lowercase();
        let is_named =
            |p: &&Program| [&p.name, &p.package, &p.id].into_iter().chain(&p.others).any(|n| n.to_lowercase() == asked);
        self.programs.iter().filter(is_named).collect()
    }

    /// The app in a package, when it's another one's.
    fn app_in(&self, package: &str) -> Option<&str> {
        self.programs.iter().find(|p| p.package == package || p.target == package).map(|p| p.name.as_str())
    }
}

/// Another package that goes, because it needs this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Also {
    pub package: String,
    /// The app in it, if there is one.
    pub app: Option<String>,
}

/// Exactly what uninstalling something does.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub program: Program,
    /// What the remover says it takes out: the package, and parts of it that
    /// are packages of their own. Empty for a Windows installer, which only
    /// says so in its own window.
    pub removes: Vec<String>,
    /// Packages that need it and go too.
    pub also: Vec<Also>,
    pub notes: Vec<String>,
    /// What runs. None when nothing here can ask for an administrator's
    /// password; then `by_hand` is the way.
    pub command: Option<Vec<String>>,
    /// The same for someone who'd rather type it.
    pub by_hand: String,
    /// What a person has to type: the package, and every other one that goes.
    pub confirmation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// False when an uninstaller ended, or is still open, with the app there.
    pub is_gone: bool,
    pub message: String,
}

/// This computer's apps, or a made-up computer's.
pub struct Programs {
    pub system: System,
    home: String,
    /// In front of every system folder; empty but in tests.
    root: String,
    /// Where tools anyone may bring are looked up.
    path: String,
    /// Where those that change the system are. Only root writes there.
    system_path: String,
    is_root: bool,
    registry: fn() -> registry::Registry,
    open: fn() -> Vec<RunningApp>,
}

impl Programs {
    pub fn current() -> Self {
        Self {
            system: System::CURRENT,
            home: paths::home().to_owned(),
            root: String::new(),
            path: environment::path().to_owned(),
            // Never from PATH or another variable, which anyone can set.
            system_path: registry::system_folder().map_or_else(
                || "/usr/bin:/bin:/usr/sbin:/sbin".into(),
                |system| format!(r"{system};{system}\WindowsPowerShell\v1.0"),
            ),
            is_root: cfg!(unix) && platform::user_id() == 0,
            registry: registry::read,
            open: Inventory::open_programs,
        }
    }

    /// Every app that something here can uninstall. Sizes nobody recorded
    /// come from the index, if there is one.
    pub fn list(&self, reader: Option<&Reader>) -> Listing {
        let mut listing = match self.system {
            System::Mac => Listing::default(),
            System::Linux => self.list_linux(),
            System::Windows => self.list_windows(),
        };
        for program in &mut listing.programs {
            if program.bytes.is_none() && self.system == System::Windows {
                program.bytes = reader.filter(|_| !program.path.is_empty()).and_then(|r| r.size(&program.path));
            }
            if program.package.eq_ignore_ascii_case("ballast") || program.package.starts_with("ballast-desktop") {
                program.refusal = Some("Ballast can't uninstall itself while it runs.".into());
            }
        }
        listing.programs.sort_by(|a, b| crate::text::natural(&a.name, &b.name));
        listing
    }

    /// What uninstalling `program` would do, asked of its remover now. An
    /// error is why it can't go.
    pub fn preview(&self, program: &Program, listing: &Listing, rules: &Rules) -> Result<Preview> {
        if let Some(refusal) = &program.refusal {
            return Err(Error::other(refusal));
        }
        if self.system == System::Windows
            && !program.path.is_empty()
            && let Some(verdict) = rules.user_protection_of(&program.path)
        {
            return Err(Error::other(verdict.reason));
        }
        let preview = match program.source {
            Source::Dpkg | Source::Rpm | Source::Pacman => self.preview_native(program, listing),
            Source::Flatpak => self.preview_flatpak(program),
            Source::Snap => self.preview_snap(program),
            Source::Installer | Source::Packaged => self.preview_windows(program),
        }?;
        Ok(preview)
    }

    /// Does what `preview` said, if that's still what would happen. Waits for
    /// whoever has to type a password, and for the remover to end.
    pub fn uninstall(&self, preview: &Preview, listing: &Listing, rules: &Rules) -> Result<Removed> {
        let program = &preview.program;
        if self.preview(program, listing, rules)? != *preview {
            return Err(Error::other("What would be removed has changed since you saw it. Look at it again."));
        }
        let Some(command) = &preview.command else {
            return Err(Error::other(format!(
                "Nothing here can ask for an administrator's password. Run it yourself: {}",
                preview.by_hand
            )));
        };
        if program.source == Source::Installer {
            registry::launch(&command[0], &command[1..])?;
        } else {
            self.remove(command, preview)?;
        }
        let is_gone = !self.is_installed(program);
        let name = &program.name;
        let message = if is_gone {
            format!("{name} is uninstalled.")
        } else if program.source == Source::Installer {
            format!("{name} is still there. Its uninstaller is still open, or was closed without removing it.")
        } else {
            format!("{name} is still there, although nothing went wrong. Try it by hand: {}", preview.by_hand)
        };
        Ok(Removed { is_gone, message })
    }

    fn remove(&self, command: &[String], preview: &Preview) -> Result<()> {
        // In this terminal's foreground and with no deadline: pkexec may ask
        // there, and a package manager stopped halfway breaks the system.
        let environment =
            if self.system == System::Windows { self.powershell_environment() } else { self.environment() };
        let run = Run::new(&command[0], &command[1..]).environment(environment).attended();
        let output = run.output().map_err(|e| Error::other(e.to_string()))?;
        let asks = paths::name(&command[0]) == "pkexec";
        match output.status {
            0 => Ok(()),
            // The dialog was closed.
            126 if asks => Err(Error::Cancelled),
            _ => {
                let said = crate::text::plain(&output.tail().replace('\n', " "));
                let name = &preview.program.name;
                let by_hand = &preview.by_hand;
                // dpkg goes on with the others when it refuses one.
                let is_dpkg = preview.program.source == Source::Dpkg;
                let is_gone = |a: &&Also| is_dpkg && !self.is_installed(&Program::new(Source::Dpkg, &a.package));
                let gone: Vec<&str> = preview.also.iter().filter(is_gone).map(|a| a.package.as_str()).collect();
                let but =
                    if gone.is_empty() { String::new() } else { format!(", but {} went", crate::text::list(&gone)) };
                Err(Error::other(format!("{name} wasn't uninstalled{but}. {said}\nBy hand it's: {by_hand}")))
            }
        }
    }

    fn is_installed(&self, program: &Program) -> bool {
        match program.source {
            Source::Dpkg | Source::Rpm | Source::Pacman => self.is_installed_native(program),
            // Both go last of what they own.
            Source::Flatpak | Source::Snap => std::fs::symlink_metadata(paths::native(&program.path)).is_ok(),
            Source::Installer | Source::Packaged => registry::has(program),
        }
    }

    /// What's left of `program` once it's gone: the folder its identifier
    /// names, to move to the Trash if a person agrees. None when there isn't
    /// one, or it can't go.
    pub fn leftovers(&self, program: &Program, rules: &Rules) -> Option<PlanItem> {
        let path = program.data.as_ref()?;
        let bytes = walker::measure(path)?;
        let action = CleanAction::Leftovers { id: paths::name(path).to_owned() };
        let item = PlanItem::assess(&format!("{}'s data", program.name), path, bytes, action, rules);
        (item.safety.level == Level::Caution).then_some(item)
    }

    /// English, so output can be read, and names as they are.
    fn environment(&self) -> BTreeMap<String, String> {
        let mut environment = environment::diagnostics();
        for key in ["XDG_DATA_HOME", "FLATPAK_USER_DIR", "FLATPAK_SYSTEM_DIR", "FLATPAK_CONFIG_DIR", "XDG_SESSION_ID"] {
            if let Ok(value) = std::env::var(key) {
                environment.insert(key.into(), value);
            }
        }
        environment.insert("LC_ALL".into(), "C.UTF-8".into());
        environment.insert("HOME".into(), self.home.clone());
        environment.insert("PATH".into(), self.path.clone());
        environment
    }

    /// One of the system's own tools.
    fn tool(&self, name: &str) -> Option<String> {
        environment::locate(name, &self.system_path)
    }

    fn ask(&self, program: &str, arguments: &[&str]) -> std::result::Result<Output, CommandError> {
        Run::new(program, arguments.iter().copied()).environment(self.environment()).output()
    }

    /// A file or folder of the system's.
    fn system_file(&self, path: &str) -> String {
        format!("{}{path}", self.root)
    }

    /// `line` as root: as it is when this is root already, or through pkexec.
    fn as_root(&self, line: Vec<String>) -> Option<Vec<String>> {
        if self.is_root {
            return Some(line);
        }
        Some([vec![self.tool("pkexec")?], line].concat())
    }
}

/// Whether anything with this data folder is installed, for an account. True
/// when that can't be told.
pub(crate) fn is_data_in_use(id: &str, home: &str, system: System) -> bool {
    match system {
        System::Mac => true,
        System::Linux => flatpak::is_installed(id, home, ""),
        System::Windows => registry::has_family(id),
    }
}

/// Where `id`'s data is: the one folder an identifier names exactly.
pub(crate) fn data_folder(id: &str, home: &str, system: System) -> Option<String> {
    match system {
        System::Linux if is_flatpak_id(id) => Some(join(&join(home, ".var/app"), id)),
        System::Windows if is_family(id) => Some(join(&join(home, "AppData/Local/Packages"), id)),
        _ => None,
    }
}

/// How old GNOME's file may be while GNOME is what's being used.
const KEPT_UP: i64 = 7 * 86_400;

fn is_kept_up(saved: Option<i64>) -> bool {
    saved.is_some_and(|at| unix_now() - at < KEPT_UP)
}

fn failed(tool: &str, error: impl std::fmt::Display) -> String {
    format!("{tool} couldn't be asked: {error}")
}
