//! Where things are, and the one spelling of a path Ballast uses.
//!
//! Paths inside Ballast are strings with `/` between components on every
//! system. An *index path* is what the index stores: on macOS it starts at
//! the data volume ("/System/Volumes/Data/Users/x"). A *display path* is the
//! same place as people write it ("/Users/x").

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::system::System;

/// The root of the startup disk's index.
///
/// macOS: the writable APFS data volume. /Users, /Applications, /Library and
/// /opt are firmlinks into it, so walking it (not "/") counts everything once.
pub fn volume_root() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "/System/Volumes/Data"
    }
    #[cfg(windows)]
    {
        static ROOT: OnceLock<String> = OnceLock::new();
        ROOT.get_or_init(|| {
            let drive = std::env::var("SystemDrive").unwrap_or_default();
            if drive.len() == 2 && drive.ends_with(':') { format!("{drive}/") } else { "C:/".into() }
        })
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        "/"
    }
}

/// The current user's home folder, as a display path.
pub fn home() -> &'static str {
    static HOME: OnceLock<String> = OnceLock::new();
    HOME.get_or_init(|| {
        let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let home = std::env::var(variable).ok().filter(|h| !h.is_empty());
        let home = home.or_else(crate::platform::home_from_user_database).unwrap_or_else(|| "/".into());
        let home = normalize_separators(&home).into_owned();
        if home.len() > 1 { home.trim_end_matches('/').to_owned() } else { home }
    })
}

/// Ballast's own folder. On macOS it's the app's, so the command line and
/// the app share one index, one set of rules and one cleanup history.
/// `BALLAST_DATA_DIR` moves it, for tests and trials.
pub fn support_dir() -> &'static str {
    static DIR: OnceLock<String> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(dir) = std::env::var("BALLAST_DATA_DIR").ok().filter(|d| !d.is_empty()) {
            return normalize_separators(&dir).into_owned();
        }
        default_support_dir()
    })
}

/// Where it is unless `BALLAST_DATA_DIR` moves it.
fn default_support_dir() -> String {
    let variable = if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_DATA_HOME" };
    let base = std::env::var(variable).ok().filter(|d| Path::new(d).is_absolute());
    match base.filter(|_| !cfg!(target_os = "macos")) {
        Some(base) => join(&normalize_separators(&base), if cfg!(windows) { "Ballast" } else { "ballast" }),
        None => support_dir_in(home()),
    }
}

fn support_dir_in(home: &str) -> String {
    let folder = match System::CURRENT {
        System::Mac => "Library/Application Support/Ballast",
        System::Windows => "AppData/Local/Ballast",
        System::Linux => ".local/share/ballast",
    };
    join(home, folder)
}

/// Where the files are that say what may be cleaned: protected folders and
/// auto-clean's rules. Unlike the rest, `XDG_DATA_HOME` and `LOCALAPPDATA`
/// don't move them, or running Ballast with another value would lift every
/// protection.
pub fn settings_dir() -> String {
    if std::env::var("BALLAST_DATA_DIR").is_ok_and(|d| !d.is_empty()) {
        support_dir().to_owned()
    } else {
        support_dir_in(home())
    }
}

/// The same for the account that's running this, whatever its environment
/// says. None when the system doesn't know a home folder for it.
pub fn account_settings_dir() -> Option<String> {
    let home = crate::platform::home_from_user_database()?;
    let home = normalize_separators(&home).into_owned();
    Some(support_dir_in(if home.len() > 1 { home.trim_end_matches('/') } else { &home }))
}

/// Whether this runs on somebody's own settings, not on a trial's.
pub fn uses_account_settings() -> bool {
    account_settings_dir().is_some_and(|dir| dir == settings_dir())
}

pub fn index() -> String {
    join(support_dir(), "index.sqlite")
}
/// Folder sizes over time; outside the index, which a full scan replaces.
pub fn growth() -> String {
    join(support_dir(), "growth.sqlite")
}
pub fn monitor_history() -> String {
    join(support_dir(), "monitor-history.sqlite")
}
/// Other volumes' indexes, one folder per volume identifier.
pub fn volumes_dir() -> String {
    join(support_dir(), "volumes")
}
/// Where background runs log.
pub fn logs_dir() -> String {
    if cfg!(target_os = "macos") { format!("{}/Library/Logs/Ballast", home()) } else { join(support_dir(), "logs") }
}

