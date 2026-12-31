//! Android system images no virtual device uses, and NDK and build-tools
//! versions with a newer one installed. The virtual devices themselves stay.

use super::{Context, found};
use crate::catalog::{Category, CleanAction, Found, quoted};
use crate::command::environment;
use crate::index::DirRow;
use crate::paths::{self, join};
use crate::safety::newer_version;
use crate::system::System;

const FLOOR: i64 = 50 << 20;

pub(super) fn sdk(system: System) -> &'static str {
    match system {
        System::Mac => "Library/Android/sdk",
        System::Linux => "Android/Sdk",
        System::Windows => "AppData/Local/Android/Sdk",
    }
}

pub(super) fn source(context: &Context) -> Vec<Found> {
    let sdk = context.at(sdk(context.system));
    if context.reader.readable(&sdk).is_none() {
        return Vec::new();
    }
    let mut devices = vec![context.at(".android/avd")];
    let variable = |name: &str| std::env::var(name).ok().map(|v| paths::normalize_separators(&v).into_owned());
    devices.extend(variable("ANDROID_AVD_HOME"));
    devices.extend(variable("ANDROID_USER_HOME").map(|home| join(&home, "avd")));
    find(context, &devices, sdkmanager(&sdk).as_deref(), FLOOR)
}

pub(super) fn find(context: &Context, devices: &[String], manager: Option<&str>, floor: i64) -> Vec<Found> {
    let (reader, sdk) = (context.reader, context.at(sdk(context.system)));
    let row = |name: String, path: String, package: String, row: &DirRow| {
        let command = manager.and_then(|manager| {
            let (manager, package) = (quoted(manager, context.system)?, quoted(&package, context.system)?);
            Some(CleanAction::Command(format!("{manager} --uninstall {package}")))
        });
        found(name, path, Category::Developer, command.unwrap_or(CleanAction::Remove), row)
    };
    let mut all = Vec::new();

    let images = join(&sdk, "system-images");
    // A device that can't be read may use any of them.
    let used = used_images(devices);
    for api in reader.subfolders(&images).iter().filter(|_| used.is_some()) {
        for tag in reader.subfolders(&join(&images, &api.name)) {
            let folder = join(&join(&images, &api.name), &tag.name);
            for abi in reader.subfolders(&folder).iter().filter(|r| r.total >= floor) {
                let image = format!("system-images/{}/{}/{}", api.name, tag.name, abi.name);
                if used.iter().flatten().any(|u| u.ends_with(&image.to_lowercase())) {
                    continue;
                }
                let name = format!("Unused Android image: {} ({}/{})", api.name, tag.name, abi.name);
                all.push(row(name, join(&folder, &abi.name), image.replace('/', ";"), abi));
            }
        }
    }

    for (kind, label) in [("ndk", "Older Android NDK"), ("build-tools", "Older Android build-tools")] {
        let folder = join(&sdk, kind);
        let versions = reader.subfolders(&folder);
        let names: Vec<String> = versions.iter().map(|v| v.name.clone()).collect();
        for version in versions.iter().filter(|v| v.total >= floor && newer_version(&v.name, &names).is_some()) {
            let name = format!("{label}: {}", version.name);
            all.push(row(name, join(&folder, &version.name), format!("{kind};{}", version.name), version));
        }
    }
    all
}

/// `image.sysdir.*` of every virtual device, in lower case with "/". None
/// when a device's settings can't be read.
pub(super) fn used_images(devices: &[String]) -> Option<Vec<String>> {
    let mut used = Vec::new();
    for root in devices {
        for name in paths::names_in(root).iter().filter(|n| n.ends_with(".ini")) {
            let device = settings(&join(root, name))?;
            let value = |key: &str| device.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
            let beside = value("path.rel").and_then(|p| Some(join(paths::parent(root)?, p)));
            let folder = value("path").map(str::to_owned).into_iter().chain(beside);
            let folder: Vec<String> = folder.collect();
            // Deleted, not just out of reach: it uses nothing.
            if folder.iter().all(|f| !paths::exists(f) && paths::parent(f).is_some_and(paths::exists)) {
                continue;
            }
            let config = folder.iter().find_map(|f| settings(&join(f, "config.ini")))?;
            let images = config.into_iter().filter(|(key, _)| key.starts_with("image.sysdir."));
            used.extend(images.map(|(_, path)| path.trim_end_matches('/').to_lowercase()).filter(|p| !p.is_empty()));
        }
    }
    Some(used)
}

/// `key=value` lines; paths with "/".
fn settings(file: &str) -> Option<Vec<(String, String)>> {
    let text = std::fs::read_to_string(paths::native(file)).ok()?;
    let line = |l: &str| l.split_once('=').map(|(k, v)| (k.trim().to_owned(), v.trim().replace('\\', "/")));
    Some(text.lines().filter_map(line).collect())
}

fn sdkmanager(sdk: &str) -> Option<String> {
    let tools = join(sdk, "cmdline-tools");
    let mut versions = paths::names_in(&tools);
    versions.sort_by(|a, b| (b == "latest", b).cmp(&(a == "latest", a)));
    let own = versions.iter().find_map(|v| environment::locate(&format!("{tools}/{v}/bin/sdkmanager"), ""));
    own.or_else(|| environment::find("sdkmanager"))
}
