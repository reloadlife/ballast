use ballast_core::preferences::Preferences;
use ballast_core::reader::Reader;
use ballast_core::scan::{self, IndexTarget};
use ballast_core::suggestions::{self, Suggestion};
use ballast_core::volumes::{self, Disk};
use ballast_core::{Error, Result, index, paths};

use super::{Session, absolute};

/// The startup disk unless told otherwise.
#[derive(clap::Args)]
pub struct Which {
    /// Another drive, by name or path as `disks` lists them
    #[arg(long, value_name = "NAME_OR_PATH")]
    drive: Option<String>,
}

/// Every drive but the startup disk: connected ones, then those with an index.
pub fn all() -> (Vec<Disk>, Vec<volumes::UnsupportedVolume>) {
    let (mounted, unsupported) = volumes::mounted();
    (volumes::disks(mounted, volumes::known(&paths::volumes_dir())), unsupported)
}

pub fn find(asked: &str) -> Result<Disk> {
    let (mut disks, unsupported) = all();
    let error = match volumes::find(&disks, asked) {
        Ok(disk) => {
            let id = disk.id.clone();
            return Ok(disks.swap_remove(disks.iter().position(|d| d.id == id).expect("just found")));
        }
        Err(error) => error,
    };
    match unsupported.into_iter().find(|v| v.path == asked || v.name.eq_ignore_ascii_case(asked)) {
        Some(volume) => Err(Error::other(volume.reason)),
        None => Err(error),
    }
}

/// A typed path; on another drive, one that isn't a full path starts there.
pub fn path_on(disk: Option<&Disk>, typed: &str) -> Result<String> {
    match disk {
        Some(disk) if !std::path::Path::new(typed).is_absolute() && !typed.starts_with('~') => {
            absolute(&paths::join(&disk.path, typed))
        }
        _ => absolute(typed),
    }
}

/// What could be cleaned on the startup disk, or on `disk`.
pub fn suggestions(session: &Session, reader: &Reader, disk: Option<&Disk>, live: bool) -> Result<Vec<Suggestion>> {
    match disk {
        Some(_) => suggestions::current_on_drive(reader, &session.rules),
        None => session.suggestions(reader, live),
    }
}

impl Which {
    pub fn disk(&self) -> Result<Option<Disk>> {
        self.drive.as_deref().map(find).transpose()
    }

    /// The disk's index, and the disk when it isn't the startup one.
    pub fn open(&self) -> Result<(Reader, Option<Disk>)> {
        let Some(disk) = self.disk()? else { return Ok((Reader::startup()?, None)) };
        let index = paths::volume_index(&disk.id).filter(|i| paths::exists(i));
        let index = index.ok_or_else(|| {
            Error::other(format!("{0} hasn't been scanned yet. Run `ballast scan --drive \"{0}\"` first.", disk.name))
        })?;
        // It may be mounted somewhere else than when it was scanned.
        if let Some(volume) = &disk.mounted
            && let Some(target) = IndexTarget::volume(volume.clone(), &Preferences::load()?)
        {
            scan::adopt(&target)?;
        }
        Ok((Reader::new(index::open_existing(&index)?, false), Some(disk)))
    }
}
