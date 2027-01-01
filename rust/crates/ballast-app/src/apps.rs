//! Installed apps: which are on show, and what uninstalling one says first.

use ballast_core::apps::Inventory;
use ballast_core::cleaner::PlanItem;
use ballast_core::preferences::Preferences;
use ballast_core::programs::{Listing, Preview, Program, Programs, Removed, Source};
use ballast_core::reader::Reader;
use ballast_core::safety::Rules;
use ballast_core::text::plain;
use ballast_core::{Error, Result, dates, format, platform};

use super::text::plural;

pub const READING: &str = "Reading what's installed…";
/// After whoever was asked for the administrator's password said no.
pub const NOT_GIVEN: &str = "Nothing was changed: the administrator's password wasn't given.";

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
fn without_record(programs: &[Program]) -> usize {
    programs.iter().filter(|p| !p.last_opened.as_ref().is_some_and(|o| o.is_complete)).count()
}

/// What the two ways to show them are called.
pub fn choices(listing: Option<&Listing>, months: i64) -> [(Show, String); 2] {
    let all = listing.map_or(0, |listing| listing.programs.len());
    [(Show::Unused, format!("Not Opened for {}", span(months))), (Show::All, format!("All {all}"))]
}

fn span(months: i64) -> String {
    plural(months.max(0) as usize, "month")
}

/// Who says when apps were open.
pub fn record(listing: Option<&Listing>) -> String {
    let programs = listing.map_or(&[][..], |listing| &listing.programs);
    match programs.iter().find_map(|p| p.last_opened.as_ref()) {
        Some(opened) => format!("When apps were open is from {}.", opened.from),
        None => "Ballast only goes by the system's own record of apps being opened.".into(),
    }
}

/// What isn't on show, and why.
pub fn notes(listing: &Listing, show: Show) -> Vec<String> {
    let mut lines: Vec<String> = listing.problems.iter().map(|p| plain(p)).collect();
    let hidden = without_record(&listing.programs);
    if show == Show::Unused && hidden > 0 {
        let apps = plural(hidden, "more app");
        lines.push(format!("{apps}: nothing records well enough when they were opened. All lists them."));
    }
    lines
}

/// In place of the list when nothing is on show.
pub fn nothing(listing: Option<&Listing>, show: Show, query: &str, months: i64) -> String {
    match listing {
        None => READING.into(),
        Some(_) if !query.trim().is_empty() => "No app matches.".into(),
        Some(_) if show == Show::Unused => format!("No app here is known to be unopened for {}.", span(months)),
        Some(_) => "There are no apps Ballast could uninstall.".into(),
    }
}

/// The apps that go with it, being in the same package.
pub fn others(program: &Program) -> Option<String> {
    (!program.others.is_empty()).then(|| format!("with {}", plain(&program.others.join(", "))))
}

/// Why it can't be uninstalled now.
pub fn blocked(program: &Program) -> Option<String> {
    match (&program.refusal, program.is_open) {
        (Some(refusal), _) => Some(plain(refusal)),
        (None, true) => Some(format!("{} is open. Quit it first.", plain(&program.name))),
        (None, false) => None,
    }
}

pub fn asking(program: &Program) -> String {
    format!("Asking what goes with {}", plain(&program.name))
}

pub fn uninstalling(program: &Program) -> String {
    format!("Uninstalling {}", plain(&program.name))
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
    lines.push("Once it has begun it can't be stopped.".into());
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
    fn an_app_that_cannot_go_says_why() {
        let mut app = Program::example("GIMP", "gimp");
        assert_eq!((blocked(&app), others(&app)), (None, None));
        (app.is_open, app.others) = (true, vec!["Help".into(), "Tips".into()]);
        assert_eq!(blocked(&app).unwrap(), "GIMP is open. Quit it first.");
        assert_eq!(others(&app).unwrap(), "with Help, Tips");
        app.refusal = Some("The system needs it.".into());
        assert_eq!(blocked(&app).unwrap(), "The system needs it.");
    }

    #[test]
    fn what_is_not_on_show_is_explained() {
        let listing = Listing { programs: vec![Program::example("A", "a")], problems: vec!["rpm failed.".into()] };
        assert_eq!(notes(&listing, Show::All), ["rpm failed."]);
        assert!(notes(&listing, Show::Unused)[1].starts_with("1 more app: nothing records"));
        assert_eq!(nothing(None, Show::All, "", 6), READING);
        assert_eq!(nothing(Some(&listing), Show::Unused, "x", 6), "No app matches.");
        assert!(nothing(Some(&listing), Show::Unused, " ", 1).ends_with("unopened for 1 month."));
        let titles = choices(Some(&listing), 6).map(|(_, title)| title);
        assert_eq!(titles, ["Not Opened for 6 months", "All 1"]);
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
