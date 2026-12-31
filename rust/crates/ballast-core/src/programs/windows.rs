//! What the registry's uninstall keys, Windows' packages and Explorer's
//! record of started programs say. Reading them is `registry`'s part, so
//! this is tested everywhere.

use std::time::Duration;

use super::needed::is_shared;
use super::registry::{Entry, Package, Registry};
use super::*;

const EXPLORER: &str = "Windows Explorer, which notes what you start from Start, the taskbar or a folder";

/// "Microsoft.WindowsCalculator_8wekyb3d8bbwe": a name, and 13 characters
/// from its publisher's. Nothing in it can lead to another folder.
pub(crate) fn is_family(id: &str) -> bool {
    let Some((name, publisher)) = id.split_once('_') else { return false };
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    (3..=50).contains(&name.len())
        && name.chars().all(is_plain)
        && !name.starts_with('.')
        && !name.ends_with('.')
        && publisher.len() == 13
        && publisher.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// The family of "Name_1.0.0.0_x64__8wekyb3d8bbwe".
pub(super) fn family_of(full: &str) -> Option<String> {
    let (name, _) = full.split_once('_')?;
    let (_, publisher) = full.rsplit_once('_')?;
    Some(format!("{name}_{publisher}")).filter(|f| is_family(f))
}

fn is_full_name(full: &str) -> bool {
    family_of(full).is_some() && full.chars().all(|c| c.is_ascii_alphanumeric() || "._-~".contains(c))
}

/// Steps of 100 ns since 1601, as Unix seconds; None for "never".
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn file_time(steps: u64) -> Option<i64> {
    let seconds = (steps / 10_000_000) as i64 - 11_644_473_600;
    (seconds > 0).then(|| walker::plausible(seconds)).filter(|at| *at > 0)
}

/// A value of UserAssist: a name written with every letter 13 further, and 72
/// bytes, which end with when it was last started.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn decode_opened(name: &str, data: &[u8]) -> Option<(String, i64)> {
    let turn = |c: char| match c {
        'a'..='z' => ((c as u8 - b'a' + 13) % 26 + b'a') as char,
        'A'..='Z' => ((c as u8 - b'A' + 13) % 26 + b'A') as char,
        _ => c,
    };
    let at = u64::from_le_bytes(data.get(60..68)?.try_into().ok()?);
    Some((name.chars().map(turn).collect(), file_time(at)?))
}

/// Folders UserAssist writes as a number.
const FOLDERS: [(&str, &str); 11] = [
    ("{6D809377-6AF0-444B-8957-A3773F02200E}", "ProgramW6432"),
    ("{905E63B6-C1BF-494E-B29C-65B732D3D21A}", "ProgramW6432"),
    ("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}", "ProgramFiles(x86)"),
    ("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}", "System"),
    ("{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}", "System"),
    ("{F38BF404-1D43-42F2-9305-67DE0B28FC23}", "SystemRoot"),
    ("{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}", "LOCALAPPDATA"),
    ("{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}", "APPDATA"),
    ("{5E6C858F-0E22-4760-9AFE-EA3317B67173}", "USERPROFILE"),
    ("{5CD7AEE2-2219-4A67-B85D-6C9CE15660CB}", "UserProgramFiles"),
    ("{62AB5D82-FDC1-4DC3-A9DD-070D1D495D97}", "ProgramData"),
];

/// In one spelling: "c:/program files/x".
pub(super) fn tidy(path: &str) -> String {
    path.trim().trim_matches('"').replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// "7-Zip 24.08 (x64)" → "7-zip": a name without its version, for comparing.
pub(super) fn plain_name(name: &str) -> String {
    let name = name.to_lowercase();
    let name = name.split(" (").next().unwrap_or(&name);
    let words = name.split_whitespace();
    let is_version =
        |w: &&str| w.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit()) && w.contains(['.', '0', '1']);
    let mut kept: Vec<&str> = words.collect();
    while kept.len() > 1 && kept.last().is_some_and(is_version) {
        kept.pop();
    }
    kept.retain(|w| !matches!(*w, "version" | "-" | "(x64)" | "x64" | "64-bit"));
    kept.join(" ")
}

