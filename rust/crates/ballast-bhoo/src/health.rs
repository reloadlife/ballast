//! What the system says about its drives and its security, and known
//! vulnerabilities in installed packages.

use std::path::PathBuf;
use std::sync::Arc;

use ballast_app::health as words;
use ballast_app::text;
use ballast_core::health::{Check, Report};
use ballast_core::paths;
use ballast_core::vulnerabilities::{Inventory, Match, Package};
use bhoo::{Background, FileDialog, FileDialogKind, Frame, Rect, TextStyle};

use crate::files;
use crate::state::State;
use crate::ui::{self, Button, CONTROL, GAP, HEADING, LINE, Look, MEDIUM, SMALL, Scroller, Space, TEXT};

const PAGE: u64 = 8000;
const AGAIN: u64 = 8001;
const ONLINE: u64 = 8002;
const FOLDER: u64 = 8003;
const PACKAGES: u64 = 8004;

const SECTION: f32 = 24.;
/// Inside a surface, and between the parts of a row.
const INSET: f32 = 16.;
const MARK: f32 = 18.;
/// Where something was read.
const SOURCE: f32 = 18.;
const PACKAGE: f32 = 28.;

/// What was clicked. Done after everything is drawn, for the next frame.
enum Clicked {
    Again,
    Online,
    Folder,
    Packages,
    Browse(String),
}

#[derive(Default)]
pub struct Health {
    /// What a check online would ask about; None until it has been read.
    installed: Option<Arc<Inventory>>,
    reading: Option<Background<Inventory>>,
    /// Looked through for lockfiles too, besides the usual ones.
    folders: Vec<String>,
    choosing: Option<Background<Vec<PathBuf>>>,
    shows_packages: bool,
    scroll: Scroller,
}

impl Health {
    fn read(&mut self, state: &State) {
        let folders = self.folders.clone();
        self.reading = Some(state.read(move || words::installed(&folders)));
    }

    fn listen(&mut self, state: &mut State) {
        if let Some(choosing) = &self.choosing {
            let chosen = choosing.take().and_then(|folders| folders.into_iter().next());
            if chosen.is_some() || choosing.is_done() {
                self.choosing = None;
            }
            let chosen = chosen.as_ref().and_then(|folder| folder.to_str());
            let chosen = chosen.map(|folder| paths::normalize_separators(folder).into_owned());
            if let Some(folder) = chosen.filter(|folder| !self.folders.contains(folder)) {
                self.folders.push(folder);
                state.forget_vulnerabilities();
                self.read(state);
            }
        }
        if let Some(reading) = &self.reading {
            let (installed, is_done) = (reading.take(), reading.is_done());
            if installed.is_some() || is_done {
                self.reading = None;
                self.installed = Some(Arc::new(installed.unwrap_or_default()));
            }
        } else if self.installed.is_none() {
            self.read(state);
        }
    }

