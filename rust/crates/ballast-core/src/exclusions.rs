use std::collections::BTreeSet;

use crate::paths;

/// Folders the scanner leaves out, matched on index paths
/// ("/System/Volumes/Data/Users/me/VMs" on macOS).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Exclusions {
    paths: BTreeSet<String>,
}

fn trimmed(path: &str) -> &str {
    let cut = path.trim_end_matches('/');
    if cut.is_empty() && !path.is_empty() { "/" } else { cut }
}

impl Exclusions {
    /// From display paths on the startup disk.
    pub fn new<S: AsRef<str>>(display: impl IntoIterator<Item = S>) -> Self {
        let paths = display
            .into_iter()
            .filter(|p| !p.as_ref().is_empty())
            .map(|p| paths::on_volume(trimmed(&paths::normalize_separators(p.as_ref()))))
            .collect();
        Self { paths }
    }

    /// The excluded folders on another volume, whose index paths are its real ones.
    pub fn on_drive<S: AsRef<str>>(mount: &str, display: impl IntoIterator<Item = S>) -> Self {
        let paths = display
            .into_iter()
            .map(|p| trimmed(&paths::normalize_separators(p.as_ref())).to_owned())
            .filter(|p| paths::is_inside(p, mount))
            .collect();
        Self { paths }
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn paths(&self) -> &BTreeSet<String> {
        &self.paths
    }

    /// Exactly an excluded folder: what the walker skips.
    pub fn contains(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    /// An excluded folder or anything inside one.
    pub fn covers(&self, path: &str) -> bool {
        self.paths.iter().any(|p| path == p || paths::is_inside(path, p))
    }

    /// Stored with the index, so a changed list is noticed on the next update.
    pub fn fingerprint(&self) -> String {
        self.paths.iter().map(String::as_str).collect::<Vec<_>>().join("\n")
    }

    pub fn from_fingerprint(text: &str) -> Self {
        Self { paths: text.split('\n').filter(|l| !l.is_empty()).map(str::to_owned).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_index_paths_of_excluded_folders() {
        let excluded = Exclusions::new(["/Users/me/VMs", "/Users/me/Movies/"]);
        assert!(excluded.contains(&paths::on_volume("/Users/me/VMs")));
        assert!(excluded.contains(&paths::on_volume("/Users/me/Movies"))); // trailing slash ignored
        assert!(!excluded.contains(&paths::on_volume("/Users/me/VMs/disk.img")));
        assert!(excluded.covers(&paths::on_volume("/Users/me/VMs/disk.img")));
        assert!(excluded.covers(&paths::on_volume("/Users/me/VMs")));
    }

    #[test]
    fn siblings_with_the_same_prefix_are_not_excluded() {
        let excluded = Exclusions::new(["/Users/me/VMs"]);
        assert!(!excluded.contains(&paths::on_volume("/Users/me/VMs2")));
        assert!(!excluded.covers(&paths::on_volume("/Users/me/VMs2/a")));
        assert!(!excluded.covers(&paths::on_volume("/Users/me")));
    }

    #[test]
    fn fingerprint_round_trips() {
        let excluded = Exclusions::new(["/b", "/a"]);
        assert_eq!(Exclusions::from_fingerprint(&excluded.fingerprint()), excluded);
        assert!(Exclusions::from_fingerprint("").is_empty());
    }
}