/// An app a package's manifest puts in the Start menu, with its name as
/// written there: "ms-resource:AppName" is one to look up. None for packages
/// that are only a part of others.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn manifest_apps(text: &str) -> Vec<String> {
    let is_true = |tag: &str| text.contains(&format!("<{tag}>true</{tag}>"));
    if is_true("Framework") || is_true("ResourcePackage") {
        return Vec::new();
    }
    let attribute = |tag: &str, name: &str| -> Option<String> {
        let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
        Some(rest.split_once('"')?.0.replace("&amp;", "&"))
    };
    let mut names: Vec<String> = Vec::new();
    for app in text
        .split("VisualElements")
        .skip(1)
        .filter(|t| t.starts_with(char::is_whitespace))
        .filter_map(|t| t.split_once('>'))
        .map(|(tag, _)| tag)
    {
        let tag = format!(" {}", app.split_whitespace().collect::<Vec<_>>().join(" "));
        if attribute(&tag, "AppListEntry").is_none_or(|shown| shown != "none") {
            names.extend(attribute(&tag, "DisplayName").filter(|n| !names.contains(n)));
        }
    }
    names
}

/// Everything known about what was started, for asking about one app.
pub(super) struct Started<'a> {
    registry: &'a Registry,
    /// When something was last started under an identifier that says nothing
    /// about whose it is ("308046B0AF4A39CB" is Firefox).
    unknown: i64,
}

/// The word that tells an app from others: the longest in its name.
fn main_word(plain: &str) -> &str {
    plain.split(' ').max_by_key(|w| w.len()).filter(|w| w.len() >= 4).unwrap_or(plain)
}

impl<'a> Started<'a> {
    /// `names` are those of every desktop app there is.
    pub fn new(registry: &'a Registry, names: &[&str]) -> Self {
        let names: Vec<String> = names.iter().map(|n| plain_name(n)).collect();
        let is_known = |entry: &str| {
            let entry = entry.to_lowercase();
            entry.contains(['\\', '!'])
                || entry.starts_with("microsoft.windows.")
                || entry.starts_with("windows.")
                || names.iter().any(|n| entry.contains(main_word(n)))
        };
        let unknown = registry.opened.iter().filter(|(entry, _)| !is_known(entry)).map(|(_, at)| *at);
        Self { registry, unknown: unknown.max().unwrap_or(0) }
    }

    /// A record of `path`: "{GUID}\Mozilla Firefox\firefox.exe" with its folder.
    fn path(&self, entry: &str) -> String {
        let (first, rest) = entry.split_once('\\').unwrap_or((entry, ""));
        let folder = FOLDERS.iter().find(|(id, _)| id.eq_ignore_ascii_case(first)).map(|(_, variable)| *variable);
        match folder.and_then(|variable| self.registry.folders.get(variable)) {
            Some(folder) => format!("{}/{}", tidy(folder), tidy(rest)),
            None => tidy(entry),
        }
    }

    /// When an app was last started. It needs a record that's clearly its
    /// own: a program in its folder, or a shortcut with its name. A later one
    /// that only may be its own moves the date, and one that could be anyone's
    /// leaves it open, so nothing in use looks unused.
    pub fn desktop_app(&self, name: &str, folder: &str) -> Option<Opened> {
        let own_name = plain_name(name);
        let folder = tidy(folder);
        let word = main_word(&own_name);
        let (mut own, mut latest) = (false, 0);
        for (entry, at) in &self.registry.opened {
            let path = self.path(entry);
            let shortcut = path.strip_suffix(".lnk").map(|p| plain_name(paths::name(p)));
            let is_named = shortcut.as_ref().is_some_and(|n| *n == own_name);
            let is_inside = !folder.is_empty() && paths::is_inside(&path, &folder);
            let label = shortcut.unwrap_or_else(|| paths::name(&path).to_owned());
            let may_be = label.contains(word) || (label.len() >= 4 && own_name.contains(&label));
            if is_named || is_inside || may_be {
                own |= is_named || is_inside;
                latest = latest.max(*at);
            }
        }
        own.then_some(Opened { at: latest, from: EXPLORER, is_complete: self.unknown <= latest })
    }

