//! Which desktop files there are, and whose. One list for all of Linux's
//! ways to install an app.

use std::collections::HashSet;

use super::desktop::{Entry, Seen, entries};
use super::*;

/// The package of each file asked about.
pub(super) struct Owned {
    pub package: Program,
    pub files: Vec<String>,
}

impl Programs {
    pub(super) fn list_linux(&self) -> Listing {
        let mut listing = Listing::default();
        let seen = Seen::read(&self.data_home());
        let mut apps: Vec<(Program, Vec<Entry>)> = Vec::new();

        let folders = ["/usr/local/share/applications", "/usr/share/applications"].map(|f| self.system_file(f));
        let shown: Vec<Entry> = folders.iter().flat_map(|f| entries(f)).collect();
        let files: Vec<&str> = shown.iter().map(|e| e.path.as_str()).collect();
        for owned in self.owners(&files, &mut listing.problems) {
            let theirs: Vec<Entry> = shown.iter().filter(|e| owned.files.contains(&e.path)).cloned().collect();
            apps.push((owned.package, theirs));
        }
        self.add_flatpaks(&mut apps, &mut listing.problems);
        self.add_snaps(&mut apps);

        let starts = self.autostart();
        let open = (self.open)();
        for (mut program, entries) in apps {
            let Some(main) = main(&entries, &program.package) else { continue };
            // A package manager's own name for it isn't one for people.
            program.name.clone_from(&main.name);
            program.id.clone_from(&main.id);
            program.path.clone_from(&main.path);
            program.program.clone_from(&main.program);
            program.others = entries.iter().filter(|e| e.name != main.name).map(|e| e.name.clone()).collect();
            program.others.dedup();
            program.last_opened = seen.of(&entries.iter().collect::<Vec<_>>());
            program.starts_by_itself = entries.iter().any(|e| starts.contains(&e.id));
            program.is_open = entries.iter().any(|e| open.iter().any(|o| is_same(o, e, &program)));
            listing.programs.push(program);
        }
        listing
    }

    pub(super) fn data_home(&self) -> String {
        std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|d| self.root.is_empty() && d.starts_with('/'))
            .unwrap_or_else(|| join(&self.home, ".local/share"))
    }

    /// The desktop files that start with the session, by name.
    fn autostart(&self) -> HashSet<String> {
        [join(&self.home, ".config/autostart"), self.system_file("/etc/xdg/autostart")]
            .iter()
            .flat_map(|folder| paths::names_in(folder))
            .filter_map(|name| name.strip_suffix(".desktop").map(str::to_owned))
            .collect()
    }
}

/// The app a package is called after, or the first in it.
fn main<'a>(entries: &'a [Entry], package: &str) -> Option<&'a Entry> {
    let package = package.split(':').next().unwrap_or(package);
    let is_it = |e: &&Entry| e.id == package || e.program == package || e.name.eq_ignore_ascii_case(package);
    entries.iter().find(is_it).or_else(|| entries.first())
}

/// Whether what runs is this app, by its Flatpak, its snap or its program.
fn is_same(open: &RunningApp, entry: &Entry, program: &Program) -> bool {
    match program.source {
        Source::Flatpak => open.id == program.package,
        Source::Snap => paths::is_inside(&open.path, &format!("/snap/{}", program.package)),
        _ => !entry.program.is_empty() && [&open.name, paths::name(&open.path)].contains(&entry.program.as_str()),
    }
}
