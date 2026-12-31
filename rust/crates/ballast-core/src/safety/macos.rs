//! macOS: ~/Library, and what's outside the home folder.

use super::*;

/// Library areas that hold settings, credentials or data apps can't rebuild.
const PROTECTED_AREAS: [&str; 26] = [
    "Keychains",
    "Preferences",
    "Mail",
    "Messages",
    "Accounts",
    "Mobile Documents",
    "CloudStorage",
    "Calendars",
    "Application Scripts",
    "LaunchAgents",
    "Safari",
    "Cookies",
    "Autosave Information",
    "Sharing",
    "IdentityServices",
    "Passes",
    "Photos",
    "Metadata",
    "Suggestions",
    "Assistant",
    "Fonts",
    "Keyboard Layouts",
    "Input Methods",
    "Services",
    "PreferencePanes",
    "Frameworks",
];

/// Containers and support folders that belong to macOS rather than an app.
pub fn is_system_owned(name: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with("com.apple.")
        || name.starts_with("group.com.apple.")
        || name.contains(".com.apple.")
        || [
            "apple",
            "addressbook",
            "callhistorydb",
            "clouddocs",
            "knowledge",
            "icdd",
            "syncservices",
            "dock",
            "mobilesync",
            "crashreporter",
            "com.apple",
        ]
        .contains(&name.as_str())
}

