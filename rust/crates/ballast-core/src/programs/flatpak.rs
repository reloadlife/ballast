//! Flatpak: one list, its own preview, and data in a folder named after the
//! app.

use super::desktop::Entry;
use super::*;

/// "org.gimp.GIMP": what Flatpak takes for an app's name, and so a folder
/// name that can't lead anywhere else.
pub(crate) fn is_id(id: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty()
            && !part.starts_with(|c: char| c.is_ascii_digit())
            && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    id.len() <= 255 && id.split('.').count() >= 3 && id.split('.').all(is_part)
}

/// Whether `id` is installed for this account or the computer.
pub(super) fn is_installed(id: &str, home: &str, root: &str) -> bool {
    let own = join(home, ".local/share");
    let own = std::env::var("XDG_DATA_HOME").ok().filter(|d| d.starts_with('/')).map(|d| [d, own.clone()]);
    let own = own.map_or_else(|| vec![join(home, ".local/share")], Vec::from);
    let mut folders: Vec<String> = own.iter().map(|d| join(d, "flatpak")).collect();
    folders.push(format!("{root}/var/lib/flatpak"));
    folders.extend(["FLATPAK_USER_DIR", "FLATPAK_SYSTEM_DIR"].iter().filter_map(|v| std::env::var(v).ok()));
    // An administrator can put more of them elsewhere: "Path=/mnt/flatpak",
    // also with spaces around the "=".
    let more = format!("{root}/etc/flatpak/installations.d");
    for file in paths::names_in(&more) {
        let text = std::fs::read_to_string(join(&more, &file)).unwrap_or_default();
        let settings = text.lines().filter_map(|l| l.split_once('='));
        folders.extend(settings.filter(|(key, _)| key.trim() == "Path").map(|(_, folder)| folder.trim().to_owned()));
    }
    folders.iter().any(|f| std::fs::symlink_metadata(join(&join(f, "app"), id)).is_ok())
}

/// One line of `flatpak list`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub id: String,
    pub version: String,
    pub bytes: Option<i64>,
    /// "user", "system", or "system (name)".
    pub installation: String,
    /// "org.gimp.GIMP/x86_64/stable"
    pub reference: String,
}

pub(super) fn parse_list(text: &str) -> Vec<Row> {
    let one = |line: &str| {
        let fields: Vec<&str> = line.split('\t').map(str::trim).collect();
        let [id, version, size, installation, reference] = fields[..] else { return None };
        let is_ref = reference.strip_prefix(id).is_some_and(|rest| rest.split('/').count() == 3);
        (is_id(id) && is_ref).then(|| Row {
            id: id.to_owned(),
            version: version.to_owned(),
            // A space that doesn't break stands before the unit.
            bytes: crate::homebrew::parse_size(&size.replace(['\u{A0}', '?'], " ")),
            installation: installation.to_owned(),
            reference: reference.to_owned(),
        })
    };
    text.lines().filter_map(one).collect()
}

/// The numbered lines of what `flatpak uninstall` asks about: what goes.
/// None when any of them does something else.
pub(super) fn parse_preview(text: &str) -> Option<Vec<String>> {
    let mut removes = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(number) = words.first().and_then(|w| w.strip_suffix('.')) else { continue };
        if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let at = words.iter().skip(1).position(|w| w.contains('.'))? + 1;
        // Its branch, then "r" for "remove".
        if words.get(at + 2) != Some(&"r") {
            return None;
        }
        removes.push(words[at].to_owned());
    }
    Some(removes)
}

fn option(installation: &str) -> Option<String> {
    match installation {
        "user" => Some("--user".into()),
        "system" => Some("--system".into()),
        other => {
            let name = other.strip_prefix("system (")?.strip_suffix(')')?;
            let is_plain = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            is_plain.then(|| format!("--installation={name}"))
        }
    }
}

impl Programs {
    fn flatpak(&self) -> Option<String> {
        environment::locate("flatpak", &self.path)
    }

    /// The folder of an installation. Only an administrator's own ones don't
    /// have a known place.
    fn installation(&self, name: &str) -> Option<String> {
        let moved = |variable: &str| std::env::var(variable).ok().filter(|d| d.starts_with('/'));
        match name {
            "user" => Some(moved("FLATPAK_USER_DIR").unwrap_or_else(|| join(&self.data_home(), "flatpak"))),
            "system" => Some(moved("FLATPAK_SYSTEM_DIR").unwrap_or_else(|| self.system_file("/var/lib/flatpak"))),
            _ => None,
        }
    }