    /// "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
    pub fn packaged_app(&self, family: &str) -> Option<Opened> {
        let start = format!("{family}!");
        let times = self.registry.opened.iter().filter(|(name, _)| name.starts_with(&start)).map(|(_, at)| *at);
        Some(Opened { at: times.max()?, from: EXPLORER, is_complete: true })
    }
}

/// A folder that's one app's: not the drive, Windows, or one many share.
pub(super) fn own_folder(folder: &str, registry: &Registry) -> Option<String> {
    let path = tidy(folder);
    let known = |name: &str| registry.folders.get(name).map(|f| tidy(f));
    let is_shared = registry.folders.values().any(|f| {
        let f = tidy(f);
        path == f || paths::is_inside(&f, &path)
    });
    let is_windows = known("SystemRoot").is_some_and(|w| paths::is_inside(&path, &w));
    let is_common = paths::name(&path) == "common files" || path.contains("/common files/");
    let has_depth = path.as_bytes().get(1) == Some(&b':') && path.len() > 3;
    let installers = path.contains("/package cache") || path.contains("/installshield installation information");
    (has_depth && !is_shared && !is_windows && !is_common && !installers)
        .then(|| folder.trim().trim_matches('"').replace('\\', "/").trim_end_matches('/').to_owned())
}

/// Programs that run whatever they're given. What that does can't be shown.
const RUNNERS: [&str; 9] = [
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "rundll32.exe",
    "wscript.exe",
    "cscript.exe",
    "mshta.exe",
    "wmic.exe",
    "msiexec.exe",
];

