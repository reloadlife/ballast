//! dpkg, rpm and pacman: whose a file is, and what removing a package takes
//! with it. Each is asked itself, and only its own dry run counts.

use std::collections::HashSet;

use super::linux::Owned;
use super::needed::is_needed;
use super::*;

/// Files that start a desktop, or the screen to log in at. Whatever package
/// has one is needed.
const SESSIONS: [&str; 2] = ["/usr/share/xsessions", "/usr/share/wayland-sessions"];

const DPKG_FIELDS: &str = "${Package}\\t${Architecture}\\t${db:Status-Status}\\t${Essential}\\t${Protected}\\t\
    ${Priority}\\t${Section}\\t${Installed-Size}\\t${db-fsys:Last-Modified}\\t${Version}\\t${db:Status-Want}\\n";
const RPM_FIELDS: &str = "P\\t%{NAME}\\t%{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}\\t%{VERSION}-%{RELEASE}\\t%{LONGSIZE}\\t\
    %{INSTALLTIME}\\n[F\\t%{FILENAMES}\\n]";

const NEEDED: &str = "The system or your desktop needs it.";

/// What dpkg knows about a package.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Dpkg {
    /// With its architecture when that isn't this computer's.
    pub name: String,
    pub is_needed: bool,
    /// Someone told apt to leave it as it is.
    pub is_held: bool,
    pub bytes: Option<i64>,
    pub installed: Option<i64>,
    pub version: String,
}

pub(super) fn parse_dpkg(text: &str, architecture: &str) -> Vec<Dpkg> {
    let one = |line: &str| {
        let fields: Vec<&str> = line.split('\t').collect();
        let [name, own, "installed", essential, protected, priority, section, size, installed, version, want] =
            fields[..]
        else {
            return None;
        };
        let name = if own == architecture || own == "all" { name.to_owned() } else { format!("{name}:{own}") };
        let section = section.rsplit('/').next().unwrap_or("");
        Some(Dpkg {
            is_needed: essential == "yes"
                || protected == "yes"
                || matches!(priority, "required" | "important")
                || matches!(section, "metapackages" | "tasks" | "kernel")
                || is_needed(&name),
            is_held: want == "hold",
            // In kilobytes of 1024.
            bytes: size.parse::<i64>().ok().map(|kb| kb * 1024),
            installed: installed.parse().ok(),
            version: version.to_owned(),
            name,
        })
    };
    text.lines().filter_map(one).collect()
}

/// `dpkg-query -S`: "xterm: /usr/share/applications/xterm.desktop". A file
/// of several packages is nobody's to take.
pub(super) fn parse_dpkg_owners(text: &str) -> Vec<(String, String)> {
    let one = |line: &str| {
        let (package, file) = line.split_once(": ")?;
        (!package.contains([',', ' '])).then(|| (package.to_owned(), file.to_owned()))
    };
    text.lines().filter(|l| !l.starts_with("diversion by ")).filter_map(one).collect()
}

/// What `apt-get -s` would remove. An error when it would do anything else.
pub(super) fn parse_apt(text: &str) -> std::result::Result<Vec<String>, String> {
    let mut removed = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        match (words.next(), words.next()) {
            (Some("Remv"), Some(package)) => removed.push(package.to_owned()),
            (Some("Inst"), Some(package)) => return Err(package.to_owned()),
            // Its settings in /etc too, which nobody asked for: no answer.
            (Some("Purg"), _) => return Ok(Vec::new()),
            _ => {}
        }
    }
    Ok(removed)
}

pub(super) fn parse_rpm(text: &str) -> Vec<(Program, Vec<String>)> {
    let mut found: Vec<(Program, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            ["P", name, target, version, size, installed] => {
                let mut package = Program::new(Source::Rpm, name);
                package.target = target.to_owned();
                package.version = version.to_owned();
                package.bytes = size.parse().ok();
                package.installed = installed.parse().ok();
                found.push((package, Vec::new()));
            }
            ["F", file] => found.last_mut().into_iter().for_each(|(_, files)| files.push(file.to_owned())),
            _ => {}
        }
    }
    // Asked about two of its files, rpm answers twice.
    let mut seen = HashSet::new();
    found.retain(|(package, _)| seen.insert(package.target.clone()));
    found
}

