//! One hold at a time on the whole computer, and how the fans were before
//! it. The notes outlive a hold that crashed, so whoever gives the fans
//! back knows what to give them back to.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, Write};

use crate::{Error, Result, paths};

/// Only root can write in these folders, so nobody else can put a link or a
/// file of their own there. /run is empty again after a restart, as the fans
/// are automatic again.
pub const PLACE: &str = if cfg!(target_os = "macos") { "/private/var/db/ballast-fans" } else { "/run/ballast-fans" };

/// Held until dropped by everyone who has it, or until they've all ended.
pub struct HoldLock(File);

fn open(path: &str, create: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(create);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = options.open(paths::native(path))?;
    let about = file.metadata()?;
    #[cfg(unix)]
    let is_ours = {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: takes nothing and can't fail.
        about.uid() == unsafe { libc::geteuid() } && about.nlink() == 1
    };
    #[cfg(not(unix))]
    let is_ours = true;
    if about.is_file() && is_ours { Ok(file) } else { Err(Error::other(format!("{path} isn't Ballast's own file."))) }
}

impl HoldLock {
    pub fn acquire(path: &str) -> Result<Self> {
        let file = open(path, true)?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => {
                Err(Error::other("Another `ballast fans --hold` is running. End that one first."))
            }
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// The same lock for another process, which then keeps it as long.
    pub fn share(&self) -> Result<File> {
        Ok(self.0.try_clone()?)
    }

    pub fn save(&mut self, notes: &[String]) -> Result<()> {
        self.0.set_len(0)?;
        self.0.rewind()?;
        Ok(self.0.write_all(notes.join("\n").as_bytes())?)
    }
}

/// What the hold that runs now, or the last one that crashed, saved.
pub fn notes(path: &str) -> Vec<String> {
    let mut text = String::new();
    if let Ok(mut file) = open(path, false) {
        let _ = file.read_to_string(&mut text);
    }
    text.lines().map(str::to_owned).collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_one_holds_and_its_notes_survive_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fans").to_str().unwrap().to_owned();
        assert!(notes(&path).is_empty() && !std::path::Path::new(&path).exists());
        let mut lock = HoldLock::acquire(&path).unwrap();
        lock.save(&["a longer note".into()]).unwrap();
        lock.save(&["a 5".into(), "b 2".into()]).unwrap();
        assert!(HoldLock::acquire(&path).is_err());
        assert_eq!(notes(&path), ["a 5", "b 2"]);
        let shared = lock.share().unwrap();
        drop(lock);
        assert!(HoldLock::acquire(&path).is_err(), "the guard still has it");
        drop(shared);
        let mut lock = HoldLock::acquire(&path).unwrap();
        assert_eq!(notes(&path), ["a 5", "b 2"], "as after a crash");
        lock.save(&[]).unwrap();
        assert!(notes(&path).is_empty());
    }

    #[test]
    fn links_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (victim, link, second) = (dir.path().join("victim"), dir.path().join("link"), dir.path().join("second"));
        std::fs::write(&victim, "precious").unwrap();
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        std::fs::hard_link(&victim, &second).unwrap();
        for path in [link, second] {
            assert!(HoldLock::acquire(path.to_str().unwrap()).is_err());
        }
        assert_eq!(std::fs::read_to_string(victim).unwrap(), "precious");
    }
}
