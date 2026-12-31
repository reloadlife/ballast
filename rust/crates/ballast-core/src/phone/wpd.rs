//! Phones on Windows, through its portable devices API: what Explorer uses
//! for iPhones and cameras over PTP and for Android over MTP. Explorer and
//! Ballast can both have a phone open.

use std::io::Write;
use std::mem::ManuallyDrop;
use std::ptr::null_mut;

use windows::Win32::Devices::PortableDevices::{
    IPortableDevice, IPortableDeviceContent, IPortableDeviceKeyCollection, IPortableDeviceManager,
    IPortableDevicePropVariantCollection, IPortableDeviceProperties, IPortableDeviceResources, IPortableDeviceValues,
    PORTABLE_DEVICE_DELETE_NO_RECURSION, PortableDeviceFTM, PortableDeviceKeyCollection, PortableDeviceManager,
    PortableDevicePropVariantCollection, PortableDeviceValues, WPD_CLIENT_DESIRED_ACCESS, WPD_CLIENT_MAJOR_VERSION,
    WPD_CLIENT_MINOR_VERSION, WPD_CLIENT_NAME, WPD_CLIENT_REVISION, WPD_CONTENT_TYPE_FOLDER,
    WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT, WPD_FUNCTIONAL_CATEGORY_STORAGE, WPD_FUNCTIONAL_OBJECT_CATEGORY,
    WPD_OBJECT_CAN_DELETE, WPD_OBJECT_CONTENT_TYPE, WPD_OBJECT_DATE_CREATED, WPD_OBJECT_DATE_MODIFIED, WPD_OBJECT_NAME,
    WPD_OBJECT_ORIGINAL_FILE_NAME, WPD_OBJECT_SIZE, WPD_RESOURCE_DEFAULT,
};
use windows::Win32::Foundation::{E_ACCESSDENIED, GENERIC_READ, GENERIC_WRITE, PROPERTYKEY, REGDB_E_CLASSNOTREG, S_OK};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    STGM_READ,
};
use windows::Win32::System::Variant::{VT_DATE, VT_LPWSTR};
use windows::core::{GUID, HRESULT, Interface, PCWSTR, PWSTR};

use super::cable::{CablePhone, Closed, Entry, Kind, Source};
use crate::sync::CancelFlag;
use crate::{Error, Result, dates, paths};

/// The object every phone's memory and cards are in.
const DEVICE: &str = "DEVICE";

/// COM for this thread, for as long as something here uses it.
struct Com {
    is_ours: bool,
}

impl Com {
    fn new() -> Self {
        // SAFETY: may be called on any thread. It fails when the thread has
        // chosen another way already, which serves as well.
        Self { is_ours: unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok() }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.is_ours {
            // SAFETY: undoes the call above, on the same thread: phones
            // can't leave it.
            unsafe { CoUninitialize() };
        }
    }
}

fn create<T: Interface>(class: &GUID) -> Result<T> {
    // SAFETY: COM is running on this thread, and `T` is what's asked for.
    unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER) }.map_err(|e| {
        if e.code() == REGDB_E_CLASSNOTREG {
            Error::other(
                "This edition of Windows comes without its support for phones. Add the Media Feature Pack in Settings, \
                 System, Optional features, and try again.",
            )
        } else {
            failed("Windows couldn't look for phones", &e)
        }
    })
}

fn failed(what: &str, error: &windows::core::Error) -> Error {
    Error::other(format!("{what}: {}", reason(error)))
}

fn reason(error: &windows::core::Error) -> String {
    format!("{}, 0x{:08X}", error.message().trim_end_matches(['.', ' ', '\r', '\n']), error.code().0)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Text Windows allocated for the caller.
fn taken(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: it ends with a NUL, and it's this side's to free, once.
    unsafe {
        let copy = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0.cast_const().cast()));
        copy
    }
}

