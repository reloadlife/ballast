use std::ffi::{CStr, CString, c_char, c_void};
use std::mem::MaybeUninit;

use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::{CFURL, CFURLRef};

pub(super) use super::unix::{capacity, local_offset};

const TYPE_ATIME_UPDATES: i32 = 2;
const TYPE_MATERIALIZE_DATALESS: i32 = 3;
const SCOPE_THREAD: i32 = 1;
/// Both policies use 1 for "off".
const OFF: i32 = 1;

unsafe extern "C" {
    fn getiopolicy_np(kind: i32, scope: i32) -> i32;
    fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
}

/// Listing iCloud Drive's or Dropbox's offloaded folders would download
/// them; and reading folders would write their access times. Neither, please.
pub(super) fn set_scan_policy() -> (i32, i32) {
    // SAFETY: plain numbers, for this thread only.
    unsafe {
        let previous =
            (getiopolicy_np(TYPE_MATERIALIZE_DATALESS, SCOPE_THREAD), getiopolicy_np(TYPE_ATIME_UPDATES, SCOPE_THREAD));
        setiopolicy_np(TYPE_MATERIALIZE_DATALESS, SCOPE_THREAD, OFF);
        setiopolicy_np(TYPE_ATIME_UPDATES, SCOPE_THREAD, OFF);
        previous
    }
}

pub(super) fn restore_scan_policy((dataless, atime): (i32, i32)) {
    // SAFETY: as above.
    unsafe {
        if dataless >= 0 {
            setiopolicy_np(TYPE_MATERIALIZE_DATALESS, SCOPE_THREAD, dataless);
        }
        if atime >= 0 {
            setiopolicy_np(TYPE_ATIME_UPDATES, SCOPE_THREAD, atime);
        }
    }
}

pub(super) fn run_in_background() {
    const PRIO_DARWIN_PROCESS: i32 = 4;
    const PRIO_DARWIN_BG: i32 = 0x1000;
    // SAFETY: plain numbers; failing leaves the priority as it was.
    unsafe { libc::setpriority(PRIO_DARWIN_PROCESS, 0, PRIO_DARWIN_BG) };
}

pub(super) fn run_thread_in_background() {
    const PRIO_DARWIN_THREAD: i32 = 3;
    const PRIO_DARWIN_BG: i32 = 0x1000;
    // SAFETY: as above.
    unsafe { libc::setpriority(PRIO_DARWIN_THREAD, 0, PRIO_DARWIN_BG) };
}

pub(super) fn rename_without_replacing(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    super::unix::rename_without_replacing(from, to, |from, to| {
        // SAFETY: both are NUL-terminated.
        unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) }
    })
}

