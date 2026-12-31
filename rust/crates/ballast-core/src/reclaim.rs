//! What cleaning something gives back. Files can share storage (clones,
//! hard links) and some tools clear only part of the folder they're listed
//! with, so this is a range and not a folder size.

use serde::Serialize;

use crate::catalog::{CleanAction, DOCKER_BUILDER_PRUNE, DOCKER_IMAGE_PRUNE};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reclaim {
    /// What nothing else shares: comes back whatever else is kept. None
    /// until it's been measured.
    pub at_least: Option<i64>,
    /// The size on disk: comes back when every copy goes. None when only
    /// the tool that does the cleaning knows.
    pub up_to: Option<i64>,
}

impl Reclaim {
    pub const UNKNOWN: Self = Self { at_least: None, up_to: None };

    pub fn exactly(bytes: i64) -> Self {
        Self { at_least: Some(bytes), up_to: Some(bytes) }
    }

    pub fn new(at_least: Option<i64>, up_to: Option<i64>) -> Self {
        let at_least = match (at_least, up_to) {
            // Within 2% is the same figure: folders change between the scan
            // and the measurement, and so narrow a range only adds noise.
            (Some(low), Some(high)) if low as f64 >= high as f64 * 0.98 => Some(high),
            (Some(low), Some(_)) => Some(low.max(0)),
            _ => at_least,
        };
        Self { at_least, up_to }
    }

    /// What can be said from the size alone.
    pub fn unmeasured(bytes: i64, action: &CleanAction) -> Self {
        Self::measured(bytes, action, None)
    }

    /// `unshared` is what `measure` found nothing else shares.
    pub fn measured(bytes: i64, action: &CleanAction, unshared: Option<i64>) -> Self {
        if matches!(action, CleanAction::Vacuum { .. }) {
            return Self::exactly(bytes);
        }
        match action.reach() {
            Reach::Part => Self::UNKNOWN,
            Reach::ToolFigure => Self::new(None, Some(bytes)),
            Reach::All { .. } => Self::new(unshared.map(|u| u.min(bytes)), Some(bytes)),
        }
    }

    pub fn is_exact(&self) -> bool {
        self.up_to.is_some() && self.at_least == self.up_to
    }
    /// For sorting and share bars.
    pub fn most(&self) -> i64 {
        self.up_to.unwrap_or(0)
    }
    /// For totals that promise something.
    pub fn certain(&self) -> i64 {
        self.at_least.unwrap_or(0)
    }

    /// Rows added up. Low ends add up safely: shared files are in none of
    /// them. What isn't known adds nothing.
    pub fn total(parts: impl IntoIterator<Item = Self>) -> Self {
        let add = |sum: Option<i64>, part: Option<i64>| part.map(|p| sum.unwrap_or(0) + p).or(sum);
        let (low, high) =
            parts.into_iter().fold((None, None), |(low, high), p| (add(low, p.at_least), add(high, p.up_to)));
        Self::new(low, high)
    }

    /// "2.1 GB", "up to 2.3 GB", or None when there's no figure to give.
    pub fn phrase(&self) -> Option<String> {
        let size = crate::format::bytes(self.up_to?);
        Some(if self.is_exact() { size } else { format!("up to {size}") })
    }
}

/// How much of a folder a cleanup clears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// All of it, or all of one folder inside it.
    All { inside: Option<&'static str> },
    /// Part of it, and the row's size is already the tool's own figure.
    ToolFigure,
    /// Part of it, and the row's size is the whole folder's.
    Part,
}

impl CleanAction {
    pub fn reach(&self) -> Reach {
        let Self::Command(command) = self else { return Reach::All { inside: None } };
        match command.as_str() {
            // These leave the rest of the folder (npx's packages, checksums).
            "npm cache clean --force" => return Reach::All { inside: Some("_cacache") },
            "go clean -modcache -cache" => return Reach::All { inside: Some("mod") },
            DOCKER_BUILDER_PRUNE | DOCKER_IMAGE_PRUNE => return Reach::ToolFigure,
            // Models can share layers, which live in a folder of their own.
            _ if command.starts_with("ollama rm ") => return Reach::ToolFigure,
            _ if command.contains(" --uninstall ") => return Reach::All { inside: None },
            _ => {}
        }
        // Anything not known to clear the lot is assumed not to.
        let whole = [
            "go clean ",
            "bun pm cache rm",
            "pip3 cache purge",
            "pip cache purge",
            "composer clear-cache",
            "pod cache clean --all",
            "deno clean",
            "golangci-lint cache clean",
            "ccache --clear",
            "bazel clean --expunge",
            "xcrun simctl erase ",
            "scoop cache rm *",
        ];
        if whole.iter().any(|c| command.starts_with(c)) { Reach::All { inside: None } } else { Reach::Part }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_figures_are_one_figure_and_unknown_adds_nothing() {
        assert!(Reclaim::new(Some(985), Some(1000)).is_exact());
        assert_eq!(Reclaim::new(Some(-5), Some(1000)).at_least, Some(0));
        let total = Reclaim::total([Reclaim::exactly(10), Reclaim::UNKNOWN, Reclaim::new(None, Some(5))]);
        assert_eq!(total, Reclaim { at_least: Some(10), up_to: Some(15) });
        let prune = CleanAction::Command("pnpm store prune".into());
        assert_eq!(Reclaim::unmeasured(5, &prune), Reclaim::UNKNOWN);
        assert_eq!(Reclaim::unmeasured(5, &CleanAction::Remove).up_to, Some(5));
    }
}