    pub fn show(&mut self, frame: &mut Frame<'_>, look: &Look, area: Rect, state: &mut State) {
        self.listen(state);
        let (installed, folders, shows_packages) = (self.installed.as_deref(), &self.folders, self.shows_packages);
        let can_choose = self.choosing.is_none() && self.reading.is_none();
        let mut clicked = None;
        self.scroll.show(frame, PAGE, area, state.are_arrows_free, |frame, mut space| {
            let report = state.health.as_ref();
            if header(frame, look, &mut space, report, state.is_checking_health()) {
                clicked = Some(Clicked::Again);
            }
            if let Some(report) = report {
                section(frame, look, &mut space, words::DRIVES, words::DRIVES_NOTE);
                checks(frame, look, &mut space, &report.storage);
                section(frame, look, &mut space, words::SECURITY, words::SECURITY_NOTE);
                checks(frame, look, &mut space, &report.security);
            }
            section(frame, look, &mut space, words::PACKAGES, words::PACKAGES_NOTE);
            let found = state.vulnerabilities.as_ref();
            let about = words::packages(installed, found);
            let has_any = installed.is_some_and(|installed| !installed.packages.is_empty());
            let button = |label, is_disabled| Button { label, is_disabled, ..Button::default() };
            let buttons = [
                (ONLINE, button("Check Online…", state.job.is_some() || !has_any)),
                (FOLDER, button("Add a Folder…", !can_choose)),
                (PACKAGES, button(if shows_packages { "Hide Packages" } else { "Show Packages" }, !has_any)),
            ];
            let kinds = installed.map(words::kinds).unwrap_or_default();
            if let Some(at) = packages(frame, look, &mut space, (&about, &kinds, folders), &buttons) {
                clicked = [Clicked::Online, Clicked::Folder, Clicked::Packages].into_iter().nth(at);
            }
            if let Some(found) = found.filter(|found| !found.matches.is_empty())
                && let Some(page) = matches(frame, look, (&mut space, area), &found.matches)
            {
                clicked = Some(Clicked::Browse(page));
            }
            if let Some(installed) = installed.filter(|_| shows_packages && has_any) {
                list(frame, look, (&mut space, area), &installed.packages);
            }
            // As much under the last part as over the first.
            space.0.y -= SECTION;
            space
        });
        match clicked {
            Some(Clicked::Again) => {
                state.check_health();
                self.read(state);
            }
            Some(Clicked::Online) => {
                if let Some(installed) = self.installed.clone() {
                    state.ask_to_send(installed);
                }
            }
            Some(Clicked::Folder) => {
                let dialog = FileDialog {
                    kind: FileDialogKind::OpenFolder,
                    title: "Look for Lockfiles In".into(),
                    directory: Some(paths::native(paths::home())),
                    ..FileDialog::default()
                };
                self.choosing = Some(frame.file_dialog(dialog));
            }
            Some(Clicked::Packages) => self.shows_packages = !self.shows_packages,
            Some(Clicked::Browse(page)) => {
                // The browser can take its time, and nothing waits for it.
                std::thread::spawn(move || {
                    if let Err(error) = files::browse(&page) {
                        eprintln!("ballast: {error}");
                    }
                });
            }
            None => return,
        }
        frame.request_animation();
    }
}

/// How it all went. Whether to check again.
fn header(frame: &mut Frame<'_>, look: &Look, space: &mut Space, report: Option<&Report>, is_checking: bool) -> bool {
    let p = &look.palette;
    let button =
        Button { label: "Check Again", icon: Some("refresh-cw"), is_disabled: is_checking, ..Button::default() };
    let width = button.width(frame);
    let is_wide = space.0.width > 560.;
    let place = Rect { x: space.0.x + space.0.width - width, width, height: CONTROL, ..space.0 };
    let mut words = *space;
    if is_wide {
        words.right(width, INSET);
    }
    let summary = words::summary(report);
    let mark = Rect { height: ui::TALL, ..words.left(MARK + 4., GAP) };
    ui::icon(frame, words::icon(summary.state), mark, MARK + 4., look.state(summary.state));
    words.paragraph(frame, &summary.title, HEADING, p.text, 0.);
    if !summary.counts.is_empty() {
        words.paragraph(frame, &summary.counts, MEDIUM, p.quiet, 0.);
    }
    let note = words::note(report, is_checking);
    words.paragraph(frame, &note, TEXT, p.quiet, if is_wide { SECTION } else { GAP });
    space.top(words.0.y - space.0.y, 0.);
    let place = if is_wide { place } else { Rect { width, ..space.top(CONTROL, SECTION) } };
    button.show(frame, look, AGAIN, place)
}

fn section(frame: &mut Frame<'_>, look: &Look, space: &mut Space, title: &str, note: &str) {
    space.paragraph(frame, title, HEADING, look.palette.text, 0.);
    space.paragraph(frame, note, TEXT, look.palette.quiet, GAP);
}

