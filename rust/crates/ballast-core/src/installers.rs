//! Installers and disk images in the folders downloads end up in. The index
//! lists folders and only the biggest files, so these few folders are read.

use std::io::{Read, Seek, SeekFrom};

use serde::Serialize;

use crate::catalog::CleanAction;
use crate::cleaner::PlanItem;
use crate::reader::Reader;
use crate::safety::{Rules, library_bundle};
use crate::system::System;
use crate::{disk_images, paths, walker};

pub const FLOOR: i64 = 10 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installer {
    pub path: String,
    pub bytes: i64,
    /// Unix seconds it was made here, so usually downloaded; 0 when unknown.
    pub added: i64,
    /// An installed app the file is named after ("Firefox 130.0.dmg").
    pub installed_app: Option<String>,
    /// Open as a drive right now: eject it first. None when the system
    /// didn't say.
    pub mounted: Option<bool>,
}

impl Installer {
    pub fn item(&self, rules: &Rules) -> PlanItem {
        PlanItem::assess(paths::name(&self.path), &self.path, self.bytes, CleanAction::Remove, rules)
    }
}

fn extensions(system: System) -> &'static [&'static str] {
    match system {
        System::Mac => &["dmg", "pkg", "mpkg", "xip"],
        System::Linux => &["deb", "rpm"],
        System::Windows => &["msi", "msix", "msixbundle", "appx", "appxbundle"],
    }
}

pub fn folders(home: &str) -> Vec<String> {
    ["Downloads", "Desktop", "Documents"].map(|f| paths::join(home, f)).into()
}

/// Installers in `folders` and the folders directly in them, biggest first.
/// `apps` are the installed apps' names. With an index, folders it knows to
/// be too small to hold one aren't opened.
pub fn scan(folders: &[String], apps: &[String], system: System, reader: Option<&Reader>) -> Vec<Installer> {
    let mut found = Vec::new();
    for folder in folders {
        visit(folder, 1, apps, system, reader, &mut found);
    }
    // Asking takes a moment, so only when there's an image to ask about.
    if found.iter().any(|i: &Installer| disk_images::is_image(&i.path)) {
        let mounted = disk_images::mounted();
        for installer in found.iter_mut().filter(|i| disk_images::is_image(&i.path)) {
            installer.mounted = mounted.as_ref().map(|m| m.contains(&paths::canonical(&installer.path)));
        }
    }
    found.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    found
}

fn visit(
    folder: &str,
    depth: usize,
    apps: &[String],
    system: System,
    reader: Option<&Reader>,
    found: &mut Vec<Installer>,
) {
    let mut names = paths::names_in(folder);
    names.sort();
    for name in names.iter().filter(|n| !n.starts_with('.')) {
        let path = paths::join(folder, name);
        let Ok(info) = std::fs::symlink_metadata(paths::native(&path)) else { continue };
        let is_installer = extensions(system).contains(&paths::extension(name).as_str());
        let indexed = || reader.and_then(|r| r.size(&path));
        let bytes = if info.is_dir() {
            if !is_installer {
                if depth > 0 && !is_package(name) && indexed().is_none_or(|b| b >= FLOOR) {
                    visit(&path, depth - 1, apps, system, reader, found);
                }
                continue;
            }
            // Old installers are folders.
            indexed().or_else(|| walker::measure(&path))
        } else if info.is_file() {
            walker::measure(&path)
        } else {
            continue;
        };
        let bytes = bytes.unwrap_or(0);
        if !qualifies(&path, bytes, system) {
            continue;
        }
        let time = info.created().or_else(|_| info.modified()).ok();
        let added = time.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs() as i64);
        let installed_app = installed_app(name, apps).map(str::to_owned);
        found.push(Installer { path, bytes, added, installed_app, mounted: Some(false) });
    }
}

