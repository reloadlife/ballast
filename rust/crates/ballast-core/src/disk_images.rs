//! Disk images that are open as a drive right now.

use crate::paths;

/// Their files, or None when the system didn't say: then no image may be
/// taken for closed.
pub fn mounted() -> Option<Vec<String>> {
    #[cfg(target_os = "macos")]
    {
        use crate::command::{Run, environment};
        let output =
            Run::new("/usr/bin/hdiutil", ["info", "-plist"]).environment(environment::diagnostics()).output().ok()?;
        let info =
            plist::Value::from_reader(std::io::Cursor::new(&output.stdout)).ok().filter(|_| output.succeeded())?;
        let images = info.as_dictionary()?.get("images").and_then(|i| i.as_array())?;
        let path = |image: &plist::Value| image.as_dictionary()?.get("image-path")?.as_string().map(paths::canonical);
        Some(images.iter().filter_map(path).collect())
    }
    #[cfg(target_os = "linux")]
    {
        let loops = paths::names_in("/sys/block").into_iter().filter(|n| n.starts_with("loop"));
        let file = |name: String| std::fs::read_to_string(format!("/sys/block/{name}/loop/backing_file")).ok();
        Some(loops.filter_map(file).map(|f| paths::canonical(f.trim_end())).collect())
    }
    #[cfg(windows)]
    {
        // Windows keeps a mounted image open, so moving it fails by itself.
        Some(Vec::new())
    }
}

pub fn is_image(path: &str) -> bool {
    matches!(paths::extension(path).as_str(), "dmg" | "iso" | "img" | "sparseimage" | "sparsebundle")
}
