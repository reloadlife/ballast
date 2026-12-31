//! Uninstalling a Mac app: the app and, with it, its data. The data folders
//! stay protected everywhere else; this is the only way they can go, and
//! only together with their app.

use super::*;
use crate::apps::{AppBundle, Locations, Lock};

impl Rules<'_> {
    pub fn uninstall(&self, path: &str, id: &str, data: &[String], locations: &Locations) -> Safety {
        if self.system != System::Mac {
            return Safety::blocked(
                "Uninstall apps with your system's own settings or package manager, so nothing they registered is left behind.",
            );
        }
        for item in std::iter::once(path).chain(data.iter().map(String::as_str)) {
            if let Some(verdict) = self.user_protection_of(item) {
                return verdict;
            }
        }
        let climbs = |path: &str| path.split('/').any(|p| p == "..");
        let folder = paths::parent(path).unwrap_or("/");
        let in_root = locations.roots.iter().any(|r| folder == r || paths::parent(folder) == Some(r.as_str()));
        let is_folder = std::fs::symlink_metadata(paths::native(path)).is_ok_and(|m| m.is_dir());
        if !path.ends_with(".app") || !in_root || climbs(path) || !is_folder {
            return Safety::blocked("Ballast only uninstalls apps in your Applications folders.");
        }
        let Some(app) = AppBundle::read(path, false).filter(|a| a.id == id) else {
            return Safety::blocked("This app changed since it was added. Add it again.");
        };
        if data.iter().any(|d| !paths::is_inside(d, &locations.library) || climbs(d)) {
            return Safety::blocked("Only data in your Library folder is removed with an app.");
        }
        let name = &app.name;
        let store = if app.from_app_store() { " You can reinstall it from the App Store." } else { "" };
        match app.lock() {
            Some(Lock::Admin) => {
                return Safety::blocked(format!(
                    "Only an administrator can remove {name}, and Ballast doesn't ask for admin rights to delete. Drag it to the Trash in Finder instead.{store}"
                ));
            }
            Some(Lock::AppManagement) => {
                return Safety::blocked(format!(
                    "macOS only lets apps you allow in Privacy & Security › App Management remove {name}. Allow Ballast there, or drag it to the Trash in Finder.{store}"
                ));
            }
            None => {}
        }
        let running =
            self.apps.running.iter().find(|a| a.id == id || (!a.path.is_empty() && self.within(&a.path, path)));
        if let Some(running) = running {
            return Safety::quit_because(
                running,
                format!("{} is open. Quit it first so nothing breaks.", running.name),
            );
        }
        if app.installs_system_components() {
            return Safety::caution(format!(
                "{name} installs system components; use its own uninstaller if it has one.{store}"
            ));
        }
        let what =
            if data.is_empty() { "" } else { " and its data: settings, logins and anything saved inside the app" };
        Safety::caution(format!(
            "Moves {name}{what} to the Trash. Put it back from Cleanup History if you need it.{store}"
        ))
    }
}