/// Folders the file manager shows as one thing.
fn is_package(name: &str) -> bool {
    const PACKAGES: [&str; 14] = [
        "app",
        "bundle",
        "framework",
        "plugin",
        "kext",
        "xcodeproj",
        "xcworkspace",
        "xcarchive",
        "playground",
        "rtfd",
        "pages",
        "numbers",
        "key",
        "sparsebundle",
    ];
    PACKAGES.contains(&paths::extension(name).as_str()) || library_bundle(name).is_some()
}

/// Whether a file of this name and size counts. "Setup.zip" alone is too
/// fuzzy to call, so a zip only counts with an app at its top.
pub fn qualifies(path: &str, bytes: i64, system: System) -> bool {
    if bytes < FLOOR {
        return false;
    }
    match paths::extension(path).as_str() {
        "zip" => system == System::Mac && zip_has_app(path),
        "exe" => {
            let name = paths::name(path).to_lowercase();
            system == System::Windows && ["setup", "install"].iter().any(|w| name.contains(w))
        }
        extension => extensions(system).contains(&extension),
    }
}

/// Looks through a zip's list of contents, at its end, for something inside
/// a "Something.app/" at the top. Zip64 archives aren't read, so don't count.
pub fn zip_has_app(path: &str) -> bool {
    has_app(path).unwrap_or(false)
}

fn has_app(path: &str) -> Option<bool> {
    const END: &[u8] = b"PK\x05\x06";
    const ENTRY: &[u8] = b"PK\x01\x02";
    let mut file = std::fs::File::open(paths::native(path)).ok()?;
    let size = file.metadata().ok()?.len();
    let mut read = |offset: u64, count: u64| {
        let mut bytes = vec![0; usize::try_from(count).ok()?];
        file.seek(SeekFrom::Start(offset)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    };
    let short = |bytes: &[u8], at: usize| Some(u64::from(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)));
    let long = |bytes: &[u8], at: usize| Some(u64::from(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)));

    // The end record is 22 bytes and a comment of up to 64 KB.
    let tail = read(size.saturating_sub(22 + 0xFFFF), size.min(22 + 0xFFFF))?;
    let end = (0..=tail.len().checked_sub(22)?).rev().find(|at| tail[*at..].starts_with(END))?;
    let (count, length, offset) = (short(&tail, end + 10)?, long(&tail, end + 12)?, long(&tail, end + 16)?);
    let is_zip64 = count == 0xFFFF || length == 0xFFFF_FFFF || offset == 0xFFFF_FFFF;
    if is_zip64 || offset + length > size || length >= 64 << 20 {
        return None;
    }
    let list = read(offset, length)?;
    let mut at = 0;
    for _ in 0..count {
        if !list.get(at..)?.starts_with(ENTRY) {
            return None;
        }
        let name = short(&list, at + 28)? as usize;
        let more = short(&list, at + 30)? + short(&list, at + 32)?;
        let text = String::from_utf8_lossy(list.get(at + 46..at + 46 + name)?);
        if text.split_once('/').is_some_and(|(top, _)| top.to_lowercase().ends_with(".app")) {
            return Some(true);
        }
        at += 46 + name + more as usize;
    }
    Some(false)
}