/// Phones on a cable now. Nothing is asked of them yet.
pub fn connected() -> Result<Vec<CablePhone>> {
    let com = Com::new();
    let manager: IPortableDeviceManager = create(&PortableDeviceManager)?;
    let mut count = 0;
    // SAFETY: without a list, only the number is asked for.
    unsafe { manager.GetDevices(null_mut(), &mut count) }
        .map_err(|e| failed("Windows couldn't look for phones", &e))?;
    let mut found = vec![PWSTR::null(); count as usize];
    if count > 0 {
        // SAFETY: there's room for as many as `count` says, and it's set to
        // how many were written.
        unsafe { manager.GetDevices(found.as_mut_ptr(), &mut count) }
            .map_err(|e| failed("Windows couldn't look for phones", &e))?;
    }
    found.truncate(count as usize);
    let devices: Vec<String> = found.into_iter().map(taken).filter(|d| is_phone(d)).collect();
    let phone = |device: String| {
        let name = name(&manager, &device);
        let kind = if is_apple(&device) { Kind::Apple } else { Kind::Android };
        CablePhone::new(name.clone(), kind, Box::new(Phone { name, device, open: None, _com: Com::new() }))
    };
    let phones = devices.into_iter().map(phone).collect();
    drop((manager, com));
    Ok(phones)
}

/// Windows lists USB drives and memory cards too, under its own bus.
fn is_phone(device: &str) -> bool {
    device.to_lowercase().starts_with(r"\\?\usb#")
}

fn is_apple(device: &str) -> bool {
    device.to_lowercase().contains("vid_05ac")
}

/// What its owner calls it, or what kind of thing it is.
fn name(manager: &IPortableDeviceManager, device: &str) -> String {
    let device = wide(device);
    let device = PCWSTR(device.as_ptr());
    let ask = |is_friendly: bool, text: PWSTR, length: &mut u32| {
        // SAFETY: the device's name ends with a NUL, and `length` says how
        // much room `text` has, none when it's null.
        unsafe {
            if is_friendly {
                manager.GetDeviceFriendlyName(device, text, length)
            } else {
                manager.GetDeviceDescription(device, text, length)
            }
        }
    };
    for is_friendly in [true, false] {
        let mut length = 0;
        // Without room it says how much is needed, some versions as an error.
        let _ = ask(is_friendly, PWSTR::null(), &mut length);
        let mut text = vec![0; length as usize + 1];
        length += 1;
        if ask(is_friendly, PWSTR(text.as_mut_ptr()), &mut length).is_ok() {
            let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
            let name = String::from_utf16_lossy(&text[..end]);
            if !name.trim().is_empty() {
                return name;
            }
        }
    }
    String::new()
}

struct Phone {
    name: String,
    device: String,
    open: Option<Open>,
    /// Last: everything else has to go before it.
    _com: Com,
}

/// Closes with the last of these.
struct Open {
    content: IPortableDeviceContent,
    properties: IPortableDeviceProperties,
    resources: IPortableDeviceResources,
    keys: IPortableDeviceKeyCollection,
    can_write: bool,
}

const KEYS: [PROPERTYKEY; 8] = [
    WPD_OBJECT_ORIGINAL_FILE_NAME,
    WPD_OBJECT_NAME,
    WPD_OBJECT_SIZE,
    WPD_OBJECT_DATE_MODIFIED,
    WPD_OBJECT_DATE_CREATED,
    WPD_OBJECT_CONTENT_TYPE,
    WPD_OBJECT_CAN_DELETE,
    WPD_FUNCTIONAL_OBJECT_CATEGORY,
];

fn keys() -> Result<IPortableDeviceKeyCollection> {
    let keys: IPortableDeviceKeyCollection = create(&PortableDeviceKeyCollection)?;
    for key in &KEYS {
        // SAFETY: a constant, which is copied.
        unsafe { keys.Add(key) }.map_err(|e| failed("Windows couldn't ask about files", &e))?;
    }
    Ok(keys)
}

impl Phone {
    fn start(&self) -> std::result::Result<Open, Closed> {
        let opened = |e: windows::core::Error| Closed::Because(reason(&e));
        // Opened once for both: an object's id is only good for one opening.
        // A phone that allows no changes is still read.
        let (device, can_write) = match self.connect(GENERIC_READ.0 | GENERIC_WRITE.0)? {
            Ok(device) => (device, true),
            Err(error) if error.code() == E_ACCESSDENIED => (self.connect(GENERIC_READ.0)?.map_err(opened)?, false),
            Err(error) => return Err(opened(error)),
        };
        // SAFETY: plain questions of an open device, and constants.
        unsafe {
            let content = device.Content().map_err(opened)?;
            Ok(Open {
                properties: content.Properties().map_err(opened)?,
                resources: content.Transfer().map_err(opened)?,
                content,
                keys: keys()?,
                can_write,
            })
        }
    }

