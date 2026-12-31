use super::*;

const MAC: &str = "/Users/me";
const LINUX: &str = "/home/me";
const WINDOWS: &str = "C:/Users/me";

fn id(system: System, path: &str) -> Option<String> {
    let home = match system {
        System::Mac => MAC,
        System::Linux => LINUX,
        System::Windows => WINDOWS,
    };
    Knowledge::of(system).lookup(path, home).map(|m| m.entry.id.to_string())
}

#[test]
fn every_table_is_well_formed() {
    for system in [System::Mac, System::Linux, System::Windows] {
        let mut ids = std::collections::HashSet::new();
        for entry in Knowledge::of(system).entries() {
            let id = &entry.id;
            assert!(ids.insert(id.to_string()), "{system:?} has {id} twice");
            assert!(!entry.name.is_empty() && entry.regenerates.ends_with('.'), "{system:?} {id}");
            assert!(!entry.path.ends_with('/') && !entry.path.contains("//"), "{id}");
            assert!(!entry.path.split('/').any(|p| p == ".."), "{id}");
            assert!(entry.owners.iter().all(|o| o.len() >= 3), "{id}: an owner this short matches too much");
            assert!(!entry.never_touch || entry.verdict == Level::Blocked, "{id}");
            if entry.verdict == Level::Blocked {
                assert!(
                    !matches!(entry.action, Some(CleanAction::Remove | CleanAction::Contents)),
                    "{id} is blocked but removes files"
                );
            }
        }
        assert!(ids.len() > 60, "{system:?} knows {} places", ids.len());
    }
}

#[test]
fn the_most_specific_place_wins() {
    let mac = Knowledge::of(System::Mac);
    let downloads = mac.lookup("/Users/me/Music/Music/Media.localized/Apple Music/Artist/song.m4p", MAC).unwrap();
    assert_eq!((&*downloads.entry.id, downloads.is_inside), ("music.apple-music-downloads", true));
    assert_eq!(downloads.path, "/Users/me/Music/Music/Media.localized/Apple Music");
    assert_eq!(id(System::Mac, "/Users/me/Library/Caches/com.spotify.client").as_deref(), Some("spotify.cache"));
    let generic = mac.lookup("/Users/me/Library/Caches/com.example.editor", MAC).unwrap();
    assert_eq!((&*generic.entry.id, generic.captures), ("app.caches", vec!["com.example.editor".to_owned()]));
    assert_eq!(
        id(System::Mac, "/Users/me/Library/Application Support/Google/DriveFS/123/Cache").as_deref(),
        Some("cloud.drivefs")
    );
    assert_eq!(id(System::Mac, "/Users/me/Library/Caches/golangci-lint").as_deref(), Some("golangci-lint.cache"));
    for unknown in ["/Users/me/projects/app/src", "relative/path", "/Users/you/Library/Caches/x"] {
        assert_eq!(id(System::Mac, unknown), None, "{unknown}");
    }
}

#[test]
fn windows_names_match_in_any_case() {
    let lower = id(System::Windows, "C:/Users/me/AppData/Local/Google/Chrome/User Data/Default/Cache");
    assert!(lower.is_some());
    assert_eq!(id(System::Windows, "c:/users/ME/appdata/local/google/chrome/user data/default/cache"), lower);
    // Elsewhere, a different case is a different folder.
    assert_eq!(id(System::Linux, "/home/me/.CACHE/google-chrome"), None);
}

/// Emptying a folder removes what's inside unless it's listed, so anything in
/// it that needs more care must be found by exact path.
#[test]
fn emptying_a_folder_keeps_every_place_that_needs_more() {
    for (system, home) in [(System::Mac, MAC), (System::Linux, LINUX), (System::Windows, WINDOWS)] {
        let catalog = crate::catalog::Catalog::new(system, home);
        let emptied: Vec<_> =
            catalog.targets.iter().filter(|t| t.action == Some(CleanAction::Contents)).map(|t| &t.path).collect();
        for entry in Knowledge::of(system).entries().filter(|e| e.verdict >= Level::Caution && !e.is_absolute()) {
            let path = format!("{home}/{}", entry.path);
            if emptied.iter().any(|e| path.starts_with(&format!("{e}/"))) {
                assert!(entry.is_literal(), "{system:?} {} can't be kept by exact path", entry.id);
                assert!(catalog.kept_when_emptying.contains(&path), "{system:?} {}", entry.id);
            }
        }
    }
    let mac = crate::catalog::Catalog::new(System::Mac, MAC);
    let caches = "/Users/me/Library/Caches";
    assert!(mac.kept_when_emptying.contains(&format!("{caches}/com.apple.bird")));
    assert!(mac.covers(caches, &CleanAction::Contents, &format!("{caches}/com.spotify.client")));
    assert!(!mac.covers(caches, &CleanAction::Contents, &format!("{caches}/com.apple.bird/x")));
}