pub(crate) type IoObject = u32;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOBSDNameMatching(port: u32, options: u32, name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> IoObject;
    fn IOObjectRelease(object: IoObject) -> i32;
    fn IORegistryEntrySearchCFProperty(
        entry: IoObject,
        plane: *const c_char,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;
}

/// "/dev/disk3s5" for the volume holding `path`.
fn device_name(path: &str) -> Option<String> {
    let path = CString::new(path).ok()?;
    let mut fs = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `path` is NUL-terminated; `fs` is read only once filled in, and
    // the kernel NUL-terminates the names in it.
    unsafe {
        if libc::statfs(path.as_ptr(), fs.as_mut_ptr()) != 0 {
            return None;
        }
        CStr::from_ptr(fs.assume_init_ref().f_mntfromname.as_ptr()).to_str().ok().map(str::to_owned)
    }
}

pub(super) fn is_rotational(path: &str) -> Option<bool> {
    const RECURSIVELY_THROUGH_PARENTS: u32 = 3;
    let device = device_name(path)?;
    let name = CString::new(device.strip_prefix("/dev/")?).ok()?;
    let key = CFString::from_static_string("Device Characteristics");
    // SAFETY: the matching dictionary is consumed by the lookup; the service
    // is released; the property is ours to release, which `CFType` does.
    let property = unsafe {
        let matching = IOBSDNameMatching(0, 0, name.as_ptr());
        if matching.is_null() {
            return None;
        }
        let service = IOServiceGetMatchingService(0, matching);
        if service == 0 {
            return None;
        }
        let property = IORegistryEntrySearchCFProperty(
            service,
            c"IOService".as_ptr(),
            key.as_concrete_TypeRef(),
            std::ptr::null(),
            RECURSIVELY_THROUGH_PARENTS,
        );
        IOObjectRelease(service);
        if property.is_null() {
            return None;
        }
        CFType::wrap_under_create_rule(property)
    };
    if !property.instance_of::<CFDictionary>() {
        return None;
    }
    // SAFETY: just checked to be a dictionary; its keys here are strings.
    let characteristics: CFDictionary<CFString, CFType> =
        unsafe { CFDictionary::wrap_under_get_rule(property.as_CFTypeRef() as CFDictionaryRef) };
    let medium = characteristics.find(CFString::from_static_string("Medium Type"))?.downcast::<CFString>()?;
    Some(medium == "Rotational")
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCopyResourcePropertyForKey(
        url: CFURLRef,
        key: CFStringRef,
        value: *mut CFTypeRef,
        error: *mut CFTypeRef,
    ) -> u8;
}

pub(super) fn purgeable() -> i64 {
    let Some(url) = CFURL::from_path("/", true) else { return 0 };
    let number = |key: &'static str| {
        let key = CFString::from_static_string(key);
        let mut value: CFTypeRef = std::ptr::null();
        // SAFETY: the value is ours to release, which `CFType` does.
        let value = unsafe {
            let (url, key) = (url.as_concrete_TypeRef(), key.as_concrete_TypeRef());
            if CFURLCopyResourcePropertyForKey(url, key, &mut value, std::ptr::null_mut()) == 0 || value.is_null() {
                return None;
            }
            CFType::wrap_under_create_rule(value)
        };
        value.downcast::<CFNumber>()?.to_i64()
    };
    let important = number("NSURLVolumeAvailableCapacityForImportantUsageKey").unwrap_or(0);
    let available = number("NSURLVolumeAvailableCapacityKey");
    available.map_or(0, |available| (important - available).max(0))
}

/// The volume's UUID, from the file system itself.
pub(super) fn volume_id(path: &str) -> Option<String> {
    #[repr(C, packed(4))]
    struct Answer {
        length: u32,
        uuid: [u8; 16],
    }
    const VOL_INFO: u32 = 0x8000_0000;
    const VOL_UUID: u32 = 0x0004_0000;
    // Any path will do for the kernel only if it's the mount point.
    let mount = CString::new(mount_point(path)?).ok()?;
    let mut request = libc::attrlist {
        bitmapcount: 5,
        reserved: 0,
        commonattr: 0,
        volattr: VOL_INFO | VOL_UUID,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut answer = Answer { length: 0, uuid: [0; 16] };
    // SAFETY: the path is NUL-terminated, and the size is the buffer's.
    let ok = unsafe {
        libc::getattrlist(mount.as_ptr(), (&raw mut request).cast(), (&raw mut answer).cast(), size_of::<Answer>(), 0)
    };
    let uuid = answer.uuid;
    if ok != 0 || (answer.length as usize) < size_of::<Answer>() || uuid == [0; 16] {
        return None;
    }
    let hex: String = uuid.iter().map(|b| format!("{b:02X}")).collect();
    Some(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

fn mount_point(path: &str) -> Option<String> {
    let path = CString::new(path).ok()?;
    let mut fs = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: as in `device_name`.
    unsafe {
        if libc::statfs(path.as_ptr(), fs.as_mut_ptr()) != 0 {
            return None;
        }
        CStr::from_ptr(fs.assume_init_ref().f_mntonname.as_ptr()).to_str().ok().map(str::to_owned)
    }
}

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
}

pub fn release_freed_memory() {
    // SAFETY: no zone means all of them, and no goal as much as there is.
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
}
