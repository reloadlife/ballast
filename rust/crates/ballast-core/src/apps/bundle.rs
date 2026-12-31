//! macOS app bundles, as read from disk. Only files are read, so this works
//! (and is tested) on every system.

use crate::paths::{self, join};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AppBundle {
    pub path: String,
    /// File name without ".app", the name Finder shows.
    pub name: String,
    pub id: String,
    /// App groups it declares in its signature, for matching group containers.
    pub groups: Vec<String>,
}

/// Why Ballast can't move an app to the Trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    /// Owned by root, as .pkg installers and the App Store leave apps.
    Admin,
    /// macOS App Management: only apps allowed in Privacy & Security may
    /// change apps signed by someone else.
    AppManagement,
}

pub(crate) fn plist(path: &str) -> Option<plist::Dictionary> {
    plist::Value::from_file(paths::native(path)).ok()?.into_dictionary()
}

impl AppBundle {
    /// `groups` reads the code signature too, which takes longer.
    pub fn read(path: &str, groups: bool) -> Option<Self> {
        let info = plist(&join(path, "Contents/Info.plist"))?;
        let id = info.get("CFBundleIdentifier")?.as_string().filter(|id| !id.is_empty())?.to_owned();
        let name = paths::name(path);
        let name = name.strip_suffix(".app").unwrap_or(name).to_owned();
        #[cfg(target_os = "macos")]
        let groups = if groups { super::macos::app_groups(path) } else { Vec::new() };
        #[cfg(not(target_os = "macos"))]
        let groups = {
            let _ = groups;
            Vec::new()
        };
        Some(Self { path: path.to_owned(), name, id, groups })
    }

    /// Bought from the Mac App Store, so it can be downloaded again there.
    pub fn from_app_store(&self) -> bool {
        paths::exists(&join(&self.path, "Contents/_MASReceipt"))
    }

    /// Helpers, login items or system extensions that outlive the app in the
    /// Trash; its own uninstaller knows how to remove them.
    pub fn installs_system_components(&self) -> bool {
        ["SystemExtensions", "LaunchServices", "LoginItems"]
            .iter()
            .any(|f| !paths::names_in(&format!("{}/Contents/Library/{f}", self.path)).is_empty())
    }

    /// Why it can't be moved to the Trash, if it can't: that takes write
    /// access to where it is and to the folder itself.
    pub fn lock(&self) -> Option<Lock> {
        #[cfg(unix)]
        {
            let writable = |path: &str| -> Result<(), i32> {
                let path = std::ffi::CString::new(path).map_err(|_| libc::EINVAL)?;
                // SAFETY: NUL-terminated.
                if unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0 {
                    return Ok(());
                }
                Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
            };
            if writable(paths::parent(&self.path)?).is_err() {
                return Some(Lock::Admin);
            }
            match writable(&self.path) {
                Ok(()) => None,
                Err(libc::EPERM) => Some(Lock::AppManagement),
                Err(_) => Some(Lock::Admin),
            }
        }
        #[cfg(not(unix))]
        {
            None
        }
    }
}

/// Every app bundle in `roots` and their subfolders (Utilities, vendor
/// folders), except links: /Applications/Safari.app points into the sealed
/// system volume.
pub fn bundles(roots: &[String], groups: bool) -> Vec<AppBundle> {
    fn add(folder: &str, depth: usize, groups: bool, found: &mut Vec<AppBundle>) {
        let mut names = paths::names_in(folder);
        names.sort();
        for name in names.iter().filter(|n| !n.starts_with('.')) {
            let path = join(folder, name);
            if !std::fs::symlink_metadata(paths::native(&path)).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            if name.ends_with(".app") {
                found.extend(AppBundle::read(&path, groups));
            } else if depth > 0 {
                add(&path, depth - 1, groups, found);
            }
        }
    }
    let mut found = Vec::new();
    for root in roots {
        add(root, 1, groups, &mut found);
    }
    found
}
