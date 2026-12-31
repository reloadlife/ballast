//! Phones on Linux, through GVfs: the part of the desktop that file managers
//! use for them. It reads iPhones and cameras with libgphoto2 and Android
//! with libmtp, and as only one program can hold a phone at a time, going
//! through it works beside an open file manager.
//!
//! Its `gio` command is run, and its mounted folder is left alone on
//! purpose: opening a photo there loads the whole file into memory, a video
//! of 4 GB too, while `gio copy` streams it to the file. What's connected
//! comes from the kernel's list of USB devices, so with no phone there,
//! nothing is started.

use std::time::Duration;

use super::cable::{CablePhone, Closed, Entry, Kind, Source};
use crate::command::{CommandError, Output, Run, environment};
use crate::sync::CancelFlag;
use crate::{Error, Result, paths};

const ATTRIBUTES: &str = "standard::type,standard::size,time::modified,access::can-delete,id::file";
const MISSING: &str = "Reading phones needs GVfs. Install gvfs-backends on Debian and Ubuntu, gvfs-gphoto2 and gvfs-mtp on Fedora and \
     Arch, or gvfs-backend-gphoto and gvfs-backend-mtp on openSUSE, plug the phone in again and try once more.";

/// Phones on a cable now. Nothing is asked of them yet.
pub fn connected() -> Result<Vec<CablePhone>> {
    // Another folder is for trials, as `BALLAST_DATA_DIR` is.
    let devices = std::env::var("BALLAST_USB_DEVICES").unwrap_or_else(|_| "/sys/bus/usb/devices".into());
    let plugged = plugged(&devices);
    if plugged.is_empty() {
        return Ok(Vec::new());
    }
    let volumes = match gio(&["mount", "-li"], Duration::from_secs(30), &CancelFlag::new()) {
        Ok(output) => volumes(&output.text()),
        // Opening the phone says so.
        Err(Error::Other(_)) => Vec::new(),
        Err(error) => return Err(error),
    };
    Ok(plugged.into_iter().map(|usb| phone(usb, &volumes)).collect())
}

fn phone(usb: Usb, volumes: &[Volume]) -> CablePhone {
    // One volume for each card, all on the same device.
    let volume = volumes.iter().find(|v| v.device == format!("/dev/bus/usb/{:03}/{:03}", usb.bus, usb.number));
    // A phone that was locked when it was plugged in has no volume.
    let unnamed =
        || format!("{}://[usb:{:03},{:03}]/", if usb.is_mtp { "mtp" } else { "gphoto2" }, usb.bus, usb.number);
    let root = volume.map_or_else(unnamed, |v| top(&v.root).to_owned());
    let kind = match () {
        () if usb.is_apple => Kind::Apple,
        () if root.starts_with("mtp:") => Kind::Android,
        () => Kind::Camera,
    };
    let is_mounted = volumes.iter().any(|v| v.is_mounted && top(&v.root) == root);
    let name = volume.map_or(usb.name, |v| v.name.clone());
    CablePhone::new(name.clone(), kind, Box::new(Mount { name, root, is_mounted, is_ours: false }))
}

/// A phone or camera as the kernel lists it.
#[derive(Debug, PartialEq)]
struct Usb {
    bus: u32,
    number: u32,
    name: String,
    is_apple: bool,
    is_mtp: bool,
}

/// Devices with an interface for photos: USB's own camera class, or one
/// called "MTP", which is how Android says it.
fn plugged(devices: &str) -> Vec<Usb> {
    let text = |folder: &str, name: &str| {
        let text = std::fs::read(paths::native(&paths::join(folder, name))).unwrap_or_default();
        String::from_utf8_lossy(&text).trim().to_owned()
    };
    let mut found: Vec<Usb> = Vec::new();
    // "1-2:1.0" is an interface of the device "1-2".
    for interface in paths::names_in(devices) {
        let Some((device, _)) = interface.split_once(':') else { continue };
        let folder = paths::join(devices, &interface);
        let class = ["bInterfaceClass", "bInterfaceSubClass", "bInterfaceProtocol"].map(|n| text(&folder, n));
        let is_mtp = text(&folder, "interface") == "MTP";
        if !is_mtp && class != ["06", "01", "01"] {
            continue;
        }
        let device = paths::join(devices, device);
        let (Ok(bus), Ok(number)) = (text(&device, "busnum").parse(), text(&device, "devnum").parse()) else {
            continue;
        };
        if found.iter().any(|f| (f.bus, f.number) == (bus, number)) {
            continue;
        }
        let is_apple = text(&device, "idVendor") == "05ac";
        found.push(Usb { bus, number, name: text(&device, "product"), is_apple, is_mtp });
    }
    found.sort_by_key(|f| (f.bus, f.number));
    found
}

#[derive(Debug, Default, PartialEq)]
struct Volume {
    name: String,
    device: String,
    root: String,
    is_mounted: bool,
}

