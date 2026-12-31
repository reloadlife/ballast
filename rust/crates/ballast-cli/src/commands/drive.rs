use ballast_core::preferences::Preferences;
use ballast_core::reader::Reader;
use ballast_core::scan::{self, IndexTarget};
use ballast_core::volumes::{self, Disk};
use ballast_core::{Error, Result, index, paths};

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
