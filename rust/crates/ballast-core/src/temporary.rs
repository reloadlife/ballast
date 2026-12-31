//! The folders for temporary files, and whose a file in them is.

use crate::paths;
use crate::system::System;

/// The current user's own temporary folder ($TMPDIR, %TEMP%, or /tmp).
pub fn user_directory() -> String {
    let folder = std::env::temp_dir();
    let folder = paths::from_native(&folder).unwrap_or_else(|| "/tmp".into());
    crate::changelog::trimmed(&paths::canonical(&folder)).to_owned()
}

/// Temporary folders every account can write to.
pub fn shared_roots(system: System) -> &'static [&'static str] {
    match system {
        System::Mac => &["/private/tmp"],
        System::Linux => &["/tmp", "/var/tmp"],
        System::Windows => &[],
    }
}

/// macOS keeps "T", "C" and "X" beside each other in /private/var/folders.
pub fn user_root(user_directory: &str) -> &str {
    paths::parent(user_directory).unwrap_or(user_directory)
}

/// Cursor's agent sandbox redirects build caches here.
pub const CURSOR_SANDBOX_CACHE: &str = "cursor-sandbox-cache";
pub const CURSOR_BUNDLE_ID: &str = "com.todesktop.230313mzl4w4u92";

/// Whether `path` is `cursor-sandbox-cache` in the temporary folder, or
/// inside it.
pub fn is_cursor_sandbox_cache(path: &str, user_directory: &str) -> bool {
    let cache = paths::join(user_directory, CURSOR_SANDBOX_CACHE);
    let path = paths::unaliased(path);
    path == cache || paths::is_inside(&path, &cache)
}

/// Whether a path is inside one Claude Code session's folder:
/// claude-<uid>/<project>/<session>.
pub fn is_claude_session(path: &str, shared: &str) -> bool {
    let Some(rest) = path.strip_prefix(&format!("{shared}/{}/", claude_folder())) else { return false };
    rest.split('/').filter(|p| !p.is_empty()).count() >= 2
}

/// Claude Code's per-user folder in /tmp.
pub fn claude_folder() -> String {
    #[cfg(unix)]
    {
        // SAFETY: takes no arguments and can't fail.
        format!("claude-{}", unsafe { libc::getuid() })
    }
    #[cfg(not(unix))]
    {
        "claude".into()
    }
}

/// Whether this account owns `path` itself, not what a link points to.
pub fn is_owned_by_user(path: &str) -> bool {
    let Ok(info) = std::fs::symlink_metadata(paths::native(path)) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: takes no arguments and can't fail.
        info.uid() == unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        // Temporary folders are per account on Windows.
        let _ = info;
        true
    }
}