    fn connect(&self, access: u32) -> Result<windows::core::Result<IPortableDevice>> {
        let client: IPortableDeviceValues = create(&PortableDeviceValues)?;
        let device: IPortableDevice = create(&PortableDeviceFTM)?;
        let (name, id) = (wide("Ballast"), wide(&self.device));
        // SAFETY: texts end with a NUL and are copied.
        let connected = unsafe {
            client
                .SetStringValue(&WPD_CLIENT_NAME, PCWSTR(name.as_ptr()))
                .and_then(|()| client.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1))
                .and_then(|()| client.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 0))
                .and_then(|()| client.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0))
                .and_then(|()| client.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, access))
                .and_then(|()| device.Open(PCWSTR(id.as_ptr()), &client))
        };
        Ok(connected.map(|()| device))
    }

    fn opened(&self) -> Result<&Open> {
        self.open.as_ref().ok_or_else(|| Error::other(format!("{} isn't open", self.name)))
    }

    fn failed(&self, what: &str, error: &windows::core::Error) -> Error {
        failed(&format!("{} {what}", self.name), error)
    }
}

impl From<Error> for Closed {
    fn from(error: Error) -> Self {
        Self::Known(error)
    }
}

impl Source for Phone {
    fn open(&mut self, cancel: &CancelFlag) -> std::result::Result<Vec<Entry>, Closed> {
        self.open = None;
        let open = self.start()?;
        let top = open.list(DEVICE, cancel).map_err(|e| Closed::Because(reason(&e)))?;
        self.open = Some(open);
        top.ok_or(Closed::Known(Error::Cancelled))
    }

    /// Whether Windows' own driver forgets what it knew is written nowhere.
    fn reopen(&mut self, cancel: &CancelFlag) -> std::result::Result<Vec<Entry>, Closed> {
        self.open(cancel)
    }

    fn list(&mut self, folder: &str, cancel: &CancelFlag) -> Result<Vec<Entry>> {
        let open = self.opened()?;
        open.list(folder, cancel).map_err(|e| self.failed("couldn't be read", &e))?.ok_or(Error::Cancelled)
    }

    fn fetch(&mut self, entry: &Entry, to: &str, cancel: &CancelFlag) -> Result<()> {
        let open = self.opened()?;
        let id = wide(&entry.id);
        let mut best = 0;
        let mut stream = None;
        // SAFETY: the id ends with a NUL; the others are written to.
        unsafe {
            open.resources.GetStream(PCWSTR(id.as_ptr()), &WPD_RESOURCE_DEFAULT, STGM_READ.0, &mut best, &mut stream)
        }
        .map_err(|e| self.failed("didn't hand over a file", &e))?;
        let stream = stream.ok_or_else(|| Error::other(format!("{} didn't hand over a file", self.name)))?;
        let mut file = std::fs::File::options().write(true).create_new(true).open(paths::native(to))?;
        // As much at a time as the phone's driver likes best.
        let mut buffer = vec![0u8; best.clamp(64 << 10, 4 << 20) as usize];
        loop {
            if cancel.is_set() {
                return Err(Error::Cancelled);
            }
            let mut count = 0;
            // SAFETY: the buffer has the room it says.
            unsafe { stream.Read(buffer.as_mut_ptr().cast(), buffer.len() as u32, Some(&mut count)) }
                .ok()
                .map_err(|e| self.failed("stopped handing over a file", &e))?;
            if count == 0 {
                return Ok(());
            }
            file.write_all(&buffer[..(count as usize).min(buffer.len())])?;
        }
    }

    fn look(&mut self, entry: &Entry) -> Result<Entry> {
        self.opened()?.entry(&entry.id).map_err(|e| self.failed("didn't answer", &e))
    }

    fn remove(&mut self, entry: &Entry) -> Result<bool> {
        let open = self.opened()?;
        let ids = only(&entry.id)?;
        // SAFETY: two live objects, and no results asked for. Called by hand:
        // the wrapper takes S_FALSE, "at least one wasn't deleted", for
        // success. With one item, S_OK is about that one.
        let answer = unsafe {
            (Interface::vtable(&open.content).Delete)(
                open.content.as_raw(),
                PORTABLE_DEVICE_DELETE_NO_RECURSION.0 as u32,
                ids.as_raw(),
                null_mut(),
            )
        };
        is_gone(answer).map(|()| true).map_err(|e| match e {
            Some(error) => self.failed("didn't delete a file", &error),
            None => Error::other(format!("{} didn't delete {}", self.name, entry.name)),
        })
    }
}

