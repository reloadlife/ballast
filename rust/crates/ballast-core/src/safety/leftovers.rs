//! Data an uninstalled app left behind. Everywhere else an app's data is
//! protected; it can go only once nothing installed has its identifier, and
//! only the one folder that identifier names.

use super::*;
use crate::programs;

impl Rules<'_> {
    pub fn leftovers(&self, path: &str, id: &str) -> Safety {
        if programs::data_folder(id, &self.home, self.system).is_none_or(|folder| !self.same(&folder, path)) {
            return Safety::blocked("Only a folder named exactly after an app is known to be its data.");
        }
        if let Some(verdict) = self.user_protection_of(path) {
            return verdict;
        }
        let is_folder = std::fs::symlink_metadata(paths::native(path)).is_ok_and(|m| m.is_dir());
        if !is_folder || !self.is_direct(path) {
            return Safety::blocked("It's no longer there, or a link to somewhere else.");
        }
        let running = self.apps.running.iter().find(|a| self.same(&a.id, id) || self.within(&a.path, path));
        if let Some(app) = running {
            return Safety::quit(app, "this data");
        }
        if programs::is_data_in_use(id, &self.home, self.system) {
            return Safety::blocked("The app is still installed, and keeps its data here.");
        }
        Safety::caution(
            "Settings, sign-ins and anything saved inside an app that's gone. Put it back from the cleanup history if you need it.",
        )
    }

    /// Whether the folder really is in the home folder: nothing above it is a
    /// link out.
    fn is_direct(&self, path: &str) -> bool {
        self.within(&self.canonical(path), &self.canonical(&self.home))
    }
}