    pub(super) fn add_flatpaks(&self, apps: &mut Vec<(Program, Vec<Entry>)>, problems: &mut Vec<String>) {
        let Some(tool) = self.flatpak() else { return };
        let columns = "--columns=application,version,size,installation,ref";
        let output = match self.ask(&tool, &["list", "--app", columns]) {
            Ok(output) if output.succeeded() => output,
            Ok(output) => return problems.push(failed("Flatpak", output.tail())),
            Err(error) => return problems.push(failed("Flatpak", error)),
        };
        for row in parse_list(&output.text()) {
            let mut program = Program::new(Source::Flatpak, &row.id);
            program.version = row.version;
            program.bytes = row.bytes;
            program.target = format!("app/{}", row.reference);
            program.data = data_folder(&row.id, &self.home, System::Linux).filter(|d| paths::exists(d));
            let Some(folder) = self.installation(&row.installation) else { continue };
            program.installation = row.installation;
            let deployed = join(&folder, &program.target);
            // The link to the version in use, made with it.
            program.installed = std::fs::symlink_metadata(join(&deployed, "active"))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|t| t.as_secs() as i64);
            let file = format!("active/export/share/applications/{}.desktop", row.id);
            let entry = std::fs::read_to_string(join(&deployed, &file)).ok();
            let entry = entry.and_then(|text| super::desktop::parse(&join(&deployed, &file), &text));
            // One without a window has none; it's still an app.
            let mut entry = entry.unwrap_or_else(|| Entry {
                id: row.id.clone(),
                path: String::new(),
                name: row.id.clone(),
                program: String::new(),
                in_terminal: true,
                snap: None,
            });
            // Gone as soon as it's uninstalled, whichever version it is.
            entry.path = deployed;
            apps.push((program, vec![entry]));
        }
    }

    pub(super) fn preview_flatpak(&self, program: &Program) -> Result<Preview> {
        let tool = self.flatpak().ok_or_else(|| Error::other("Flatpak isn't installed any more."))?;
        let which = option(&program.installation)
            .ok_or_else(|| Error::other("It isn't clear which Flatpak installation it's in."))?;
        if (self.open)().iter().any(|o| o.id == program.package) {
            return Err(Error::other(format!("{} is open. Quit it first.", program.name)));
        }
        // With no terminal it shows what would go and answers no by itself:
        // `flatpak_yes_no_prompt` in every version since 1.12. `ask` always
        // gives it a closed stdin and pipes, whatever Ballast itself has.
        let output = self
            .ask(&tool, &["uninstall", &which, "--app", &program.target])
            .map_err(|e| Error::other(e.to_string()))?;
        if !self.is_installed(program) {
            return Err(Error::other("Flatpak removed it instead of only showing what would go."));
        }
        let removes = parse_preview(&output.text()).filter(|r| r.contains(&program.package));
        let removes = removes.ok_or_else(|| {
            Error::other(format!("Flatpak doesn't say what would go, so Ballast leaves it. {}", output.errors().trim()))
        })?;
        // Its translations and such are named after it. Anything else isn't its own.
        let own = format!("{}.", program.package);
        let (removes, also): (Vec<String>, Vec<String>) =
            removes.into_iter().partition(|r| *r == program.package || r.starts_with(&own));
        let mut notes = vec!["What it runs on stays: `flatpak uninstall --unused` removes what nothing needs.".into()];
        if let Some(data) = &program.data {
            notes.push(format!("Its data stays in {}, and can go to the Trash after.", paths::abbreviated(data)));
        }
        let confirmation = std::iter::once(&program.package).chain(&also);
        let line = [&tool, "uninstall", &which, "--app", "--assumeyes", &program.target].map(str::to_owned);
        Ok(Preview {
            confirmation: confirmation.map(String::as_str).collect::<Vec<_>>().join(" "),
            program: program.clone(),
            removes,
            also: also.into_iter().map(|package| Also { package, app: None }).collect(),
            notes,
            // Flatpak has the system ask by itself.
            command: Some(line.to_vec()),
            by_hand: format!("flatpak uninstall {which} {}", program.package),
        })
    }
}