/// A list of this one object.
fn only(id: &str) -> Result<IPortableDevicePropVariantCollection> {
    let list: IPortableDevicePropVariantCollection = create(&PortableDevicePropVariantCollection)?;
    let id = wide(id);
    // Never dropped: that would free the text, which isn't COM's.
    let mut value = ManuallyDrop::new(PROPVARIANT::default());
    // SAFETY: the kind goes with the member, and the list copies the text
    // before `id` goes.
    unsafe {
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(id.as_ptr().cast_mut());
        list.Add(&*value).map_err(|e| failed("Windows couldn't name a file to delete", &e))?;
    }
    Ok(list)
}

/// Only a plain S_OK is a yes.
fn is_gone(answer: HRESULT) -> std::result::Result<(), Option<windows::core::Error>> {
    if answer == S_OK { Ok(()) } else { Err(answer.ok().err()) }
}

impl Open {
    /// None when it was cancelled.
    fn list(&self, folder: &str, cancel: &CancelFlag) -> windows::core::Result<Option<Vec<Entry>>> {
        let id = wide(folder);
        // SAFETY: the id ends with a NUL. No filter is what's documented.
        let objects = unsafe { self.content.EnumObjects(0, PCWSTR(id.as_ptr()), None) }?;
        let mut entries = Vec::new();
        loop {
            let mut ids = [PWSTR::null(); 64];
            let mut count = 0;
            // SAFETY: it's told how much room there is.
            unsafe { objects.Next(&mut ids, &mut count) }.ok()?;
            if count == 0 {
                return Ok(Some(entries));
            }
            for id in ids.into_iter().take(count as usize).map(taken).collect::<Vec<_>>() {
                if cancel.is_set() {
                    return Ok(None);
                }
                let (entry, is_part) = self.described(&id)?;
                // Beside its memory a phone lists what it can do.
                if folder != DEVICE || !is_part {
                    entries.push(entry);
                }
            }
        }
    }

    fn entry(&self, id: &str) -> windows::core::Result<Entry> {
        self.described(id).map(|(entry, _)| entry)
    }

    /// With whether it's a part of the phone other than its storage.
    fn described(&self, id: &str) -> windows::core::Result<(Entry, bool)> {
        let wide = wide(id);
        // SAFETY: the id ends with a NUL. What a phone leaves out is missing
        // in the answer, which each question then says.
        let values = unsafe { self.properties.GetValues(PCWSTR(wide.as_ptr()), &self.keys) }?;
        // SAFETY: plain questions; texts are this side's to free.
        unsafe {
            let text = |key| values.GetStringValue(&key).map(taken).ok().filter(|t| !t.is_empty());
            let date = |key| values.GetValue(&key).ok().and_then(|v| unix(&v));
            let content = values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE).unwrap_or_default();
            let is_folder = content == WPD_CONTENT_TYPE_FOLDER || content == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;
            let is_storage = values
                .GetGuidValue(&WPD_FUNCTIONAL_OBJECT_CATEGORY)
                .is_ok_and(|c| c == WPD_FUNCTIONAL_CATEGORY_STORAGE);
            let can_delete = values.GetBoolValue(&WPD_OBJECT_CAN_DELETE).is_ok_and(|b| b.as_bool());
            let entry = Entry {
                id: id.to_owned(),
                name: text(WPD_OBJECT_ORIGINAL_FILE_NAME).or_else(|| text(WPD_OBJECT_NAME)).unwrap_or_default(),
                is_folder,
                bytes: values
                    .GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE)
                    .map_or(0, |b| i64::try_from(b).unwrap_or(0)),
                date: date(WPD_OBJECT_DATE_MODIFIED).or_else(|| date(WPD_OBJECT_DATE_CREATED)),
                can_delete: can_delete && self.can_write,
                mark: None,
                path: String::new(),
            };
            Ok((entry, content == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT && !is_storage))
        }
    }
}

/// Days since the end of 1899 in local time, which is how a phone's dates
/// come.
fn unix(value: &PROPVARIANT) -> Option<i64> {
    const TO_1970: f64 = 25_569.0;
    // SAFETY: which member counts is what `vt` says.
    let days = unsafe {
        let inner = &*value.Anonymous.Anonymous;
        if inner.vt != VT_DATE {
            return None;
        }
        inner.Anonymous.date
    };
    let local = ((days - TO_1970) * 86_400.0).round() as i64;
    (local > 0).then(|| local - dates::local_offset(local - dates::local_offset(local)))
}

#[cfg(test)]
#[path = "wpd_tests.rs"]
mod tests;