/// "ballast-lib is needed by (installed) ballast-app-1.2-3.noarch", and
/// pacman's "removing x breaks dependency 'x' required by y".
pub(super) fn needed_by(text: &str) -> Vec<String> {
    let one = |line: &str| {
        let (_, by) = line
            .split_once(" is needed by (installed) ")
            .or_else(|| line.split_once("breaks dependency ").and_then(|(_, rest)| rest.split_once(" required by ")))?;
        Some(by.trim().to_owned())
    };
    let mut names: Vec<String> = text.lines().filter_map(one).collect();
    names.sort();
    names.dedup();
    names
}

/// "/usr/share/applications/x.desktop is owned by x 1.2-3"
pub(super) fn parse_pacman_owners(text: &str) -> Vec<(String, String, String)> {
    let one = |line: &str| {
        let (file, package) = line.rsplit_once(" is owned by ")?;
        let (name, version) = package.split_once(' ')?;
        Some((file.to_owned(), name.to_owned(), version.trim().to_owned()))
    };
    text.lines().filter_map(one).collect()
}

/// `%SIZE%` and `%INSTALLDATE%` from pacman's own record of a package.
pub(super) fn parse_pacman(text: &str) -> (Option<i64>, Option<i64>) {
    let after = |field: &str| text.lines().skip_while(|l| *l != field).nth(1).and_then(|v| v.trim().parse().ok());
    (after("%SIZE%"), after("%INSTALLDATE%"))
}

/// A name no tool can take for an option or two words.
fn is_name(package: &str) -> bool {
    package.starts_with(|c: char| c.is_ascii_alphanumeric())
        && package.chars().all(|c| c.is_ascii_alphanumeric() || "+-._:~^@".contains(c))
}

impl Programs {
    /// Whose `files` are, asked of each package manager in turn.
    pub(super) fn owners(&self, files: &[&str], problems: &mut Vec<String>) -> Vec<Owned> {
        let sessions = self.session_files();
        let mut left: Vec<&str> = files.iter().copied().chain(sessions.iter().map(String::as_str)).collect();
        let mut owned = Vec::new();
        type Ask = fn(&Programs, &str, &[&str]) -> std::result::Result<Vec<Owned>, CommandError>;
        let managers: [(&str, &str, Ask); 3] = [
            ("dpkg-query", "/var/lib/dpkg/status", Self::ask_dpkg),
            ("rpm", "", Self::ask_rpm),
            ("pacman", "/var/lib/pacman/local", Self::ask_pacman),
        ];
        let mut asked = false;
        for (tool, database, ask) in managers {
            let has_database = database.is_empty() || paths::exists(&self.system_file(database));
            let Some(program) = self.tool(tool).filter(|_| has_database && !left.is_empty()) else { continue };
            asked = true;
            match ask(self, &program, &left) {
                Ok(found) => {
                    let known: HashSet<&String> = found.iter().flat_map(|o| &o.files).collect();
                    left.retain(|f| !known.contains(&(*f).to_owned()));
                    owned.extend(found);
                }
                Err(error) => problems.push(failed(tool, error)),
            }
        }
        if !asked && !files.is_empty() {
            problems.push(
                "Ballast knows dpkg, rpm, pacman, Flatpak and Snap. What another package manager installed isn't here."
                    .into(),
            );
        }
        for one in &mut owned {
            if one.files.iter().any(|f| sessions.contains(f)) || is_needed(&one.package.package) {
                one.package.refusal = Some(NEEDED.into());
            }
        }
        owned
    }

    fn session_files(&self) -> Vec<String> {
        let folders = SESSIONS.map(|f| self.system_file(f));
        let mut files: Vec<String> =
            folders.iter().flat_map(|f| paths::names_in(f).into_iter().map(|n| join(f, &n))).collect();
        // Debian's note of which log-in screen it starts.
        let manager = std::fs::read_to_string(self.system_file("/etc/X11/default-display-manager"));
        files.extend(manager.ok().map(|m| self.system_file(m.trim())).filter(|m| paths::exists(m)));
        files
    }

