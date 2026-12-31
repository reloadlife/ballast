use ballast_core::{Result, disk_images};

use super::{absolute, person};

#[derive(clap::Args)]
pub struct Options {
    /// The disk image's file, as `installers` shows it
    image: String,
}

pub fn run(options: &Options) -> Result<()> {
    disk_images::can_eject()?;
    person::required()?;
    let path = absolute(&options.image)?;
    let device = disk_images::device(&path)?;
    if !person::agrees(&format!("Eject {path}?"))? {
        println!("Nothing was changed.");
        return Ok(());
    }
    disk_images::eject(&device)?;
    println!("Ejected.");
    Ok(())
}