fn checks(frame: &mut Frame<'_>, look: &Look, space: &mut Space, checks: &[Check]) {
    const STATE: TextStyle = TextStyle { align: 2, ..TEXT };
    let p = &look.palette;
    if checks.is_empty() {
        let surface = space.top(LINE + INSET * 2., SECTION);
        ui::surface(frame, look, surface);
        return ui::text(frame, Space(surface).inset(INSET, INSET).0, words::NO_READINGS, TEXT, p.quiet);
    }
    let width = space.0.width - INSET * 2. - MARK - GAP;
    let height = |check: &Check| {
        GAP * 2. + LINE + frame.paragraph_lines(&check.detail, width, TEXT).max(1) as f32 * LINE + SOURCE
    };
    let heights: Vec<f32> = checks.iter().map(height).collect();
    let surface = space.top(heights.iter().sum(), SECTION);
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, 0.);
    for (i, (check, height)) in checks.iter().zip(heights).enumerate() {
        let place = inner.top(height, 0.);
        if i > 0 {
            ui::hairline(frame, look, place);
        }
        let mut line = Space(place).inset(0., GAP);
        let mark = Rect { height: LINE, ..line.left(MARK, GAP) };
        ui::icon(frame, words::icon(check.state), mark, MARK, look.state(check.state));
        let mut top = Space(line.top(LINE, 0.));
        let state = check.state.title();
        let right = top.right(frame.text_width(state, STATE).ceil() + 1., GAP);
        ui::text(frame, right, state, STATE, p.quiet);
        ui::text(frame, top.0, &check.title, MEDIUM, p.text);
        line.paragraph(frame, &check.detail, TEXT, p.quiet, 0.);
        ui::text(frame, line.0, &check.source, SMALL, p.quiet);
    }
}

