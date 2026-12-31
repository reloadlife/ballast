//! Windows: AppData, and what's outside the profile folder.

use super::macos::TEMPORARY;
use super::*;

/// At the top of the startup disk.
const SYSTEM: [&str; 18] = [
    "windows",
    "windows.old",
    "program files",
    "program files (x86)",
    "programdata",
    "$recycle.bin",
    "recovery",
    "system volume information",
    "boot",
    "efi",
    "perflogs",
    "$windows.~bt",
    "$windows.~ws",
    "$winreagent",
    "msocache",
    "config.msi",
    "onedrivetemp",
    "documents and settings",
];

impl Rules<'_> {
    /// `~/AppData/…`; None for anywhere else.
    pub(super) fn app_data(&self, parts: &[&str]) -> Option<Safety> {
        if !self.same(parts[0], "AppData") {
            return None;
        }
        let [_, _, owner, below @ ..] = parts else {
            return Some(Safety::blocked("Where your apps keep their data. Clean what's inside it instead."));
        };
        // Windows keeps the Start menu, themes and the registry's own files
        // under this name; only what the knowledge base lists may go.
        if self.same(owner, "Microsoft") && below.first().is_none_or(|b| self.same(b, "Windows")) {
            return Some(Safety::blocked("Used by Windows itself. Removing it can break system features."));
        }
        let keys: Vec<&str> = [*owner].into_iter().chain(below.first().copied()).collect();
        let running = self.apps.running_owner(&keys);
        if below.iter().any(|p| is_cache_name(p)) {
            return Some(match running {
                Some(app) => Safety::quit(app, "this cache"),
                None if !below.iter().any(|p| is_plain_cache_name(p)) => Safety::caution(LOGS),
                None => Safety::safe(format!("Cache inside {owner}'s data. Rebuilt when needed.")),
            });
        }
        let app = running.map(|a| &a.name).or_else(|| self.apps.installed_owner(&keys).map(|a| &a.name));
        Some(match app {
            Some(app) => self.app_data_reason(app),
            None => Safety::blocked(format!(
                "Ballast can't tell which app uses {owner}, so it stays protected. If you're sure the app is gone, delete it in Explorer."
            )),
        })
    }

    pub(super) fn outside_home_on_windows(&self, path: &str, is_directory: bool) -> Safety {
        let parts: Vec<&str> = path.split('/').skip(1).filter(|p| !p.is_empty()).collect();
        let Some(first) = parts.first() else {
            return Safety::blocked("That's the whole drive. Clean what's on it instead.");
        };
        if self.within(&self.home, path) {
            return Safety::blocked(
                "This is a system, account or shared root folder. Clean individual items inside it instead.",
            );
        }
        if let Some(verdict) = self.cursor_sandbox(path) {
            return verdict;
        }
        if let Some(known) = self.known(path) {
            return self.verdict(&known, path, true);
        }
        if self.same(first, "Users") {
            return Safety::blocked("Another account's or a shared folder. Clean files from that account instead.");
        }
        if SYSTEM.contains(&first.to_lowercase().as_str()) {
            return Safety::blocked(
                "Windows and installed apps. Use Settings › System › Storage, or uninstall the app.",
            );
        }
        // pagefile.sys, hiberfil.sys, bootmgr: files at the top are Windows'.
        if parts.len() == 1 && !is_directory {
            return Safety::blocked("A file at the top of the startup disk, where Windows keeps its own.");
        }
        let bundle = library_bundle(path);
        if let Some(bundle) = bundle {
            return if bundle.is_inside {
                Safety::blocked(bundle.inside_reason())
            } else {
                Safety::caution(bundle.reason())
            };
        }
        if self.within(path, &self.temporary) {
            return Safety::caution(TEMPORARY);
        }
        self.elsewhere(path, is_directory)
    }
}