/// Every "{…}" in a Windows Installer command or key, and what's before it.
fn codes(text: &str) -> Vec<(&str, &str)> {
    let one = |(start, _)| {
        let code = text.get(start..start + 38)?;
        let is_code = code.ends_with('}') && code[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        is_code.then_some((&text[..start], code))
    };
    text.match_indices('{').filter_map(one).collect()
}

/// The product that a Windows Installer command or its key is about. None for
/// a patch: the command names its product too, which stays.
fn product<'a>(line: &'a str, key: &'a str) -> Option<&'a str> {
    let lower = line.to_lowercase();
    let is_patch = lower.contains("msipatchremove")
        || lower.split_whitespace().filter_map(|w| w.strip_prefix(['/', '-'])).any(|option| {
            let option = option.trim_end_matches('"');
            option == "p" || ["p{", "p\"", "package", "update"].iter().any(|p| option.starts_with(p))
        });
    let found = if lower.contains("msiexec") { codes(line) } else { Vec::new() };
    match found[..] {
        _ if is_patch => None,
        // Without one in the command, the key is the product's.
        [] => codes(key).first().map(|(_, code)| *code).filter(|code| *code == key),
        [(before, code), ref more @ ..] if more.iter().all(|(_, other)| *other == code) => {
            let before = before.trim_end_matches([' ', '"']).to_lowercase();
            let names =
                |option: &str| before.ends_with(&format!("/{option}")) || before.ends_with(&format!("-{option}"));
            ["i", "x", "uninstall"].into_iter().any(names).then_some(code)
        }
        _ => None,
    }
}

/// The program and its arguments in an uninstall key, as Windows would read
/// them. None unless the program is there and is the app's own.
pub(super) fn uninstall_command(entry: &Entry, system: &str, exists: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    let line = entry.text("UninstallString").trim();
    let is_msi = entry.number("WindowsInstaller") == Some(1) || line.to_lowercase().contains("msiexec");
    if is_msi {
        let code = product(line, &entry.key)?;
        return Some(vec![format!("{}/msiexec.exe", system.trim_end_matches('/')), format!("/X{code}")]);
    }
    let (program, rest) = if let Some(quoted) = line.strip_prefix('"') {
        quoted.split_once('"')?
    } else {
        // "C:\Program Files\X\uninstall.exe /S", with no quotes: the first
        // part that's a program.
        let lower = line.to_ascii_lowercase();
        let ends = lower.match_indices(".exe").map(|(at, _)| at + 4);
        ends.map(|end| line.split_at(end))
            .find(|(program, rest)| (rest.is_empty() || rest.starts_with(' ')) && exists(&program.replace('\\', "/")))?
    };
    let program = program.replace('\\', "/");
    let name = paths::name(&program).to_lowercase();
    let is_full = program.as_bytes().get(1..3) == Some(b":/");
    if !is_full || !name.ends_with(".exe") || RUNNERS.contains(&name.as_str()) || !exists(&program) {
        return None;
    }
    let rest = rest.trim();
    Some(if rest.is_empty() { vec![program] } else { vec![program, rest.to_owned()] })
}

/// "20240131"
fn day(text: &str) -> Option<i64> {
    let text = text.trim();
    let is_day = text.len() == 8 && text.chars().all(|c| c.is_ascii_digit());
    let day = is_day.then(|| format!("{}-{}-{}T12:00:00Z", &text[..4], &text[4..6], &text[6..]))?;
    crate::dates::from_iso(&day).map(walker::plausible).filter(|at| *at > 0)
}

impl Programs {
    pub(super) fn list_windows(&self) -> Listing {
        let mut listing = Listing::default();
        let registry = (self.registry)();
        let open = (self.open)();
        for entry in &registry.entries {
            let Some(program) = self.installer(entry, &registry) else { continue };
            let is_known =
                |p: &Program| p.name == program.name && p.version == program.version && p.path == program.path;
            if !listing.programs.iter().any(is_known) {
                listing.programs.push(program);
            }
        }
        let names: Vec<String> = listing.programs.iter().map(|p| p.name.clone()).collect();
        let started = Started::new(&registry, &names.iter().map(String::as_str).collect::<Vec<_>>());
        listing.programs.extend(registry.packages.iter().filter_map(|p| self.packaged(p, &registry)));
        for program in &mut listing.programs {
            let folder = tidy(&program.path);
            let is_inside = |path: &str| !folder.is_empty() && paths::is_inside(&tidy(path), &folder);
            program.is_open = open.iter().any(|o| is_inside(&o.path));
            program.starts_by_itself = !folder.is_empty() && registry.starts.iter().any(|s| tidy(s).contains(&folder));
            program.last_opened = if program.source == Source::Packaged {
                started.packaged_app(&program.id)
            } else {
                started.desktop_app(&program.name, &program.path)
            };
        }
        listing
    }

    fn installer(&self, entry: &Entry, registry: &Registry) -> Option<Program> {
        let name = entry.text("DisplayName").trim();
        // Parts of Windows and of other programs, which Settings doesn't
        // list either.
        let is_part = entry.number("SystemComponent") == Some(1)
            || !entry.text("ParentKeyName").is_empty()
            || matches!(entry.text("ReleaseType"), "Hotfix" | "Security Update" | "Update Rollup" | "ServicePack");
        if name.is_empty() || is_part {
            return None;
        }
        let mut program = Program::new(Source::Installer, name);
        program.id.clone_from(&entry.key);
        program.target = entry.id();
        program.version = entry.text("DisplayVersion").trim().to_owned();
        let icon = entry.text("DisplayIcon").rsplit_once(',').map_or(entry.text("DisplayIcon"), |(path, _)| path);
        let icon = icon.trim().trim_matches('"').replace('\\', "/");
        let beside = |file: &str| paths::parent(file).map(str::to_owned);
        let command = uninstall_command(entry, &self.windows_tools(registry), &|p| self.is_file(p));
        let remover = command.as_ref().filter(|c| !c[0].ends_with("/msiexec.exe")).and_then(|c| beside(&c[0]));
        let folders = [Some(entry.text("InstallLocation").to_owned()), beside(&icon), remover];
        program.path = folders.into_iter().flatten().find_map(|f| own_folder(&f, registry)).unwrap_or_default();
        program.bytes = entry.number("EstimatedSize").filter(|kb| *kb > 0).map(|kb| i64::from(kb) * 1024);
        program.installed = day(entry.text("InstallDate"));
        program.uninstaller = entry.text("UninstallString").to_owned();
        program.refusal = if entry.number("NoRemove") == Some(1) {
            Some("Its installer says it can't be removed.".into())
        } else if is_shared(name) {
            Some("Windows or other programs use it.".into())
        } else if command.is_none() {
            Some("It doesn't name an uninstaller of its own that's still there. Try Settings › Apps.".into())
        } else {
            None
        };
        Some(program)
    }

    fn packaged(&self, package: &Package, registry: &Registry) -> Option<Program> {
        let family = family_of(&package.full).filter(|_| is_full_name(&package.full))?;
        // Only what the Start menu shows is an app; the rest are parts.
        let (first, others) = package.apps.split_first()?;
        let mut parts = package.full.split('_');
        let (name, version) = (parts.next()?, parts.next()?);
        let mut program = Program::new(Source::Packaged, name);
        program.name.clone_from(first);
        program.others = others.to_vec();
        program.version = version.to_owned();
        program.target.clone_from(&package.full);
        program.path = package.folder.replace('\\', "/");
        program.installed = package.installed;
        program.data = data_folder(&family, &self.home, System::Windows);
        let windows = self.windows_tools(registry);
        program.refusal = if is_store(name) {
            Some("Windows installs and updates other apps with it.".into())
        } else if DISTROS.iter().any(|d| name.contains(d)) || self.holds_linux(&family, registry) {
            Some(LINUX.into())
        } else if name == "Microsoft.SecHealthUI" {
            Some("It's how Windows shows its virus and firewall protection.".into())
        } else if is_shared(first) || is_shared(&name.replace('.', " ")) {
            Some("Windows or other programs use it.".into())
        } else if paths::is_inside(&tidy(&program.path), &tidy(paths::parent(&windows).unwrap_or("C:/Windows"))) {
            Some("It's part of Windows.".into())
        } else {
            None
        };
        program.id = family;
        Some(program)
    }

    /// Whether a Linux system of WSL is in this package's data, or came with
    /// it. It would go too, with everything in it.
    fn holds_linux(&self, family: &str, registry: &Registry) -> bool {
        let is_disk = |name: &String| name.to_lowercase().ends_with(".vhdx") || name.eq_ignore_ascii_case("rootfs");
        let data = data_folder(family, &self.home, System::Windows).map(|d| join(&d, "LocalState"));
        registry.distros.iter().any(|d| d.eq_ignore_ascii_case(family))
            || data.is_some_and(|d| paths::names_in(&d).iter().any(is_disk))
    }

    /// Whether Windows lets this package go: only PowerShell says, and it
    /// takes seconds, so it's asked about the one that's to be removed.
    pub(super) fn check_removable(&self, tool: &str, program: &Program) -> Result<()> {
        let script = format!(
            "$ProgressPreference = 'SilentlyContinue'; Get-AppxPackage -Name '{}' | Where-Object {{ $_.PackageFullName -eq '{}' }} | \
            ForEach-Object {{ \"$($_.NonRemovable) $($_.SignatureKind)\" }}",
            program.package, program.target
        );
        let run = Run::new(tool, ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script]);
        let output = run.environment(self.powershell_environment()).timeout(Duration::from_secs(120)).output();
        let output = output.map_err(|e| Error::other(e.to_string()))?;
        let answer = output.text();
        match answer.split_whitespace().collect::<Vec<_>>()[..] {
            ["False", kind] if kind != "System" => Ok(()),
            ["True" | "False", _] => Err(Error::other("It's part of Windows.")),
            _ => Err(Error::other(format!(
                "Windows doesn't say whether it can go, so Ballast leaves it. {}",
                output.tail()
            ))),
        }
    }

    /// The account's own, which packages are looked up with. Another
    /// PowerShell's modules don't work in this one.
    pub(super) fn powershell_environment(&self) -> BTreeMap<String, String> {
        let mut environment = environment::tools();
        environment.retain(|key, _| !key.eq_ignore_ascii_case("PSModulePath"));
        environment
    }

    fn is_file(&self, path: &str) -> bool {
        let path =
            if self.root.is_empty() { path.to_owned() } else { format!("{}/{}", self.root, path.replace(':', "")) };
        std::fs::metadata(paths::native(&path)).is_ok_and(|m| m.is_file())
    }

    fn windows_tools(&self, registry: &Registry) -> String {
        registry.folders.get("System").map_or_else(|| "C:/Windows/System32".into(), |f| f.replace('\\', "/"))
    }

    pub(super) fn preview_windows(&self, program: &Program) -> Result<Preview> {
        let folder = tidy(&program.path);
        let is_inside = |o: &&RunningApp| !folder.is_empty() && paths::is_inside(&tidy(&o.path), &folder);
        if let Some(open) = (self.open)().iter().find(is_inside) {
            return Err(Error::other(format!("{} is open. Quit it first.", open.name)));
        }
        let changed = || Error::other(format!("{} changed since it was listed, or is gone. Look again.", program.name));
        let registry = (self.registry)();
        let name = &program.name;
        if program.source == Source::Packaged {
            if !registry.packages.iter().any(|p| p.full == program.target) {
                return Err(changed());
            }
            // Its first start makes the disk, which may have been just now.
            if self.holds_linux(&program.id, &registry) {
                return Err(Error::other(LINUX));
            }
            let tool =
                self.tool("powershell").ok_or_else(|| Error::other("PowerShell isn't where Windows keeps it."))?;
            self.check_removable(&tool, program)?;
            let line = format!("Remove-AppxPackage -Package '{}' -ErrorAction Stop", program.target);
            let command = [&tool, "-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &line].map(str::to_owned);
            return Ok(Preview {
                program: program.clone(),
                removes: vec![program.target.clone()],
                also: Vec::new(),
                notes: vec!["Windows deletes its data with it: settings, sign-ins and what's saved inside it.".into()],
                command: Some(command.to_vec()),
                by_hand: line,
                confirmation: name.clone(),
            });
        }
        let entry = registry.entries.iter().find(|e| e.id() == program.target).ok_or_else(changed)?;
        if entry.text("UninstallString") != program.uninstaller {
            return Err(changed());
        }
        let command = uninstall_command(entry, &self.windows_tools(&registry), &|p| self.is_file(p));
        let command = command.ok_or_else(changed)?;
        Ok(Preview {
            program: program.clone(),
            removes: Vec::new(),
            also: Vec::new(),
            notes: vec!["This starts its own uninstaller, which decides what goes with it. Read what its window says before you go on there.".into()],
            by_hand: command.join(" "),
            command: Some(command),
            confirmation: name.clone(),
        })
    }
}

/// WSL's systems in the Store, by what's in their packages' names.
const DISTROS: [&str; 7] = [
    "CanonicalGroupLimited.",
    "TheDebianProject.",
    "KaliLinux.",
    "OracleAmericaInc.OracleLinux",
    "SUSE.openSUSE",
    "SUSE.SUSELinux",
    "AlmaLinuxOSFoundation.",
];

const LINUX: &str = "It may hold a whole Linux system with your files. `wsl --unregister` removes that.";

/// What other apps are installed and updated with.
fn is_store(name: &str) -> bool {
    matches!(name, "Microsoft.WindowsStore" | "Microsoft.DesktopAppInstaller" | "Microsoft.StorePurchaseApp")
}
