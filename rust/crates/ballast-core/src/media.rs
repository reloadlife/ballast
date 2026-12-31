//! Where music, audio, photo and video apps keep something big, from the
//! knowledge base. Some of it can be cleaned from here; for the rest it says
//! how to do it in the app.

use crate::apps::Inventory;
use crate::catalog::{Catalog, CleanAction};
use crate::cleaner::PlanItem;
use crate::knowledge::Entry;
use crate::paths::{self, is_inside, join};
use crate::reader::Reader;
use crate::safety::{Level, Rules, Safety};
use crate::system::{System, glob};

/// Parts of the knowledge base that are music and media apps. Editors and
/// games have places of their own.
const DOMAINS: [&str; 8] = ["music.", "podcasts.", "audio.", "spotify.", "ableton.", "adobe.", "video.", "photos."];
/// Smaller places aren't worth a row.
pub const FLOOR: i64 = 50_000_000;

#[derive(Debug, Clone)]
pub struct Location {
    pub entry: &'static Entry,
    /// Display path.
    pub path: String,
    /// All of it: what cleaning it frees.
    pub bytes: i64,
    /// Without what's listed on its own inside it (a Music library minus its
    /// Apple Music downloads), so rows add up.
    pub own_bytes: i64,
    pub safety: Safety,
    /// The app it belongs to, when it's here.
    pub app: Option<String>,
    /// How Ballast frees it; None means only its app can.
    pub action: Option<CleanAction>,
    /// The suggestion that already cleans it (Spotify's cache is in "User
    /// caches"), by path.
    pub covered_by: Option<String>,
}

impl Location {
    /// To clean it, when Ballast can.
    pub fn item(&self, rules: &Rules) -> Option<PlanItem> {
        Some(PlanItem::assess(&self.entry.name, &self.path, self.bytes, self.action.clone()?, rules))
    }
}

pub fn entries(system: System) -> impl Iterator<Item = &'static Entry> {
    crate::knowledge::Knowledge::of(system).entries().filter(|e| DOMAINS.iter().any(|d| e.id.starts_with(d)))
}

/// Every place with at least `floor` bytes of its own, biggest first. Sizes
/// and names come from the index.
pub fn locations(reader: &Reader, rules: &Rules, catalog: &Catalog, floor: i64) -> Vec<Location> {
    find(reader, rules, catalog, floor, |path| rules.assess(path, true))
}

