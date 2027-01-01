//! What Health says of the system's own checks and of known vulnerabilities,
//! and what's asked before anything about them is sent.

use ballast_core::health::{Check, Report, State};
use ballast_core::vulnerabilities::{self, Inventory, Match};
use ballast_core::{dates, paths};

use super::text::plural;

pub const TITLE: &str = "Health";
pub const NOTE: &str = "Read-only. Ballast doesn't repair disks or change security settings.";
pub const DRIVES: &str = "Drives";
pub const DRIVES_NOTE: &str = "SMART can't predict every failure. Keep a current backup.";
pub const SECURITY: &str = "Security";
pub const SECURITY_NOTE: &str = "What the system says about its encryption, its firewall and its updates.";
pub const NO_READINGS: &str = "The system reported nothing about this.";
pub const PACKAGES: &str = "Vulnerabilities in packages";
pub const PACKAGES_NOTE: &str = "Packages from Homebrew, npm, PyPI, Cargo, Go and RubyGems, and what lockfiles in the usual project folders ask for. Nothing is sent until you say so.";
/// What Home says is checked.
pub const ON_HOME: &str = "Drive health, encryption, firewall, updates and package vulnerabilities";
pub const ASKING: &str = "Asking osv.dev";

/// An hour old is fresh enough: nothing here changes by the minute.
const FRESH: i64 = 3600;

pub fn is_old(report: Option<&Report>, now: i64) -> bool {
    // A clock that was set back makes one from the future.
    report.is_none_or(|report| !(0..FRESH).contains(&(now - report.date)))
}

/// How the checks went, in one line.
#[derive(Debug, PartialEq, Eq)]
pub struct Summary {
    pub state: State,
    pub title: String,
    /// "6 checked · 1 unavailable"; empty when there's nothing to count.
    pub counts: String,
}

fn count(report: &Report, state: State) -> usize {
    all(report).filter(|check| check.state == state).count()
}

fn all(report: &Report) -> impl Iterator<Item = &Check> {
    report.storage.iter().chain(&report.security)
}

fn need_attention(count: usize) -> &'static str {
    if count == 1 { "needs attention" } else { "need attention" }
}

/// None is while the first check runs.
pub fn summary(report: Option<&Report>) -> Summary {
    let Some(report) = report else {
        return Summary { state: State::Information, title: "Checking this computer…".into(), counts: String::new() };
    };
    let [attention, passed, unavailable] =
        [State::Attention, State::Passed, State::Unavailable].map(|state| count(report, state));
    let checked = all(report).count() - unavailable;
    let (state, title) = match () {
        () if attention > 0 => {
            (State::Attention, format!("{} {}", plural(attention, "check"), need_attention(attention)))
        }
        () if checked == 0 => (State::Unavailable, "Nothing could be checked".into()),
        () if unavailable > 0 => (State::Passed, format!("No issues in {checked} checked")),
        () if passed > 1 => (State::Passed, format!("All {passed} checks passed")),
        () => (State::Passed, "Nothing needs attention".into()),
    };
    let parts = [
        (checked > 0).then(|| format!("{checked} checked")),
        (unavailable > 0).then(|| format!("{unavailable} unavailable")),
    ];
    Summary { state, title, counts: parts.into_iter().flatten().collect::<Vec<_>>().join(" · ") }
}

/// What Home says, as the way to Health.
pub fn on_home(report: Option<&Report>) -> String {
    let Some(report) = report else { return summary(None).title };
    let [passed, attention] = [State::Passed, State::Attention].map(|state| count(report, state));
    if passed == 0 {
        return summary(Some(report)).title;
    }
    let passed = format!("{} passed", plural(passed, "check"));
    match attention {
        0 => passed,
        attention => format!("{passed}, {attention} {}", need_attention(attention)),
    }
}

/// Under the summary: what Ballast does here, and how old this is.
pub fn note(report: Option<&Report>, is_checking: bool) -> String {
    match report {
        Some(_) if is_checking => format!("{NOTE} Checking again…"),
        Some(report) => format!("{NOTE} Checked {}.", dates::ago(report.date)),
        None => NOTE.into(),
    }
}

/// Its shape says it, and not only its colour.
pub fn icon(state: State) -> &'static str {
    match state {
        State::Passed => "circle-check",
        State::Attention => "triangle-alert",
        State::Unavailable => "minus",
        State::Information => "info",
    }
}

// MARK: Packages

/// What a check would ask about. Nothing installed isn't a failure.
pub fn installed(more: &[String]) -> Inventory {
    Inventory::read(paths::home(), more).unwrap_or_default()
}

/// What's known about the packages: `installed` is None while it's read.
pub fn packages(installed: Option<&Inventory>, found: Option<&vulnerabilities::Report>) -> String {
    if let Some(found) = found {
        let asked = dates::ago(found.date);
        return if found.matches.is_empty() {
            format!("Nothing known in {}, asked {asked}.", plural(found.checked, "package"))
        } else {
            format!("{} known, asked {asked}. Each page names the version that fixes it.", found.matches.len())
        };
    }
    match installed.map(|installed| installed.packages.len()) {
        None => "Reading what's installed…".into(),
        Some(0) => "No packages found that a public database could know.".into(),
        Some(count) => format!("{} found. Not checked yet: that needs the internet.", plural(count, "package")),
    }
}

