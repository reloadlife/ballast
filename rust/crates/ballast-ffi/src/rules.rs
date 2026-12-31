//! Whether something may go.

use std::ffi::c_char;

use ballast_core::apps::{InstalledApp, Inventory, RunningApp};
use ballast_core::catalog::CleanAction;
use ballast_core::cleaner::PlanItem;
use ballast_core::safety::{Rules, Safety};
use ballast_core::system::System;
use ballast_core::volumes::MountTable;
use serde::Deserialize;

use crate::boundary::{Answer, bad_argument, call, give, json, put, text};

#[derive(Deserialize)]
pub(crate) struct Facts {
    home: String,
    /// This account's temporary folder.
    temporary: String,
    protected: Vec<String>,
    running: Vec<Running>,
    installed: Vec<Installed>,
}

#[derive(Deserialize)]
struct Running {
    name: String,
    id: String,
    pid: u32,
    path: String,
}

#[derive(Deserialize)]
struct Installed {
    name: String,
    id: String,
}

impl Facts {
    pub fn rules(self) -> Rules<'static> {
        let running = self.running.into_iter().map(|a| RunningApp { name: a.name, id: a.id, pid: a.pid, path: a.path });
        let installed = self.installed.into_iter().map(|a| InstalledApp { name: a.name, id: a.id });
        let apps = Inventory { running: running.collect(), installed: installed.collect() };
        let mut rules = Rules::new(System::CURRENT, &self.home, apps, &self.protected);
        rules.temporary = self.temporary;
        // Read each time: rules outlive a drive being plugged in. It comes
        // from memory, not from the drives.
        rules.drives = Box::new(|path| MountTable::read().drive(path));
        rules
    }
}

/// `CleanAction` as Swift sends it.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum Action {
    Remove,
    Contents,
    EmptyTrash,
    Command { command: String },
    Vacuum { owners: Vec<String>, requires_review: bool },
    Uninstall { bundle_id: String, data: Vec<String> },
}

impl From<Action> for CleanAction {
    fn from(action: Action) -> Self {
        match action {
            Action::Remove => Self::Remove,
            Action::Contents => Self::Contents,
            Action::EmptyTrash => Self::EmptyTrash,
            Action::Command { command } => Self::Command(command),
            Action::Vacuum { owners, requires_review } => Self::Vacuum { owners, requires_review },
            Action::Uninstall { bundle_id, data } => Self::Uninstall { bundle_id, data },
        }
    }
}

pub struct BallastRules(Rules<'static>);

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_rules_new(
    facts: *const c_char,
    rules: *mut *mut BallastRules,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        call(error, || {
            if rules.is_null() {
                return Err(bad_argument("rules is missing"));
            }
            let made = json::<Facts>(facts, "facts")?.rules();
            put(rules, Box::into_raw(Box::new(BallastRules(made))));
            Ok(())
        })
    }
}

/// # Safety
/// `rules` is NULL or from `ballast_rules_new`, and isn't used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_rules_free(rules: *mut BallastRules) {
    if !rules.is_null() {
        // SAFETY: made by `Box::into_raw`.
        drop(unsafe { Box::from_raw(rules) });
    }
}

/// # Safety
/// As the header says of every call.
unsafe fn assess(
    rules: *const BallastRules,
    verdict: *mut *mut c_char,
    error: *mut *mut c_char,
    judge: impl FnOnce(&Rules) -> Answer<Safety>,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        call(error, || {
            let rules = rules.as_ref().ok_or_else(|| bad_argument("rules is missing"))?;
            let safety = judge(&rules.0)?;
            if !verdict.is_null() {
                put(verdict, give(serde_json::to_string(&safety).expect("plain values")));
            }
            Ok(())
        })
    }
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_assess(
    rules: *const BallastRules,
    path: *const c_char,
    is_directory: bool,
    verdict: *mut *mut c_char,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe { assess(rules, verdict, error, |rules| Ok(rules.assess(text(path, "path")?, is_directory))) }
}

/// # Safety
/// See the header.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ballast_assess_action(
    rules: *const BallastRules,
    path: *const c_char,
    action: *const c_char,
    verdict: *mut *mut c_char,
    error: *mut *mut c_char,
) -> i32 {
    // SAFETY: as the caller promises.
    unsafe {
        assess(rules, verdict, error, |rules| {
            let action = json::<Action>(action, "action")?.into();
            Ok(PlanItem::assess("", text(path, "path")?, 0, action, rules).safety)
        })
    }
}