/// "…/volumes/<id>", or None when `id` isn't an identifier: it becomes a
/// folder name, so nothing else may get through. The canonical form is a
/// UUID in upper case, or the 8 or 16 hex digits FAT, exFAT and NTFS use.
pub fn volume_dir(id: &str, directory: &str) -> Option<String> {
    canonical_volume_id(id).map(|id| join(directory, &id))
}

pub fn canonical_volume_id(id: &str) -> Option<String> {
    let hex = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
    let parts: Vec<&str> = id.split('-').collect();
    let lengths: Vec<usize> = parts.iter().map(|p| p.len()).collect();
    let known = matches!(lengths.as_slice(), [8, 4, 4, 4, 12] | [4, 4] | [8] | [16]);
    (known && parts.iter().all(|p| hex(p))).then(|| id.to_ascii_uppercase())
}

pub fn volume_index(id: &str) -> Option<String> {
    volume_dir(id, &volumes_dir()).map(|d| join(&d, "index.sqlite"))
}

/// Index path → display path: "/System/Volumes/Data/Users/x" → "/Users/x".
pub fn display(path: &str) -> String {
    if cfg!(target_os = "macos") {
        if path == volume_root() {
            return "/".into();
        }
        if is_inside(path, volume_root()) {
            return path[volume_root().len()..].to_owned();
        }
    }
    path.to_owned()
}

/// Display path → index path: "/Users/x" → "/System/Volumes/Data/Users/x".
pub fn on_volume(path: &str) -> String {
    if cfg!(target_os = "macos") {
        let root = volume_root();
        if path == root || is_inside(path, root) {
            return path.to_owned();
        }
        return if path == "/" { root.to_owned() } else { format!("{root}{path}") };
    }
    path.to_owned()
}

/// `name` inside `folder`, without doubling the slash of a root ("/", "C:/").
pub fn join(folder: &str, name: &str) -> String {
    let mut path = String::with_capacity(folder.len() + name.len() + 1);
    path.push_str(folder);
    if !folder.ends_with('/') {
        path.push('/');
    }
    path.push_str(name);
    path
}

/// Strictly inside `folder`: "/a/b" is in "/a", "/ab" and "/a" aren't.
pub fn is_inside(path: &str, folder: &str) -> bool {
    match path.strip_prefix(folder) {
        Some(rest) => !rest.is_empty() && (folder.ends_with('/') || rest.starts_with('/')),
        None => false,
    }
}

/// The folder holding `path`; None for a root.
pub fn parent(path: &str) -> Option<&str> {
    let slash = path.rfind('/')?;
    let is_root = slash == 0 || (slash == 2 && path.as_bytes()[1] == b':');
    if slash + 1 == path.len() {
        return None;
    }
    Some(if is_root { &path[..=slash] } else { &path[..slash] })
}

/// The last component, or the whole path for a root.
pub fn name(path: &str) -> &str {
    match path.rfind('/') {
        Some(slash) if slash + 1 < path.len() => &path[slash + 1..],
        _ => path,
    }
}

/// `\` becomes `/` on Windows, where both separate folders. Elsewhere a
/// backslash is an ordinary character in a name and stays.
pub fn normalize_separators(path: &str) -> Cow<'_, str> {
    if cfg!(windows) && path.contains('\\') { Cow::Owned(path.replace('\\', "/")) } else { Cow::Borrowed(path) }
}

/// A path as the system's own calls want it. Windows needs the `\\?\` form
/// for anything past 260 characters, which `node_modules` reaches easily.
pub fn native(path: &str) -> PathBuf {
    if cfg!(windows) {
        let bytes = path.as_bytes();
        if bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'/' {
            return PathBuf::from(format!(r"\\?\{}", path.replace('/', "\\")));
        }
    }
    PathBuf::from(path)
}