/// "npm 120 · PyPI 44 · 3 left out"; empty when there are none.
pub fn kinds(installed: &Inventory) -> String {
    let kinds = installed.counts().into_iter().map(|(ecosystem, count)| format!("{} {count}", ecosystem.name()));
    // Private ones, and those from a folder or a repository.
    let left_out = (installed.excluded > 0).then(|| format!("{} left out", installed.excluded));
    kinds.chain(left_out).collect::<Vec<_>>().join(" · ")
}

/// Names and versions leave the computer, so it's asked each time: the
/// question, what to know before answering, and what yes is called.
pub fn question(installed: &Inventory) -> (String, Vec<String>, String) {
    let count = plural(installed.packages.len(), "package");
    let texts = vec![
        format!(
            "This sends the names and versions of {count} to osv.dev, a public database of vulnerabilities run by Google. It also sees your IP address."
        ),
        "Private packages, folder names and anything else stay here. Ballast asks you every time.".into(),
    ];
    ("Ask osv.dev about your packages?".into(), texts, "Send and Check".into())
}

/// The advisory's own page. Its name came from the internet: None for one
/// that isn't just a name.
pub fn page(found: &Match) -> Option<String> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || "-_.:".contains(c);
    (!found.advisory.is_empty() && found.advisory.chars().all(is_name)).then(|| found.url())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ballast_core::vulnerabilities::{Ecosystem, Package};

    fn report(states: &[State]) -> Report {
        let check = |(i, state): (usize, &State)| Check::new(&i.to_string(), "A check", *state, "", "");
        let mut storage: Vec<Check> = states.iter().enumerate().map(check).collect();
        let security = storage.split_off(storage.len() / 2);
        Report { storage, security, date: 0 }
    }

    fn package(name: &str) -> Package {
        Package { ecosystem: Ecosystem::Npm, name: name.into(), version: "1.0".into(), source: "Global npm".into() }
    }

    #[test]
    fn the_summary_says_the_worst_of_it_and_never_more_than_was_read() {
        use State::{Attention, Information, Passed, Unavailable};
        let title = |states: &[State]| summary(Some(&report(states))).title;
        assert_eq!(title(&[Passed, Attention, Unavailable]), "1 check needs attention");
        assert_eq!(title(&[Attention, Attention]), "2 checks need attention");
        assert_eq!(title(&[Passed, Information, Unavailable]), "No issues in 2 checked");
        assert_eq!(title(&[Passed, Passed, Information]), "All 2 checks passed");
        assert_eq!(title(&[Passed]), "Nothing needs attention");
        assert_eq!(summary(Some(&report(&[Unavailable, Unavailable]))).state, Unavailable);
        assert_eq!(summary(None).state, Information);
        let counts = summary(Some(&report(&[Passed, Attention, Unavailable]))).counts;
        assert_eq!(counts, "2 checked · 1 unavailable");
        assert_eq!(on_home(Some(&report(&[Passed, Attention, Attention]))), "1 check passed, 2 need attention");
        assert_eq!(on_home(Some(&report(&[Passed, Passed]))), "2 checks passed");
        assert_eq!(
            on_home(Some(&report(&[Information, Attention]))),
            "1 check needs attention",
            "not that none passed"
        );
    }

    #[test]
    fn checks_are_old_after_an_hour() {
        let report = report(&[State::Passed]);
        assert!(!is_old(Some(&report), 3599) && is_old(Some(&report), 3600));
        assert!(is_old(Some(&report), -5), "the clock was set back");
        assert!(is_old(None, 0));
    }

    #[test]
    fn packages_are_counted_and_none_is_an_answer() {
        assert_eq!(packages(None, None), "Reading what's installed…");
        assert!(packages(Some(&Inventory::default()), None).starts_with("No packages"));
        let installed = Inventory { packages: vec![package("a"), package("b")], excluded: 3 };
        assert!(packages(Some(&installed), None).starts_with("2 packages found"));
        assert_eq!(kinds(&installed), "npm 2 · 3 left out");
        assert!(question(&installed).1[0].contains("names and versions of 2 packages to osv.dev"));
        let none = vulnerabilities::Report { checked: 2, excluded: 3, matches: Vec::new(), date: 0 };
        assert!(packages(Some(&installed), Some(&none)).starts_with("Nothing known in 2 packages"));
    }

    #[test]
    fn only_a_name_becomes_an_address() {
        let found = |advisory: &str| Match { package: package("a"), advisory: advisory.into() };
        assert_eq!(page(&found("GHSA-1-2")).unwrap(), "https://osv.dev/vulnerability/GHSA-1-2");
        for strange in ["", "../x", "a b", "a?b", "a\"&calc"] {
            assert!(page(&found(strange)).is_none(), "{strange}");
        }
    }
}
