//! Installed apps: which are on show, and what uninstalling one says first.

use ballast_core::apps::Inventory;
use ballast_core::cleaner::PlanItem;
use ballast_core::preferences::Preferences;
use ballast_core::programs::{Listing, Preview, Program, Programs, Removed, Source};
use ballast_core::reader::Reader;
use ballast_core::safety::Rules;
use ballast_core::text::plain;
use ballast_core::{Error, Result, dates, format, platform};

pub fn list() -> Listing {
    Programs::current().list(Reader::startup().ok().as_ref())
}

fn rules() -> Result<Rules<'static>> {
    Ok(Rules::current(Inventory::current(), &Preferences::load()?))
}

/// What uninstalling it would do. Can take seconds.
pub fn preview(program: &Program, listing: &Listing) -> Result<Preview> {
    platform::check_account()?;
    Programs::current()
        .preview(program, listing, &rules()?)
        .map_err(|e| Error::Other(plain(&format!("{} stays: {e}", program.name))))
}

/// Uninstalls it, and finds the data it leaves behind, for the Trash. None
/// when the administrator's password wasn't given: nothing changed then.
pub fn uninstall(preview: &Preview, listing: &Listing) -> Result<Option<(Removed, Option<PlanItem>)>> {
    let (programs, rules) = (Programs::current(), rules()?);
    let removed = match programs.uninstall(preview, listing, &rules) {
        Err(Error::Cancelled) => return Ok(None),
        removed => removed.map_err(|error| Error::Other(plain(&error.to_string())))?,
    };
    let left = if removed.is_gone { programs.leftovers(&preview.program, &rules) } else { None };
    Ok(Some((removed, left)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    /// Known not to have been opened for as long as Settings says.
    Unused,
    All,
}

/// Those on show, the biggest first, and the ones that don't say at the end.
pub fn shown(programs: &[Program], show: Show, query: &str, months: i64, now: i64) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let is_shown = |p: &Program| {
        (show == Show::All || p.is_unused(months, now))
            && [&p.name, &p.package].into_iter().chain(&p.others).any(|n| n.to_lowercase().contains(&query))
    };
    let mut shown: Vec<usize> = (0..programs.len()).filter(|i| is_shown(&programs[*i])).collect();
    shown.sort_by_key(|i| std::cmp::Reverse(programs[*i].bytes));
    shown
}

/// How many could be unused without anybody knowing.
pub fn without_record(programs: &[Program]) -> usize {
    programs.iter().filter(|p| !p.last_opened.as_ref().is_some_and(|o| o.is_complete)).count()
}

fn source(source: Source) -> &'static str {
    match source {
        Source::Dpkg => "Debian package",
        Source::Rpm => "RPM package",
        Source::Pacman => "pacman package",
        Source::Flatpak => "Flatpak",
        Source::Snap => "Snap",
        Source::Installer => "own installer",
        Source::Packaged => "Windows package",
    }
}

pub fn facts(program: &Program) -> String {
    let opened = match &program.last_opened {
        Some(opened) => format!("Last seen open {}", dates::ago(opened.at)),
        None => "No record of being opened".into(),
    };
    let mut facts = vec![opened, source(program.source).into()];
    facts.extend(
        (program.package != program.name && program.source != Source::Installer).then(|| program.package.clone()),
    );
    facts.extend((!program.version.is_empty()).then(|| program.version.clone()));
    plain(&facts.join(" · "))
}

/// Everything that goes, for the question.
pub fn goes(preview: &Preview) -> Vec<[String; 2]> {
    let program = &preview.program;
    let mut all: Vec<[String; 2]> = preview.removes.iter().map(|name| [plain(name), String::new()]).collect();
    if all.is_empty() {
        all.push([plain(&program.name), plain(&program.version)]);
    }
    all.extend(preview.also.iter().map(|also| {
        let app = also.app.as_ref().map_or(String::new(), |app| format!("{} · ", plain(app)));
        [plain(&also.package), format!("{app}needs it, so it goes too")]
    }));
    all.extend(program.others.iter().map(|app| [plain(app), "app in the same package".into()]));
    all
}