/// A system path as Ballast writes it. None when it isn't valid Unicode.
pub fn from_native(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let text = if cfg!(windows) { text.strip_prefix(r"\\?\").unwrap_or(text) } else { text };
    Some(normalize_separators(text).into_owned())
}

/// The index stores names as text. One that isn't valid Unicode is stored
/// with U+FFFD in it, and may then spell a *different* file's name: such a
/// path can be shown, but must never be acted on.
pub fn is_exact(path: &str) -> bool {
    !path.contains('\u{FFFD}')
}

/// Symlinks resolved, in one spelling. A path that doesn't exist resolves as
/// far as it does. macOS: /var, /tmp and /etc are always "/private/…".
pub fn canonical(path: &str) -> String {
    let mut existing = path.to_owned();
    let mut rest: Vec<String> = Vec::new();
    let resolved = loop {
        if let Some(found) = std::fs::canonicalize(native(&existing)).ok().and_then(|p| from_native(&p)) {
            break found;
        }
        let Some(folder) = parent(&existing).map(str::to_owned) else { break existing };
        rest.push(name(&existing).to_owned());
        existing = folder;
    };
    let mut resolved = display(&resolved);
    for part in rest.iter().rev() {
        match part.as_str() {
            "." | "" => {}
            ".." => resolved = parent(&resolved).unwrap_or("/").to_owned(),
            part => resolved = join(&resolved, part),
        }
    }
    if cfg!(target_os = "macos") { unaliased(&resolved).into_owned() } else { resolved }
}

/// macOS: "/var", "/tmp" and "/etc" as the "/private/…" they link to, with
/// no other link followed and no trailing slash.
pub fn unaliased(path: &str) -> Cow<'_, str> {
    let path = crate::changelog::trimmed(path);
    if ["/var", "/tmp", "/etc"].iter().any(|alias| path == *alias || is_inside(path, alias)) {
        Cow::Owned(format!("/private{path}"))
    } else {
        Cow::Borrowed(path)
    }
}

/// "dmg" for "Setup.DMG"; empty when there is none.
pub fn extension(path: &str) -> String {
    let name = name(path);
    match name.rfind('.') {
        Some(dot) if dot > 0 => name[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn exists(path: &str) -> bool {
    native(path).exists()
}

/// The names in a folder that are valid Unicode; empty when it can't be read.
pub fn names_in(folder: &str) -> Vec<String> {
    let entries = std::fs::read_dir(native(folder)).into_iter().flatten().flatten();
    entries.filter_map(|e| e.file_name().into_string().ok()).collect()
}

/// "~/projects" for "/Users/me/projects".
pub fn abbreviated(path: &str) -> String {
    if path == home() {
        "~".into()
    } else if is_inside(path, home()) {
        format!("~{}", &path[home().len()..])
    } else {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_and_splits_at_roots() {
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/a", "b"), "/a/b");
        assert_eq!(join("C:/", "a"), "C:/a");
        assert_eq!(parent("/a/b"), Some("/a"));
        assert_eq!(parent("/a"), Some("/"));
        assert_eq!(parent("/"), None);
        assert_eq!(parent("C:/a"), Some("C:/"));
        assert_eq!(parent("C:/"), None);
        assert!(is_inside("/a", "/") && is_inside("/a/b", "/a") && !is_inside("/ab", "/a") && !is_inside("/a", "/a"));
        assert_eq!((name("/a/b"), name("/")), ("b", "/"));
    }

    #[test]
    fn volume_folders_only_take_identifiers() {
        let uuid = "1b4e28ba-2fa1-11d2-883f-0016d3cca427";
        assert_eq!(volume_dir(uuid, "/v").unwrap(), format!("/v/{}", uuid.to_uppercase()));
        assert_eq!(volume_dir("12AB-34cd", "/v").as_deref(), Some("/v/12AB-34CD"));
        for bad in ["..", "../x", "", "/etc", "1b4e28ba-2fa1-11d2-883f-0016d3cca42/"] {
            assert_eq!(volume_dir(bad, "/v"), None, "{bad}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn index_and_display_paths_convert_both_ways() {
        assert_eq!(on_volume("/Users/x"), "/System/Volumes/Data/Users/x");
        assert_eq!(display("/System/Volumes/Data/Users/x"), "/Users/x");
        assert_eq!((on_volume("/").as_str(), display("/System/Volumes/Data").as_str()), ("/System/Volumes/Data", "/"));
        assert_eq!(canonical("/tmp/ballast-none/x"), "/private/tmp/ballast-none/x");
    }

    #[cfg(unix)]
    #[test]
    fn canonical_follows_links_and_keeps_what_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path().to_str().unwrap());
        std::fs::create_dir(format!("{root}/real")).unwrap();
        std::os::unix::fs::symlink(format!("{root}/real"), format!("{root}/link")).unwrap();
        assert_eq!(canonical(&format!("{root}/link/gone/deep")), format!("{root}/real/gone/deep"));
    }
}