fn find(
    reader: &Reader,
    rules: &Rules,
    catalog: &Catalog,
    floor: i64,
    assess: impl Fn(&str) -> Safety,
) -> Vec<Location> {
    let mut found: Vec<(&'static Entry, String, i64)> = Vec::new();
    for entry in entries(rules.system) {
        for path in expand(entry, reader, &rules.home, rules.system) {
            // Only where this entry is the one that describes the path: a
            // more specific one wins.
            let describes = rules.known(&path).is_some_and(|k| k.entry.id == entry.id && !k.is_inside);
            if describes && let Some(bytes) = reader.size(&path) {
                found.push((entry, path, bytes));
            }
        }
    }
    // Deepest first, so each knows which of its insides are listed.
    found.sort_by_key(|(_, path, _)| std::cmp::Reverse(path.split('/').count()));
    let mut listed: Vec<Location> = Vec::new();
    for (entry, path, bytes) in found {
        let inside: Vec<&Location> = listed.iter().filter(|l| is_inside(&l.path, &path)).collect();
        let outermost = inside.iter().filter(|l| !inside.iter().any(|other| is_inside(&l.path, &other.path)));
        let own_bytes = (bytes - outermost.map(|l| l.bytes).sum::<i64>()).max(0);
        if own_bytes < floor {
            continue;
        }
        let safety = assess(&path);
        listed.push(Location {
            app: app_name(&entry.owners, &rules.apps),
            action: entry.action.clone().filter(|_| safety.level != Level::Blocked),
            covered_by: covering(&path, catalog),
            entry,
            path,
            bytes,
            own_bytes,
            safety,
        });
    }
    listed.sort_by(|a, b| b.own_bytes.cmp(&a.own_bytes).then_with(|| a.path.cmp(&b.path)));
    listed
}

/// The first owner that's installed or open.
fn app_name(owners: &[String], apps: &Inventory) -> Option<String> {
    owners.iter().find_map(|owner| {
        let installed = apps.installed.iter().find(|a| a.id == *owner).map(|a| &a.name);
        installed.or_else(|| apps.running.iter().find(|a| a.id == *owner).map(|a| &a.name)).cloned()
    })
}

fn covering(path: &str, catalog: &Catalog) -> Option<String> {
    let covers = |action: &CleanAction, target: &str| target == path || catalog.covers(target, action, path);
    catalog.targets.iter().find(|t| t.action.as_ref().is_some_and(|a| covers(a, &t.path))).map(|t| t.path.clone())
}

/// The folders an entry's pattern matches, looked up in the index.
fn expand(entry: &Entry, reader: &Reader, home: &str, system: System) -> Vec<String> {
    let start = if !entry.is_absolute() {
        home
    } else if entry.path.starts_with('/') {
        "/"
    } else {
        ""
    };
    let mut found = vec![start.to_owned()];
    for part in entry.path.split('/').filter(|p| !p.is_empty()) {
        found = found
            .into_iter()
            .flat_map(|folder| {
                if folder.is_empty() {
                    return vec![format!("{part}/")];
                }
                if !part.contains(['*', '?', '[']) {
                    return vec![join(&folder, part)];
                }
                let mut names = reader.child_names(&folder).unwrap_or_default();
                names.retain(|n| glob(part, n, system.ignores_case()));
                names.sort();
                names.into_iter().map(|n| join(&folder, &n)).collect()
            })
            .collect();
    }
    found.retain(|p| paths::is_exact(p) && reader.readable(p).is_some());
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::InstalledApp;
    use crate::suggestions::tests::Disk;

    const KB: usize = 1000;

    fn list(disk: &Disk) -> Vec<Location> {
        let mut rules = Rules::new(System::Mac, &disk.root, Inventory::default(), &[]);
        rules.apps.installed.push(InstalledApp { name: "Spotify".into(), id: "com.spotify.client".into() });
        // Only what the knowledge base says: this isn't a Mac's home folder.
        let assess = |path: &str| {
            let known = rules.known(path).unwrap();
            Safety { level: known.level(), reason: known.reason(), app: None }
        };
        find(&disk.reader(), &rules, &Catalog::new(System::Mac, &disk.root), 50 * KB as i64, assess)
    }

    #[test]
    fn places_are_listed_by_their_own_size() {
        let disk = Disk::new(&[
            ("Music/Music/Media.localized/Apple Music/Album/1.m4p", 600 * KB),
            ("Music/Music/Media.localized/Music/Artist/2.m4a", 400 * KB),
            ("Music/Music/Music Library.musiclibrary/Library.musicdb", 10 * KB),
            ("Library/Caches/com.spotify.client/Data/x", 200 * KB),
            ("Movies/Trip.fcpbundle/Day 1/Render Files/x", 300 * KB),
            ("Movies/Trip.fcpbundle/Day 1/Original Media/clip.mov", 1000 * KB),
            ("Library/Caches/JetBrains/IdeaIC2024.1/x", 500 * KB),
            ("Library/Caches/com.apple.Music/small", KB),
        ]);
        let found = list(&disk);
        let ids: Vec<&str> = found.iter().map(|l| l.entry.id.as_str()).collect();
        let expected = [
            "video.fcp-library",
            "music.apple-music-downloads",
            "music.media",
            "video.fcp-render-files",
            "spotify.cache",
        ];
        assert_eq!(ids, expected);
        assert!(found[0].bytes >= 1300 * KB as i64 && found[0].own_bytes < 1100 * KB as i64);

        let get = |id: &str| found.iter().find(|l| l.entry.id == id).unwrap();
        let spotify = get("spotify.cache");
        assert_eq!((spotify.app.as_deref(), &spotify.action), (Some("Spotify"), &Some(CleanAction::Remove)));
        assert_eq!(spotify.covered_by, Some(join(&disk.root, "Library/Caches")));
        // In Final Cut Pro only; so are downloads in Music.
        let render = get("video.fcp-render-files");
        assert_eq!((render.safety.level, &render.action), (Level::Blocked, &None));
        assert!(render.entry.guidance.as_ref().unwrap().contains("Delete Generated Library Files"));
        let downloads = get("music.apple-music-downloads");
        assert_eq!((downloads.safety.level, &downloads.action), (Level::Caution, &None));
        assert_eq!(get("video.fcp-library").covered_by, None);
    }

    #[test]
    fn editors_and_games_are_left_out() {
        let ids: Vec<&str> = entries(System::Mac).map(|e| e.id.as_str()).collect();
        assert!(
            ["music.apple-music-downloads", "audio.logic-sounds", "photos.derivatives"].iter().all(|i| ids.contains(i))
        );
        assert!(!ids.iter().any(|i| ["vscode.", "steam.", "jetbrains."].iter().any(|d| i.starts_with(d))));
        assert!(entries(System::Linux).count() > 0 && entries(System::Windows).count() > 0);
    }
}