    fn architecture(&self) -> String {
        let answer = self.tool("dpkg").and_then(|dpkg| self.ask(&dpkg, &["--print-architecture"]).ok());
        answer.map(|o| o.text().trim().to_owned()).unwrap_or_default()
    }

    fn ask_dpkg(&self, tool: &str, files: &[&str]) -> std::result::Result<Vec<Owned>, CommandError> {
        // It fails when one file is nobody's, and still answers the rest.
        let owners = parse_dpkg_owners(&self.ask(tool, &[&["-S"], files].concat())?.text());
        let mut names: Vec<&str> = owners.iter().map(|(package, _)| package.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let architecture = self.architecture();
        let native = format!(":{architecture}");
        let packages = self.dpkg(tool, &names, &architecture)?;
        let owned = packages.into_iter().map(|p| {
            let is_its = |package: &str| package.strip_suffix(&native).unwrap_or(package) == p.name;
            let files = owners.iter().filter(|(package, _)| is_its(package)).map(|(_, file)| file.clone()).collect();
            let mut package = Program::new(Source::Dpkg, &p.name);
            package.version = p.version;
            package.bytes = p.bytes;
            package.installed = p.installed;
            package.refusal = p.is_needed.then(|| NEEDED.into());
            Owned { package, files }
        });
        Ok(owned.collect())
    }

    fn dpkg(&self, tool: &str, names: &[&str], native: &str) -> std::result::Result<Vec<Dpkg>, CommandError> {
        let format = format!("-f={DPKG_FIELDS}");
        Ok(parse_dpkg(&self.ask(tool, &[&["-W", &format], names].concat())?.text(), native))
    }

    fn ask_rpm(&self, tool: &str, files: &[&str]) -> std::result::Result<Vec<Owned>, CommandError> {
        let output = self.ask(tool, &[&["-qf", "--qf", RPM_FIELDS, "--"], files].concat())?;
        let is_image = paths::exists(&self.system_file("/run/ostree-booted"));
        let protected = self.dnf_protected();
        let owned = parse_rpm(&output.text()).into_iter().map(|(mut package, all)| {
            if is_image {
                package.refusal = Some(
                    "It's part of the system's image, which changes as a whole. `rpm-ostree` can take it out.".into(),
                );
            } else if protected.contains(&package.package) {
                package.refusal = Some(NEEDED.into());
            }
            let files = files.iter().filter(|f| all.iter().any(|a| self.system_file(a) == **f));
            Owned { package, files: files.map(|f| (*f).to_owned()).collect() }
        });
        Ok(owned.collect())
    }

    /// What dnf refuses to remove. rpm itself doesn't know.
    fn dnf_protected(&self) -> HashSet<String> {
        let folder = self.system_file("/etc/dnf/protected.d");
        let files = paths::names_in(&folder).into_iter().filter(|n| n.ends_with(".conf"));
        let texts = files.filter_map(|n| std::fs::read_to_string(join(&folder, &n)).ok());
        texts.flat_map(|t| t.lines().map(|l| l.trim().to_owned()).collect::<Vec<_>>()).collect()
    }

    fn ask_pacman(&self, tool: &str, files: &[&str]) -> std::result::Result<Vec<Owned>, CommandError> {
        let owners = parse_pacman_owners(&self.ask(tool, &[&["-Qo", "--"], files].concat())?.text());
        let mut owned: Vec<Owned> = Vec::new();
        for (file, name, version) in owners {
            if let Some(known) = owned.iter_mut().find(|o| o.package.package == name) {
                known.files.push(file);
                continue;
            }
            let record = self.system_file(&format!("/var/lib/pacman/local/{name}-{version}/desc"));
            let mut package = Program::new(Source::Pacman, &name);
            (package.bytes, package.installed) =
                std::fs::read_to_string(record).map_or((None, None), |text| parse_pacman(&text));
            package.version = version;
            owned.push(Owned { package, files: vec![file] });
        }
        Ok(owned)
    }

    pub(super) fn preview_native(&self, program: &Program, listing: &Listing) -> Result<Preview> {
        let name = &program.package;
        let missing = |tool: &str| Error::other(format!("{tool} isn't where the system keeps it."));
        if !is_name(&program.target) {
            return Err(Error::other(format!("{name} isn't a name Ballast can pass on safely.")));
        }
        if !self.is_installed_native(program) {
            return Err(Error::other(format!("{name} isn't installed any more, or not in this version.")));
        }
        let (removes, line, by_hand) = match program.source {
            Source::Dpkg => {
                let apt = self.tool("apt-get").ok_or_else(|| missing("apt-get"))?;
                let dpkg = self.tool("dpkg").ok_or_else(|| missing("dpkg"))?;
                let output = self.ask(&apt, &["-s", "--no-purge", "--no-auto-remove", "remove", &program.target]);
                let output = output.map_err(|e| Error::other(e.to_string()))?;
                if !output.succeeded() {
                    return Err(Error::other(format!("apt can't remove {name}: {}", output.tail())));
                }
                let removes = parse_apt(&output.text()).map_err(|other| {
                    Error::other(format!(
                        "Without {name}, apt would install {other} in its place. That's for you to do by hand: sudo apt-get remove {name}"
                    ))
                })?;
                // apt would work out anew what goes, after the password was
                // typed. dpkg takes these, and refuses what others need.
                let line = [vec![dpkg, "--remove".into()], removes.clone()].concat();
                let by_hand = format!("sudo dpkg --remove {}", removes.join(" "));
                (removes, line, by_hand)
            }
            Source::Rpm => {
                let rpm = self.tool("rpm").ok_or_else(|| missing("rpm"))?;
                self.dry_run(&rpm, &["-e", "--test", "--", &program.target], program, listing)?;
                let line = [&rpm, "-e", "--", &program.target].map(str::to_owned);
                (vec![name.clone()], line.to_vec(), format!("sudo rpm -e {}", program.target))
            }
            _ => {
                let pacman = self.tool("pacman").ok_or_else(|| missing("pacman"))?;
                let held = self.tool("pacman-conf").and_then(|conf| self.ask(&conf, &["HoldPkg"]).ok());
                if held.is_some_and(|h| h.text().lines().any(|l| l.trim() == name)) {
                    return Err(Error::other(NEEDED));
                }
                let arguments = ["-Rp", "--print-format", "%n", "--", name];
                let removes = self.dry_run(&pacman, &arguments, program, listing)?;
                let line = [&pacman, "-R", "--noconfirm", "--", name].map(str::to_owned);
                let removes = removes.lines().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
                (removes, line.to_vec(), format!("sudo pacman -R {name}"))
            }
        };
        if !removes.contains(name) || !removes.iter().all(|r| is_name(r)) {
            return Err(Error::other(format!("It isn't clear what removing {name} would do, so Ballast leaves it.")));
        }
        self.check_rest(program, &removes)?;
        if program.source == Source::Dpkg {
            // As root it would note even this in its log.
            let names = removes.iter().map(String::as_str);
            let arguments: Vec<&str> = ["--log=/dev/null", "--simulate", "--remove"].into_iter().chain(names).collect();
            self.dry_run(&line[0], &arguments, program, listing)?;
        }
        let also: Vec<Also> = removes
            .iter()
            .filter(|r| *r != name)
            .map(|r| Also { package: r.clone(), app: listing.app_in(r).map(str::to_owned) })
            .collect();
        let mut notes = vec![
            "Its settings and files in your home folder stay: a package doesn't say which are its own.".to_owned(),
            "What only it needed stays too, until you have the package manager remove what's unneeded.".to_owned(),
        ];
        if !also.is_empty() {
            notes.insert(0, "The others need it, so they go with it.".into());
        }
        let confirmation = std::iter::once(name).chain(also.iter().map(|a| &a.package));
        Ok(Preview {
            confirmation: confirmation.map(String::as_str).collect::<Vec<_>>().join(" "),
            program: program.clone(),
            removes: vec![name.clone()],
            also,
            notes,
            command: self.as_root(line),
            by_hand,
        })
    }

    /// Runs a tool that only checks. Fails with who needs the package.
    fn dry_run(&self, tool: &str, arguments: &[&str], program: &Program, listing: &Listing) -> Result<String> {
        let output = self.ask(tool, arguments).map_err(|e| Error::other(e.to_string()))?;
        if output.succeeded() {
            return Ok(output.text());
        }
        let needed = needed_by(&format!("{}\n{}", output.errors(), output.text()));
        let name = &program.package;
        if needed.is_empty() {
            return Err(Error::other(format!("{} can't remove {name}: {}", paths::name(tool), output.tail())));
        }
        let names: Vec<&str> = needed.iter().map(|n| listing.app_in(n).unwrap_or(n)).collect();
        Err(Error::other(format!("{} needs {name}. Remove that first.", crate::text::list(&names))))
    }

    /// Nothing among `removes` may be needed, or open.
    fn check_rest(&self, program: &Program, removes: &[String]) -> Result<()> {
        let names: Vec<&str> = removes.iter().map(String::as_str).collect();
        let mut needed: Vec<String> = removes.iter().filter(|r| is_needed(r)).cloned().collect();
        let sessions = self.session_files();
        let ask = |tool: &str, arguments: &[&str]| {
            let path = self.tool(tool).ok_or_else(|| Error::other(format!("{tool} is missing.")))?;
            let output = self.ask(&path, arguments).map_err(|e| Error::other(e.to_string()))?;
            // Without its files nobody knows whether it's open.
            let unknown = || Error::other(format!("{tool} doesn't say which files would go: {}", output.tail()));
            if output.succeeded() { Ok(output.text()) } else { Err(unknown()) }
        };
        let files = match program.source {
            Source::Dpkg => {
                let tool = self.tool("dpkg-query").ok_or_else(|| Error::other("dpkg-query is missing."))?;
                let native = self.architecture();
                let known = self.dpkg(&tool, &names, &native).map_err(|e| Error::other(e.to_string()))?;
                if known.len() < names.len() {
                    return Err(Error::other("dpkg doesn't know everything that would go, so Ballast leaves it."));
                }
                if let Some(Dpkg { name, .. }) = known.iter().find(|p| p.is_held) {
                    return Err(Error::other(format!(
                        "apt was told to leave {name} as it is. `sudo apt-mark unhold {name}` takes that back."
                    )));
                }
                needed.extend(known.into_iter().filter(|p| p.is_needed).map(|p| p.name));
                ask("dpkg-query", &[&["-L"], names.as_slice()].concat())?
            }
            Source::Rpm => ask("rpm", &["-ql", "--", &program.target])?,
            _ => ask("pacman", &[&["-Qlq", "--"], names.as_slice()].concat())?,
        };
        // dpkg puts an empty line between packages, and a program whose path
        // can't be read has an empty one.
        let files: HashSet<String> =
            files.lines().filter(|f| f.starts_with('/')).map(|f| self.system_file(f)).collect();
        if sessions.iter().any(|s| files.contains(s)) {
            needed.push(program.package.clone());
        }
        needed.sort();
        needed.dedup();
        if needed.contains(&program.package) {
            return Err(Error::other(NEEDED));
        }
        if !needed.is_empty() {
            return Err(Error::other(format!(
                "{} would go with it, and the system or your desktop needs that.",
                crate::text::list(&needed)
            )));
        }
        // By the very file that runs, whatever it calls itself.
        if let Some(open) = (self.open)().iter().find(|o| files.contains(&o.path)) {
            return Err(Error::other(format!("{} is open. Quit it first.", open.name)));
        }
        Ok(())
    }

    pub(super) fn is_installed_native(&self, program: &Program) -> bool {
        let target = program.target.as_str();
        // What can't be asked is taken to be there.
        let ask = |tool: &str, arguments: &[&str]| self.tool(tool).and_then(|t| self.ask(&t, arguments).ok());
        match program.source {
            Source::Dpkg => ask("dpkg-query", &["-W", "-f=${db:Status-Status}", target])
                .is_none_or(|o| o.succeeded() && o.text() == "installed"),
            Source::Rpm => ask("rpm", &["-q", "--", target]).is_none_or(|o| o.succeeded()),
            _ => ask("pacman", &["-Qq", "--", target]).is_none_or(|o| o.succeeded()),
        }
    }
}
