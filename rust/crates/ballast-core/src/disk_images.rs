//! Disk images that are open as a drive right now.

use crate::{Error, Result, paths};

/// Their files, or None when the system didn't say: then no image may be
/// taken for closed.
pub fn mounted() -> Option<Vec<String>> {
    #[cfg(target_os = "macos")]
    {
        Some(attached()?.into_iter().map(|(image, _)| image).collect())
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

/// Each mounted image's file and the device to eject.
#[cfg(target_os = "macos")]
fn attached() -> Option<Vec<(String, Option<String>)>> {
    use crate::command::{Run, environment};
    let run = Run::new("/usr/bin/hdiutil", ["info", "-plist"]).environment(environment::diagnostics());
    let output = run.output().ok().filter(|o| o.succeeded())?;
    let images = parse(&output.stdout)?;
    Some(images.into_iter().map(|(image, device)| (paths::canonical(&image), device)).collect())
}

/// `hdiutil info -plist`. The shortest device is the whole image's, not one
/// of its partitions'.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse(info: &[u8]) -> Option<Vec<(String, Option<String>)>> {
    let info = plist::Value::from_reader(std::io::Cursor::new(info)).ok()?;
    let read = |image: &plist::Value| {
        let image = image.as_dictionary()?;
        let parts = image.get("system-entities").and_then(|e| e.as_array()).into_iter().flatten();
        let devices = parts.filter_map(|e| e.as_dictionary()?.get("dev-entry")?.as_string());
        let device = devices.min_by_key(|d| d.len()).map(str::to_owned);
        Some((image.get("image-path")?.as_string()?.to_owned(), device))
    };
    Some(info.as_dictionary()?.get("images")?.as_array()?.iter().filter_map(read).collect())
}

/// Fails where Ballast can't eject images.
pub fn can_eject() -> Result<()> {
    if cfg!(target_os = "macos") {
        return Ok(());
    }
    Err(Error::other("Ballast only ejects disk images on macOS. Here, eject it in your file manager."))
}

/// The device of the mounted image at `path`.
pub fn device(path: &str) -> Result<String> {
    can_eject()?;
    #[cfg(target_os = "macos")]
    let images = attached()
        .ok_or_else(|| Error::other("Couldn't check whether this disk image is mounted. Try again in a moment."))?;
    #[cfg(not(target_os = "macos"))]
    let images: Vec<(String, Option<String>)> = Vec::new();
    let path = paths::canonical(path);
    let found = images.into_iter().find(|(image, _)| *image == path);
    found.and_then(|(_, device)| device).ok_or_else(|| Error::other(format!("{path} isn't mounted.")))
}

/// Like Finder's Eject: refused while something on it is in use.
pub fn eject(device: &str) -> Result<()> {
    use crate::command::{Run, environment};
    can_eject()?;
    let run = Run::new("/usr/bin/hdiutil", ["detach", device])
        .timeout(std::time::Duration::from_secs(120))
        .environment(environment::diagnostics());
    let output = run.output().map_err(|e| Error::other(e.to_string()))?;
    if output.succeeded() {
        return Ok(());
    }
    let detail = output.tail();
    Err(Error::other(if detail.is_empty() { format!("Couldn't eject {device}.") } else { detail }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_ejected_as_a_whole() {
        let info = br#"<plist version="1.0"><dict><key>images</key><array>
            <dict><key>image-path</key><string>/x/a.dmg</string><key>system-entities</key><array>
                <dict><key>dev-entry</key><string>/dev/disk6s1</string></dict>
                <dict><key>dev-entry</key><string>/dev/disk6</string></dict></array></dict>
            <dict><key>image-path</key><string>/x/b.dmg</string></dict></array></dict></plist>"#;
        let expected = [("/x/a.dmg".to_owned(), Some("/dev/disk6".to_owned())), ("/x/b.dmg".to_owned(), None)];
        assert_eq!(parse(info).unwrap(), expected);
        assert_eq!(parse(b"nothing"), None);
        assert!(device("/nowhere/ballast.dmg").is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mounted_image_is_found_and_ejected() {
        use crate::command::Run;
        let dir = tempfile::tempdir().unwrap();
        let image = paths::from_native(&dir.path().join("ballast-test.dmg")).unwrap();
        let hdiutil = |arguments: &[&str]| {
            let output = Run::new("/usr/bin/hdiutil", arguments.iter().copied()).output().unwrap();
            assert!(output.succeeded(), "{arguments:?}: {}", output.tail());
        };
        hdiutil(&["create", "-size", "1m", "-fs", "HFS+", "-volname", "BallastTest", &image]);
        assert!(device(&image).is_err(), "not mounted yet");
        hdiutil(&["attach", "-nobrowse", "-readonly", &image]);
        let found = device(&image).unwrap();
        eject(&found).unwrap();
        assert!(!mounted().unwrap().contains(&paths::canonical(&image)));
    }
}