/// What's known about them, and what can be done. Returns the clicked
/// button's place.
fn packages(
    frame: &mut Frame<'_>,
    look: &Look,
    space: &mut Space,
    (about, kinds, folders): (&str, &str, &[String]),
    buttons: &[(u64, Button<'_>)],
) -> Option<usize> {
    let p = &look.palette;
    let also = folders.iter().map(|folder| text::path(folder)).collect::<Vec<_>>().join(", ");
    let also = if also.is_empty() { also } else { format!("Also from {also}") };
    let mut lines = vec![(about, p.text)];
    lines.extend([kinds, &also].into_iter().filter(|line| !line.is_empty()).map(|line| (line, p.quiet)));
    let width = space.0.width - INSET * 2.;
    let words: usize = lines.iter().map(|(line, _)| frame.paragraph_lines(line, width, TEXT).max(1)).sum();
    let height = INSET * 2. + words as f32 * LINE + GAP + ui::flow_height(frame, width, buttons);
    let surface = space.top(height, SECTION);
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, INSET);
    for (line, color) in lines {
        inner.paragraph(frame, line, TEXT, color, 0.);
    }
    inner.top(GAP, 0.);
    // Without rounding in the height, so that one line stays one line.
    let mut room = Space(Rect { height: f32::MAX, ..inner.0 });
    ui::flow(frame, look, &mut room, buttons)
}

/// What to update, with its advisory's page. Returns the one to open.
fn matches(frame: &mut Frame<'_>, look: &Look, (space, area): (&mut Space, Rect), matches: &[Match]) -> Option<String> {
    const ROW: f32 = GAP * 2. + LINE * 3.;
    let p = &look.palette;
    let surface = space.top(matches.len() as f32 * ROW, SECTION);
    ui::surface(frame, look, surface);
    let (mut inner, mut clicked) = (Space(surface).inset(INSET, 0.), None);
    for (i, found) in matches.iter().enumerate() {
        let place = inner.top(ROW, 0.);
        if !ui::is_seen(place, area) {
            continue;
        }
        if i > 0 {
            ui::hairline(frame, look, place);
        }
        let package = &found.package;
        let mut line = Space(place).inset(0., GAP);
        let mark = Rect { height: LINE, ..line.left(MARK, GAP) };
        ui::icon(frame, "triangle-alert", mark, MARK, p.caution);
        let right = line.right(CONTROL, GAP);
        let name = format!("{} {}", package.name, package.version);
        if let Some(page) = words::page(found) {
            let label = format!("Open the page of {} for {name}", found.advisory);
            let button = Button { label: &label, icon: Some("external-link"), is_icon_only: true, ..Button::default() };
            let button = Button { hint: "Open Its Page", ..button };
            let place = Rect { y: right.y + (right.height - CONTROL) / 2., height: CONTROL, ..right };
            if button.show(frame, look, ui::id_of(&name, &found.advisory), place) {
                clicked = Some(page);
            }
        }
        let where_from = format!("{} · {}", package.source, found.advisory);
        for (text, style, color) in [
            (name.as_str(), MEDIUM, p.text),
            (where_from.as_str(), TEXT, p.quiet),
            (package.ecosystem.upgrade(), TEXT, p.quiet),
        ] {
            let place = line.top(LINE, 0.);
            ui::text(frame, place, text, style, color);
        }
    }
    clicked
}

/// Exactly what would be sent, and where each was found, which isn't.
fn list(frame: &mut Frame<'_>, look: &Look, (space, area): (&mut Space, Rect), packages: &[Package]) {
    let p = &look.palette;
    let surface = space.top(packages.len() as f32 * PACKAGE + GAP, SECTION);
    ui::surface(frame, look, surface);
    let mut inner = Space(surface).inset(INSET, GAP / 2.);
    for package in packages {
        let mut line = Space(inner.top(PACKAGE, 0.));
        // There can be thousands.
        if !ui::is_seen(line.0, area) {
            continue;
        }
        let most = line.0.width * 0.4;
        let width = |text: &str, style| (frame.text_width(text, style).ceil() + 1.).min(most);
        let (name, version) = (width(&package.name, MEDIUM), width(&package.version, TEXT));
        let right = line.right(version, GAP);
        ui::text(frame, right, &package.version, TextStyle { align: 2, ..TEXT }, p.text);
        let left = line.left(name, GAP);
        ui::text(frame, left, &package.name, MEDIUM, p.text);
        let kind = package.ecosystem.name();
        let from = if package.source == kind { kind.into() } else { format!("{kind} · {}", package.source) };
        ui::text(frame, line.0, &from, TEXT, p.quiet);
    }
}

#[cfg(test)]
pub mod tests {
    use ballast_core::health::State as Verdict;
    use ballast_core::sync::unix_now;
    use ballast_core::vulnerabilities::{self, Ecosystem};

    use super::*;

    fn package(name: &str) -> Package {
        let (name, source) = (name.into(), "A project with quite a long name of its own".into());
        Package { ecosystem: Ecosystem::Npm, name, version: "1.2.3".into(), source }
    }

    /// Just checked: a drive, and as many of the system's settings as are off.
    pub fn report(off: usize) -> Report {
        let long = "What the system says about it, which takes more than one line in a window that isn't very wide.";
        let drive = Check::new("sda-smart", "A Drive · SMART", Verdict::Passed, long, "UDisks");
        let setting = |i: usize| {
            let verdict = if i < off { Verdict::Attention } else { Verdict::Passed };
            Check::new(&format!("setting-{i}"), &format!("Setting {i}"), verdict, long, "systemctl")
        };
        Report { storage: vec![drive], security: (0..3).map(setting).collect(), date: unix_now() }
    }

    /// Two that are known, of which one has a name that's no name.
    pub fn answer() -> vulnerabilities::Report {
        let found = |advisory: &str| Match { package: package("left-pad"), advisory: advisory.into() };
        let matches = vec![found("GHSA-1"), found("../other")];
        vulnerabilities::Report { checked: 300, excluded: 0, matches, date: unix_now() }
    }

    /// With packages it didn't look for.
    pub fn still() -> Health {
        let packages = (0..300).map(|i| package(&format!("package-{i}"))).collect();
        let installed = Arc::new(Inventory { packages, excluded: 2 });
        Health { installed: Some(installed), folders: vec!["/h/work".into()], ..Health::default() }
    }
}