pub fn title(preview: &Preview) -> String {
    let size = preview.program.bytes.map_or(String::new(), |bytes| format!(" ({})", format::bytes(bytes)));
    format!("Uninstall {}{size}?", plain(&preview.program.name))
}

/// What to know before typing yes.
pub fn text(preview: &Preview) -> Vec<String> {
    let mut lines: Vec<String> = preview.notes.iter().map(|note| plain(note)).collect();
    lines.extend(preview.command.as_ref().map(|command| format!("Runs: {}", plain(&command.join(" ")))));
    lines.push("Once it has begun it can't be stopped: half an app removed is worse than either.".into());
    lines.push("It's removed for good, not to the Trash, and isn't in Ballast's History.".into());
    lines
}

/// For where nothing can ask for a password: what stands above the command.
pub fn by_hand(preview: &Preview) -> String {
    let also: Vec<String> = preview.also.iter().map(|also| plain(&also.package)).collect();
    let along =
        if also.is_empty() { String::new() } else { format!("These need it and go too: {}. ", also.join(", ")) };
    let name = plain(&preview.program.name);
    format!("{along}Nothing here can ask for an administrator's password. To uninstall {name}, run:")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(also: &[(&str, Option<&str>)]) -> Preview {
        let mut program = Program::example("GIMP", "gimp");
        program.bytes = Some(300_000_000);
        program.others = vec!["GIMP Help".into()];
        let also = also.iter().map(|(package, app)| ballast_core::programs::Also {
            package: (*package).into(),
            app: app.map(str::to_owned),
        });
        Preview {
            also: also.collect(),
            program,
            removes: vec!["gimp".into(), "gimp-data".into()],
            notes: vec!["Settings stay.".into()],
            command: Some(vec!["pkexec".into(), "apt-get".into()]),
            by_hand: "sudo apt remove gimp".into(),
            confirmation: "gimp".into(),
        }
    }

    #[test]
    fn everything_that_goes_is_listed_before_anyone_types_yes() {
        let preview = preview(&[("gimp-gmic", None), ("krita", Some("Krita"))]);
        let names: Vec<String> = goes(&preview).into_iter().map(|[name, _]| name).collect();
        assert_eq!(names, ["gimp", "gimp-data", "gimp-gmic", "krita", "GIMP Help"]);
        assert_eq!(goes(&preview)[3][1], "Krita · needs it, so it goes too");
        assert_eq!(title(&preview), "Uninstall GIMP (300 MB)?");
        assert!(by_hand(&preview).starts_with("These need it and go too: gimp-gmic, krita. "));
        assert_eq!(text(&preview)[..2], ["Settings stay.", "Runs: pkexec apt-get"]);
    }

    #[test]
    fn an_installer_that_says_nothing_still_names_the_app() {
        let mut preview = preview(&[]);
        (preview.removes, preview.program.others) = (Vec::new(), Vec::new());
        assert_eq!(goes(&preview), [["GIMP".to_owned(), String::new()]]);
    }

    #[test]
    fn only_a_record_that_would_know_makes_an_app_unused() {
        let now = 2_000_000_000;
        let app = |name: &str, bytes, opened: Option<(i64, bool)>| {
            let mut app = Program::example(name, name);
            app.bytes = bytes;
            app.last_opened = opened.map(|(at, is_complete)| Opened { at, from: "GNOME", is_complete });
            app
        };
        use ballast_core::programs::Opened;
        let old = now - 400 * 86_400;
        let apps = [
            app("Old", Some(5), Some((old, true))),
            app("Older", None, Some((old, false))),
            app("New", Some(9), Some((now, true))),
            app("Never", Some(7), None),
        ];
        assert_eq!(shown(&apps, Show::Unused, "", 6, now), [0]);
        assert_eq!(shown(&apps, Show::All, "", 6, now), [2, 3, 0, 1]);
        assert_eq!(shown(&apps, Show::All, " old", 6, now), [0, 1]);
        assert_eq!(without_record(&apps), 2);
    }
}