impl Rules<'_> {
    /// `~/Library/…`; None for anywhere else.
    pub(super) fn library(&self, parts: &[&str]) -> Option<Safety> {
        if !self.same(parts[0], "Library") {
            return None;
        }
        let [_, area, owner, below @ ..] = parts else {
            return Some(Safety::blocked("Part of your Library's structure that macOS relies on."));
        };
        if PROTECTED_AREAS.iter().any(|a| self.same(a, area)) {
            return Some(Safety::blocked(format!(
                "{area} holds settings or personal data that macOS and apps rely on."
            )));
        }
        let keys: Vec<&str> = [*owner].into_iter().chain(below.first().copied()).collect();
        let running = || self.apps.running_owner(&keys);
        let cache_below = below.iter().any(|p| is_cache_name(p));
        Some(match self.fold(area).as_ref() {
            "caches" | "logs" => match running() {
                Some(app) => Safety::quit(app, "this cache"),
                None => {
                    let what = if self.same(area, "Logs") { "Logs" } else { "App cache" };
                    Safety::safe(format!("{what}. The app rebuilds it when needed."))
                }
            },
            // Cookie stores and website data: removing them signs people out.
            "httpstorages" | "webkit" => match running() {
                Some(app) => Safety::quit(app, "these sign-ins"),
                None => {
                    Safety::caution("Cookies and website data an app keeps. Removing them signs you out of the app.")
                }
            },
            "saved application state" => match running() {
                Some(app) => Safety::quit(app, if cache_below { "this cache" } else { "its saved windows" }),
                None => Safety::safe("Saved window positions. Harmless to remove."),
            },
            "application support" | "containers" | "group containers" => {
                if cache_below {
                    return Some(match running() {
                        Some(app) => Safety::quit(app, "this cache"),
                        None => Safety::safe(format!("Cache inside {owner}'s data. Rebuilt when needed.")),
                    });
                }
                if running().is_none() && is_system_owned(owner) {
                    return Some(Safety::blocked("Used by macOS itself. Removing it can break system features."));
                }
                match running().map(|a| &a.name).or_else(|| self.apps.installed_owner(&keys).map(|a| &a.name)) {
                    Some(app) => self.app_data_reason(app),
                    // Not provably orphaned: many background services and
                    // helpers have no app bundle to match against.
                    None => Safety::blocked(format!(
                        "Ballast can't tell which app uses {owner}, so it stays protected. If you're sure the app is gone, delete it in Finder."
                    )),
                }
            }
            "developer" => {
                if parts.contains(&"DerivedData") || parts[2..].iter().any(|p| is_cache_name(p)) {
                    match self.apps.running_owner(&["com.apple.dt.Xcode"]) {
                        Some(app) => Safety::quit(app, "this build data"),
                        None => Safety::safe("Xcode build data, rebuilt on the next build."),
                    }
                } else {
                    Safety::blocked(
                        "Developer tool data. Use Xcode's own cleanup or `xcrun simctl` so the tools stay consistent.",
                    )
                }
            }
            _ if parts[2..].iter().any(|p| is_cache_name(p)) => match running() {
                Some(app) => Safety::quit(app, "this cache"),
                None => Safety::safe("Cache, rebuilt when needed."),
            },
            _ => Safety::blocked(format!(
                "Inside ~/Library/{area}, which apps rely on. Only caches in here can be cleaned."
            )),
        })
    }

    pub(super) fn app_data_reason(&self, app: &str) -> Safety {
        Safety::blocked(format!(
            "{app}'s data: settings, logins, profiles. Removing it can break {app} or lose data. Clear it from inside the app instead."
        ))
    }

    /// Location alone isn't a reason to refuse. System structure and managed
    /// data stay protected, and everything else needs a look.
    pub(super) fn outside_home_on_mac(&self, path: &str, is_directory: bool) -> Safety {
        let inside = |root: &str| self.within(path, root);
        let any = |roots: &[&str]| roots.iter().any(|r| inside(r));
        const ROOTS: [&str; 11] = [
            "/",
            "/Users",
            "/Users/Shared",
            "/Volumes",
            "/private",
            "/private/var",
            "/private/tmp",
            "/private/var/tmp",
            "/private/var/folders",
            "/opt",
            "/usr/local",
        ];
        if ROOTS.iter().any(|r| self.same(r, path)) || self.within(&self.home, path) {
            return Safety::blocked(
                "This is a system, account or shared root folder. Clean individual items inside it instead.",
            );
        }
        if any(&[
            "/System",
            "/bin",
            "/sbin",
            "/dev",
            "/private/etc",
            "/private/var/db",
            "/private/var/vm",
            "/private/var/root",
            "/private/var/run",
            "/private/var/protected",
            "/private/var/audit",
            "/private/var/backups",
            "/private/var/spool",
            "/private/var/log",
            "/private/var/networkd",
        ]) {
            return Safety::blocked("macOS manages these system files. Use the owning system tool to clean them.");
        }
        if inside("/usr") && !inside("/usr/local") {
            return Safety::blocked("Part of macOS's installed tools and libraries.");
        }
        let bundle = library_bundle(path);
        if let Some(bundle) = bundle.as_ref().filter(|b| b.is_inside) {
            return Safety::blocked(bundle.inside_reason());
        }
        if let Some(verdict) = self.cursor_sandbox(path) {
            return verdict;
        }
        // Known locations outside home (sound libraries, Bazel output) can
        // be offered, but never as more than caution: they're shared.
        if let Some(known) = self.known(path) {
            if inside("/private/var/tmp") && !temporary::is_owned_by_user(path) {
                return Safety::blocked("Owned by another account or a system service.");
            }
            return self.verdict(&known, path, true);
        }
        if any(&[
            "/opt/homebrew",
            "/usr/local/bin",
            "/usr/local/sbin",
            "/usr/local/lib",
            "/usr/local/include",
            "/usr/local/share",
            "/usr/local/opt",
            "/usr/local/etc",
            "/usr/local/var",
            "/usr/local/Cellar",
            "/usr/local/Caskroom",
            "/usr/local/Homebrew",
        ]) {
            return Safety::blocked(
                "Installed tools and package-manager data. Use Homebrew or the owning tool to remove them.",
            );
        }
        if inside("/Applications") {
            return Safety::blocked(
                "Use the app uninstall action so its running state and associated data are checked.",
            );
        }
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        if inside("/Library") {
            // System-wide caches and logs may be reviewed, but not the roots.
            let area = parts.get(1).is_some_and(|a| self.same(a, "Caches") || self.same(a, "Logs"));
            let Some(owner) = parts.get(2).filter(|_| area) else {
                return Safety::blocked(
                    "System-wide app data and configuration. Use the owning app or its uninstaller.",
                );
            };
            if is_system_owned(owner) {
                return Safety::blocked("This cache belongs to macOS. Use the system's own cleanup.");
            }
            return match self.apps.running_owner(&[owner]) {
                Some(app) => Safety::quit(app, "these files"),
                None => Safety::caution("A shared cache or log. Review it first; macOS permissions still apply."),
            };
        }
        if inside("/Users") && !inside("/Users/Shared") {
            return Safety::blocked("Another account's home folder. Clean files from that account instead.");
        }
        if parts.iter().any(|p| *p == ".Trashes" || DRIVE_HOUSEKEEPING.iter().any(|h| self.same(h, p))) {
            return Safety::blocked("Disk bookkeeping or backup data. Use the system's cleanup tools.");
        }
        if let Some(bundle) = bundle {
            return Safety::caution(bundle.reason());
        }
        if parts.iter().any(|p| p.ends_with(".code_sign_clone")) {
            return Safety::blocked(
                "App runtime clones, which may share disk blocks with the installed app. Quit and relaunch the owning app so it can retire unused clones; restart macOS if they persist. Ballast does not delete running-app infrastructure.",
            );
        }
        // /var/folders holds caches for every user and system service.
        if inside("/private/var/folders") && (parts.len() <= 6 || !temporary::is_owned_by_user(path)) {
            return Safety::blocked(
                "A temporary-files root or files owned by another account. Choose one of your individual cache or temporary items.",
            );
        }
        // /tmp is shared too: only what this account created there.
        if inside("/private/tmp") {
            if !temporary::is_owned_by_user(path) {
                return Safety::blocked("Temporary files owned by another account or a system service.");
            }
            if temporary::is_claude_session(path, "/private/tmp") {
                return Safety::caution(CLAUDE_SESSION);
            }
            return Safety::caution(
                "Shared temporary files. Stop the scripts, builds and tools using them, then review the contents before cleaning. macOS also removes items here left unused for three days.",
            );
        }
        let root = temporary::user_root(&self.temporary);
        if ["T", "C"].iter().any(|f| paths::is_inside(path, &join(root, f))) {
            return Safety::caution(TEMPORARY);
        }
        self.elsewhere(path, is_directory)
    }

    /// Outside home, and nothing the system or an app is known to own.
    pub(super) fn elsewhere(&self, path: &str, is_directory: bool) -> Safety {
        if let Some(verdict) = self.build_output(path) {
            return verdict;
        }
        if is_directory && paths::exists(&join(path, ".git")) {
            return Safety::caution(
                "A Git working copy. Use Projects to remove a linked worktree while keeping its branch.",
            );
        }
        Safety::caution(format!(
            "Review this item before cleaning. Its location is allowed; {} permissions still apply.",
            if self.system == System::Mac { "macOS" } else { "the system's" }
        ))
    }
}

pub(super) const CLAUDE_SESSION: &str = "A Claude Code session's scratchpad and task output. Close or finish that session first: a running one may still need these files. Finished sessions don't read them again.";
pub(super) const TEMPORARY: &str = "Temporary build or app files. Stop the related builds, deployments and apps, then review the contents before cleaning. Temporary working copies may contain work you need.";
