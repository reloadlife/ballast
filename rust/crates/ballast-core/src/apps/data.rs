//! The data a Mac app keeps in ~/Library, found by exact identity only: its
//! bundle id, its name, or the id a container records about itself. A guess
//! isn't good enough when the cost is someone's data.

use super::Locations;
use super::bundle::{AppBundle, plist};
use crate::paths::{self, join};
use crate::safety::is_system_owned;

fn there(path: &str) -> bool {
    std::fs::symlink_metadata(paths::native(path)).is_ok()
}

/// Paths of `app`'s data that exist right now. `others` are the other
/// installed apps: anything one of them could also be using is left out.
/// Container metadata is read only with Full Disk Access; without it macOS
/// asks about every app's container.
pub fn data_folders(
    app: &AppBundle,
    others: &[AppBundle],
    locations: &Locations,
    read_containers: bool,
) -> Vec<String> {
    let others: Vec<&AppBundle> = others.iter().filter(|o| o.path != app.path).collect();
    // Another copy of the same app still uses all of it; Apple's apps share
    // theirs with macOS.
    if app.id.is_empty() || is_system_owned(&app.id) || others.iter().any(|o| o.id == app.id) {
        return Vec::new();
    }
    let library = &locations.library;
    let mut found: Vec<String> = Vec::new();
    let containers = join(library, "Containers");
    let own = join(&containers, &app.id);
    if there(&own) {
        found.push(own);
    }
    if read_containers {
        // Newer containers are named by UUID; their metadata names the app.
        for name in paths::names_in(&containers) {
            let container = join(&containers, &name);
            if paths::canonical_volume_id(&name).is_some_and(|n| n.len() == 36)
                && container_id(&container).as_ref() == Some(&app.id)
            {
                found.push(container);
            }
        }
        // A group container is the app's only if it declares that group and
        // no other installed app does (Office apps share one).
        let is_own = |group: &String| app.groups.contains(group) && !others.iter().any(|o| o.groups.contains(group));
        if !app.groups.is_empty() {
            let root = join(library, "Group Containers");
            let groups = paths::names_in(&root).into_iter().map(|n| join(&root, &n));
            found.extend(groups.filter(|c| container_id(c).as_ref().is_some_and(is_own)));
        }
    }

    // Application Support by bundle id or the app's exact name, unless that
    // name is also another app's or belongs to macOS.
    for key in [&app.id, &app.name] {
        let taken = others.iter().any(|o| o.name == *key || o.id == *key);
        let path = format!("{library}/Application Support/{key}");
        if !key.is_empty() && !is_system_owned(key) && !taken && there(&path) && !found.contains(&path) {
            found.push(path);
        }
    }
    let id = &app.id;
    let more = [
        format!("{library}/Caches/{id}"),
        format!("{library}/Preferences/{id}.plist"),
        format!("{library}/Saved Application State/{id}.savedState"),
        format!("{library}/HTTPStorages/{id}"),
        format!("{library}/WebKit/{id}"),
    ];
    found.extend(more.into_iter().filter(|p| there(p)));
    found
}

/// What a container says it belongs to, from the metadata macOS writes into
/// every one.
fn container_id(container: &str) -> Option<String> {
    let metadata = plist(&join(container, ".com.apple.containermanagerd.metadata.plist"))?;
    metadata.get("MCMMetadataIdentifier")?.as_string().map(str::to_owned)
}
