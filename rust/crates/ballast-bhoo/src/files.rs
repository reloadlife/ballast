//! Shows a file or folder where it is, in the system's file manager, and a
//! page in the browser.

use std::io;
use std::path::Path;
use std::process::Command;

/// Starts a program of the system's, so never on the UI thread.
#[cfg(windows)]
pub fn show(path: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    // Explorer reads its command line its own way: the quotes go around the
    // path only. No Windows path has a quote in it.
    let select = format!("/select,\"{}\"", path.display());
    Command::new("explorer.exe").raw_arg(select).spawn().map(|_| ())
}

#[cfg(not(windows))]
pub fn show(path: &Path) -> io::Result<()> {
    let run = |command: &mut Command| {
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        command.status().is_ok_and(|status| status.success())
    };
    // Every large desktop's file manager answers to this, and selects it.
    let asked = run(Command::new("dbus-send").args([
        "--session",
        "--print-reply",
        "--dest=org.freedesktop.FileManager1",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1.ShowItems",
        &format!("array:string:{}", address(path)),
        "string:",
    ]));
    let folder = path.parent().unwrap_or(path);
    if asked || run(Command::new("xdg-open").arg(folder)) {
        return Ok(());
    }
    Err(io::Error::other("No file manager answered."))
}

/// Opens an `https://` page. The same rule: never on the UI thread.
pub fn browse(page: &str) -> io::Result<()> {
    #[cfg(windows)]
    let mut command = Command::new("rundll32.exe");
    #[cfg(windows)]
    command.arg("url.dll,FileProtocolHandler");
    #[cfg(not(windows))]
    let mut command = Command::new("xdg-open");
    let quiet = std::process::Stdio::null;
    let status = command.arg(page).stdin(quiet()).stdout(quiet()).stderr(quiet()).status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other("No browser answered.")) }
}

/// The path as a `file://` address. Commas too are written as numbers, since
/// `dbus-send` takes them for the next item.
#[cfg(not(windows))]
fn address(path: &Path) -> String {
    use std::fmt::Write;
    use std::os::unix::ffi::OsStrExt;
    let mut text = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            text.push(byte.into());
        } else {
            let _ = write!(text, "%{byte:02X}");
        }
    }
    text
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn any_name_fits_in_an_address() {
        let path = Path::new("/home/me/a, b/50%/é.txt");
        assert_eq!(address(path), "file:///home/me/a%2C%20b/50%25/%C3%A9.txt");
    }
}
