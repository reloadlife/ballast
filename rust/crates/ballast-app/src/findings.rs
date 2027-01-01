//! What Home shows of the core's findings: those this app can do something
//! about, and what their buttons say.

use ballast_core::findings::{self, Action, Dismissals, Finding, Inputs, Kind};

use ballast_core::preferences::Preferences;

use super::engine::{CAN_SCAN_AS_ADMIN, Loaded};
use super::text::TRASH;

/// What the findings are worked out from, but for the health of the computer,
/// which has to be asked for.
pub fn inputs(loaded: &Loaded, preferences: &Preferences) -> Inputs {
    Inputs {
        free: loaded.status.free_bytes,
        total: loaded.status.total_bytes,
        low_space: if preferences.low_space_alert { preferences.low_space_threshold() } else { 0 },
        ..loaded.inputs.clone()
    }
}

/// The findings with something to do here, most pressing first, and how many
/// of them were put off. `can` says which actions the app has a place for.
pub fn shown(
    inputs: &Inputs,
    dismissals: &Dismissals,
    now: i64,
    can: impl Fn(&Action) -> bool,
) -> (Vec<Finding>, usize) {
    let mut all = findings::all(inputs);
    all.retain(|f| button(&f.action).is_some() && can(&f.action));
    let count = all.len();
    all.retain(|f| !dismissals.hides(f, now));
    let hidden = count - all.len();
    (all, hidden)
}

/// None for what only the Mac app, or another program, can do.
pub fn button(action: &Action) -> Option<String> {
    Some(match action {
        Action::ReviewReady => "Review and Clean".into(),
        Action::ReviewWaiting => "Show What's Waiting".into(),
        Action::EmptyTrash => format!("Empty {TRASH}…"),
        Action::Installers => "Look Through Them".into(),
        Action::Growth => "Show What Grew".into(),
        Action::LargestFiles => "Show Large Files".into(),
        Action::HealthChecks => "Show Checks".into(),
        Action::Activity => "Show Activity".into(),
        Action::AdminScan if CAN_SCAN_AS_ADMIN => "Measure Them…".into(),
        Action::AdminScan
        | Action::StartApp(_)
        | Action::UnusedApps
        | Action::FullDiskAccess
        | Action::RescanLocked => return None,
    })
}

/// Whether it has to wait while something else is going on. The rest only
/// opens a page.
pub fn needs_idle_disk(action: &Action) -> bool {
    matches!(action, Action::EmptyTrash | Action::Installers | Action::AdminScan)
}

/// What stands for a finding without a verdict.
pub fn icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Trash => "trash-2",
        Kind::Growth => "trending-up",
        Kind::Security => "shield",
        Kind::AdminFolders => "lock",
        _ => "info",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ballast_core::reclaim::Reclaim;
    use ballast_core::system::System;

    const GB: i64 = 1_000_000_000;

    fn inputs() -> Inputs {
        let mut inputs = Inputs::new(System::Linux);
        (inputs.free, inputs.total, inputs.low_space) = (50 * GB, 500 * GB, 20 * GB);
        inputs
    }

    #[test]
    fn only_what_can_be_done_here_is_shown() {
        let mut inputs = inputs();
        (inputs.ready, inputs.ready_count, inputs.trash) = (Reclaim::exactly(3 * GB), 2, 4 * GB);
        inputs.unused_apps = findings::Pile { count: 3, bytes: 9 * GB };
        let (shown, hidden) = shown(&inputs, &Dismissals::default(), 0, |_| true);
        assert_eq!(shown.iter().map(|f| f.kind).collect::<Vec<_>>(), [Kind::Ready, Kind::Trash]);
        assert_eq!(hidden, 0);
        let (shown, hidden) = super::shown(&inputs, &Dismissals::default(), 0, |a| *a != Action::EmptyTrash);
        assert_eq!((shown.len(), hidden), (1, 0), "an app without a place for it says nothing");
    }

    #[test]
    fn what_was_put_off_is_counted_not_shown() {
        let mut inputs = inputs();
        inputs.trash = 4 * GB;
        let mut dismissals = Dismissals::default();
        dismissals.dismiss(&findings::all(&inputs)[0], 0);
        assert_eq!(shown(&inputs, &dismissals, 86_400, |_| true).1, 1);
        inputs.trash = 6 * GB;
        assert_eq!(shown(&inputs, &dismissals, 86_400, |_| true).0.len(), 1, "clearly worse");
    }
}