/// `gio mount -li`: volumes at the start of a line, what's known about each
/// under it, and mounts, which also stand alone.
fn volumes(text: &str) -> Vec<Volume> {
    let mut volumes: Vec<Volume> = Vec::new();
    let mut mounted = Vec::new();
    let mut is_volume = false;
    for line in text.lines() {
        if !line.starts_with(' ') {
            is_volume = line.starts_with("Volume(");
            if let Some((_, name)) = line.split_once("): ").filter(|_| is_volume) {
                volumes.push(Volume { name: name.to_owned(), ..Volume::default() });
            }
        }
        let line = line.trim();
        if let Some(root) = line.strip_prefix("default_location=") {
            mounted.push(top(root).to_owned());
        } else if let Some(volume) = volumes.last_mut().filter(|_| is_volume) {
            if let Some(device) = line.strip_prefix("unix-device: '") {
                volume.device = device.trim_end_matches('\'').to_owned();
            } else if let Some(root) = line.strip_prefix("activation_root=") {
                volume.root = root.to_owned();
            }
        }
    }
    volumes.retain(|v| v.root.starts_with("gphoto2://") || v.root.starts_with("mtp://"));
    for volume in &mut volumes {
        volume.is_mounted = mounted.iter().any(|m| m == top(&volume.root));
    }
    volumes
}

/// "gphoto2://Canon/store_1" → "gphoto2://Canon/": a phone is mounted whole.
fn top(root: &str) -> &str {
    let host = root.find("://").map_or(0, |at| at + 3);
    root[host..].find('/').map_or(root, |at| &root[..=host + at])
}

/// `gio list -u`: address, size, type in brackets and the attributes asked
/// for, with tabs between.
fn entries(text: &str) -> Vec<Entry> {
    let entry = |line: &str| {
        let mut parts = line.split('\t');
        let id = parts.next().filter(|p| p.contains("://"))?;
        let (bytes, kind) = (parts.next()?.parse().ok()?, parts.next()?);
        let attributes = parts.next().unwrap_or("");
        let value = |name: &str| attributes.split(' ').find_map(|a| a.strip_prefix(name)?.strip_prefix('='));
        Some(Entry {
            id: id.to_owned(),
            name: decoded(id.trim_end_matches('/').rsplit('/').next()?),
            is_folder: kind == "(directory)",
            bytes,
            date: value("time::modified").and_then(|d| d.parse().ok()).filter(|d| *d > 0),
            can_delete: value("access::can-delete") == Some("TRUE"),
            mark: value("id::file").map(str::to_owned),
            path: String::new(),
        })
    };
    text.lines().filter_map(entry).collect()
}