/// The installed app a file is named after: "Firefox 130.0.dmg" names
/// Firefox, "Slacker.dmg" doesn't name Slack. The longest name wins.
pub fn installed_app<'a>(file: &str, apps: &'a [String]) -> Option<&'a str> {
    let file = file.to_lowercase();
    let names = |app: &&String| {
        app.chars().count() >= 3
            && file.strip_prefix(&app.to_lowercase()).is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
    };
    apps.iter().filter(names).max_by_key(|a| a.chars().count()).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_counts_as_an_installer() {
        for (system, yes, no) in [
            (
                System::Mac,
                &["Foo.dmg", "Foo.PKG", "Foo.mpkg", "Xcode_26.xip"][..],
                &["Foo.iso", "Foo.app", "x.txt", "Foo"][..],
            ),
            (System::Linux, &["code_1.96_amd64.deb", "x.rpm"], &["x.iso", "x.dmg", "x.exe"]),
            (System::Windows, &["Slack.msi", "Firefox Setup 130.exe", "x.msix"], &["game.exe", "x.deb"]),
        ] {
            for name in yes {
                assert!(qualifies(&format!("/x/{name}"), FLOOR, system), "{name}");
                assert!(!qualifies(&format!("/x/{name}"), FLOOR - 1, system), "{name} is too small");
            }
            for name in no {
                assert!(!qualifies(&format!("/x/{name}"), FLOOR * 10, system), "{name}");
            }
        }
    }

    /// A zip of empty files: only its list of contents.
    fn zip(names: &[&str]) -> Vec<u8> {
        let mut list = Vec::new();
        for name in names {
            let mut entry = vec![0u8; 46];
            entry[..4].copy_from_slice(b"PK\x01\x02");
            entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            entry.extend(name.as_bytes());
            list.extend(entry);
        }
        let mut end = vec![0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        end[10..12].copy_from_slice(&(names.len() as u16).to_le_bytes());
        end[12..16].copy_from_slice(&(list.len() as u32).to_le_bytes());
        [list, end].concat()
    }

    #[test]
    fn zips_count_only_with_an_app_at_the_top() {
        let dir = tempfile::tempdir().unwrap();
        let file = paths::from_native(&dir.path().join("x.zip")).unwrap();
        for (bytes, expected) in [
            (zip(&["readme.txt", "Foo.app/Contents/Info.plist"]), true),
            (zip(&["docs/Foo.app/Contents/Info.plist"]), false),
            (zip(&["docs/readme.txt", "setup.sh"]), false),
            (zip(&["Foo.app"]), false),
            (vec![7; 4096], false),
            (vec![7; 10], false),
            (zip(&["Foo.app/x"])[..30].to_vec(), false),
        ] {
            std::fs::write(&file, &bytes).unwrap();
            assert_eq!(zip_has_app(&file), expected);
        }
    }

    #[test]
    fn a_name_has_to_start_with_the_app() {
        let apps = ["Firefox", "Slack", "VLC", "Visual Studio Code", "Visual", "Go"].map(String::from);
        for (file, app) in [
            ("Firefox 130.0.dmg", Some("Firefox")),
            ("vlc-3.0.21-arm64.dmg", Some("VLC")),
            ("Visual Studio Code.zip", Some("Visual Studio Code")),
            ("Slacker.dmg", None),
            ("Setup.pkg", None),
            ("Go 1.23.pkg", None),
        ] {
            assert_eq!(installed_app(file, &apps), app, "{file}");
        }
    }

    #[test]
    fn looks_two_levels_deep_and_not_into_packages() {
        let big = FLOOR as usize + 1;
        let disk = crate::suggestions::tests::Disk::new(&[
            ("Downloads/Firefox 130.dmg", big),
            ("Downloads/sub/Tool.pkg", big),
            ("Downloads/sub/deeper/Too Deep.dmg", 10),
            ("Downloads/Foo.app/Contents/Inside.dmg", 10),
            ("Downloads/tiny.dmg", 1024),
        ]);
        let folders = folders(&disk.root);
        let reader = disk.reader();
        for reader in [None, Some(&reader)] {
            let found = scan(&folders, &["Firefox".into()], System::Mac, reader);
            let names: Vec<(&str, Option<&str>)> =
                found.iter().map(|i| (paths::name(&i.path), i.installed_app.as_deref())).collect();
            assert_eq!(names, [("Firefox 130.dmg", Some("Firefox")), ("Tool.pkg", None)]);
            assert!(found.iter().all(|i| i.added > 0 && i.mounted != Some(true)));
        }
    }

    #[test]
    fn a_download_is_safe_to_clean() {
        let path = "/Users/me/Downloads/Foo.dmg".to_owned();
        let installer = Installer { path, bytes: FLOOR, added: 0, installed_app: None, mounted: Some(false) };
        let item = installer.item(&Rules::new(System::Mac, "/Users/me", Default::default(), &[]));
        assert!(item.is_ready() && item.safety.reason.contains("download it again"));
    }
}