/// "IMG%200001.JPG" → "IMG 0001.JPG".
fn decoded(name: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = name.as_bytes();
    while let [first, after @ ..] = rest {
        let digits = after.get(..2).and_then(|d| std::str::from_utf8(d).ok());
        let byte = digits.filter(|_| *first == b'%').and_then(|d| u8::from_str_radix(d, 16).ok());
        bytes.push(byte.unwrap_or(*first));
        rest = if byte.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn gio(arguments: &[&str], timeout: Duration, cancel: &CancelFlag) -> Result<Output> {
    understood(run(arguments, timeout, cancel))
}

/// Runs it in English, which only `gio` itself follows: what GVfs answers
/// is in the desktop's language, so nothing depends on those words.
fn run(arguments: &[&str], timeout: Duration, cancel: &CancelFlag) -> std::result::Result<Output, CommandError> {
    let mut environment = environment::tools();
    environment.insert("LC_ALL".into(), "C".into());
    Run::new("gio", arguments.iter().copied()).environment(environment).timeout(timeout).cancel(cancel).output()
}

fn understood(answer: std::result::Result<Output, CommandError>) -> Result<Output> {
    match answer {
        Ok(output) if output.truncated => Err(Error::other("The phone lists more than Ballast can read")),
        Ok(output) if output.succeeded() => Ok(output),
        Ok(output) => Err(Error::Other(complaint(&output.errors()))),
        Err(CommandError::Launch { .. }) => Err(Error::other(MISSING)),
        Err(CommandError::Cancelled { .. }) => Err(Error::Cancelled),
        Err(error) => Err(Error::other(error.to_string())),
    }
}

/// "gio: gphoto2://…/: No such file" → "No such file". Other lines are
/// GVfs's own warnings.
fn complaint(errors: &str) -> String {
    let line = errors.lines().rev().find_map(|l| l.strip_prefix("gio: ")).unwrap_or("it gave no reason");
    let line = if line.contains("://") { line.split_once(": ").map_or(line, |(_, reason)| reason) } else { line };
    line.trim().to_owned()
}

struct Mount {
    name: String,
    root: String,
    is_mounted: bool,
    /// Mounted here, so it's let go again.
    is_ours: bool,
}

const MOMENT: Duration = Duration::from_secs(60);
/// GVfs lets go by itself when it's asked and still busy.
const GOODBYE: Duration = Duration::from_secs(10);
/// A folder of ten thousand photos is one question, and phones are slow.
const LISTING: Duration = Duration::from_secs(900);

impl Mount {
    fn mount(&mut self, cancel: &CancelFlag) -> std::result::Result<(), Closed> {
        let Err(error) = gio(&["mount", &self.root], MOMENT, cancel) else {
            self.is_mounted = true;
            return Ok(());
        };
        Err(match error {
            // What `gio` itself says when GVfs has no part for phones.
            Error::Other(reason)
                if reason.contains("location is not supported") || reason.contains("implement mount") =>
            {
                Closed::Known(Error::other(MISSING))
            }
            // libgphoto2's number for a device that's taken.
            Error::Other(reason) if reason.contains("-53") => Closed::Known(Error::other(format!(
                "Another program is using {}. Close it, or unplug the phone and plug it in again.",
                self.name
            ))),
            Error::Other(reason) if reason != MISSING => Closed::Because(reason),
            error => Closed::Known(error),
        })
    }

    fn top(&self, cancel: &CancelFlag) -> std::result::Result<Vec<Entry>, Closed> {
        match gio(&["list", "-u", "-a", ATTRIBUTES, &self.root], MOMENT, cancel) {
            Ok(output) => Ok(entries(&output.text())),
            Err(Error::Other(reason)) => Err(Closed::Because(reason)),
            Err(error) => Err(Closed::Known(error)),
        }
    }

    fn unmount(&mut self) -> bool {
        self.is_mounted = gio(&["mount", "-u", &self.root], GOODBYE, &CancelFlag::new()).is_err();
        !self.is_mounted
    }
}

impl Source for Mount {
    fn open(&mut self, cancel: &CancelFlag) -> std::result::Result<Vec<Entry>, Closed> {
        let was_mounted = self.is_mounted;
        if !was_mounted {
            self.mount(cancel)?;
            self.is_ours = true;
        }
        let top = self.top(cancel);
        // One mounted while the phone was locked stays empty after it's
        // unlocked. Once more, and nobody is using an empty one.
        if matches!(&top, Ok(entries) if entries.is_empty()) && was_mounted && self.unmount() {
            self.mount(cancel)?;
            return self.top(cancel);
        }
        top
    }

    /// GVfs and the libraries under it remember sizes and dates for as long as
    /// a phone is mounted, and miss it when a photo is edited meanwhile.
    fn reopen(&mut self, cancel: &CancelFlag) -> std::result::Result<Vec<Entry>, Closed> {
        if self.is_mounted && !self.unmount() {
            let text = format!("Another program is using {}. Close it and try again.", self.name);
            return Err(Closed::Known(Error::other(text)));
        }
        self.mount(cancel)?;
        self.top(cancel)
    }

    fn list(&mut self, folder: &str, cancel: &CancelFlag) -> Result<Vec<Entry>> {
        let output = gio(&["list", "-u", "-a", ATTRIBUTES, folder], LISTING, cancel);
        let output = output.map_err(|e| self.explained(e, "couldn't be read"))?;
        Ok(entries(&output.text()))
    }

    fn fetch(&mut self, entry: &Entry, to: &str, cancel: &CancelFlag) -> Result<()> {
        // As slow as 1 MB a second.
        let timeout = MOMENT + Duration::from_secs(entry.bytes.max(0) as u64 / 1_000_000);
        gio(&["copy", &entry.id, to], timeout, cancel).map_err(|e| self.explained(e, "didn't hand over a file"))?;
        Ok(())
    }

    fn look(&mut self, entry: &Entry) -> Result<Entry> {
        let output = gio(&["info", "-a", ATTRIBUTES, &entry.id], MOMENT, &CancelFlag::new());
        let output = output.map_err(|e| self.explained(e, "didn't answer"))?.text();
        let value = |name: &str| output.lines().find_map(|l| l.trim().strip_prefix(name)?.strip_prefix(": "));
        Ok(Entry {
            bytes: value("standard::size").and_then(|b| b.parse().ok()).unwrap_or(-1),
            date: value("time::modified").and_then(|d| d.parse().ok()).filter(|d| *d > 0),
            mark: value("id::file").map(str::to_owned),
            ..entry.clone()
        })
    }

    fn remove(&mut self, entry: &Entry) -> Result<bool> {
        // Succeeds only once the phone has answered that it's deleted, and
        // can't be cancelled half-way: then nobody could say.
        let answer = run(&["remove", &entry.id], MOMENT, &CancelFlag::new());
        if matches!(answer, Err(CommandError::TimedOut { .. })) {
            // GVfs goes on with it.
            return Ok(false);
        }
        understood(answer).map_err(|e| self.explained(e, "didn't delete a file"))?;
        Ok(true)
    }
}

impl Mount {
    fn explained(&self, error: Error, what: &str) -> Error {
        match error {
            Error::Other(reason) => Error::other(format!("{} {what}: {reason}", self.name)),
            other => other,
        }
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        if self.is_ours && self.is_mounted {
            self.unmount();
        }
    }
}

#[cfg(test)]
#[path = "gio_tests.rs"]
mod tests;
