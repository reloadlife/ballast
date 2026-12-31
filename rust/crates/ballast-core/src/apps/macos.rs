use std::collections::HashMap;
use std::ffi::c_void;

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::date::CFDate;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::{CFURL, CFURLRef};

use super::{InstalledApp, RunningApp, bundle};
use crate::paths;

unsafe extern "C" {
    fn proc_listallpids(buffer: *mut c_void, size: i32) -> i32;
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

/// Every open app: any process whose program is inside an app bundle. That
/// covers helpers and menu bar apps, and needs no window server, so it works
/// over SSH and from scheduled runs.
pub(super) fn running() -> Vec<RunningApp> {
    let mut pids = vec![0i32; 8192];
    // SAFETY: the size is the buffer's in bytes; the count returned is of ids.
    let count = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), size_of_val(pids.as_slice()) as i32) };
    pids.truncate(count.max(0) as usize);
    let mut buffer = vec![0u8; 4096];
    let mut found: HashMap<String, RunningApp> = HashMap::new();
    for pid in pids.into_iter().filter(|p| *p > 0 && *p as u32 != std::process::id()) {
        // SAFETY: as above.
        let length = unsafe { proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        let Some(program) = buffer.get(..length.max(0) as usize).and_then(|b| std::str::from_utf8(b).ok()) else {
            continue;
        };
        // The innermost and the outermost bundle: a helper has an identity
        // of its own, and quitting it means quitting the app around it.
        let ends: Vec<usize> = program.match_indices(".app/").map(|(at, _)| at + 4).collect();
        for end in [ends.first(), ends.last()].into_iter().flatten() {
            let path = paths::display(&program[..*end]);
            if found.contains_key(&path) {
                continue;
            }
            let Some(app) = bundle::AppBundle::read(&path, false) else { continue };
            found.insert(path.clone(), RunningApp { name: app.name, id: app.id, pid: pid as u32, path });
        }
    }
    // Apps before the helpers inside them.
    let mut found: Vec<RunningApp> = found.into_values().collect();
    found.sort_by(|a, b| (a.path.matches(".app").count(), &a.path).cmp(&(b.path.matches(".app").count(), &b.path)));
    found
}

pub(super) fn installed() -> Vec<InstalledApp> {
    let roots = ["/Applications".to_owned(), "/System/Applications".into(), paths::join(paths::home(), "Applications")];
    bundle::bundles(&roots, false).into_iter().map(|a| InstalledApp { name: a.name, id: a.id }).collect()
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecStaticCodeCreateWithPath(path: CFURLRef, flags: u32, code: *mut *const c_void) -> i32;
    fn SecCodeCopySigningInformation(code: *const c_void, flags: u32, information: *mut CFDictionaryRef) -> i32;
    static kSecCodeInfoEntitlementsDict: CFStringRef;
}

/// `com.apple.security.application-groups` from the code signature.
pub(super) fn app_groups(path: &str) -> Vec<String> {
    const SIGNING_INFORMATION: u32 = 1 << 1;
    let Some(url) = CFURL::from_path(path, true) else { return Vec::new() };
    // SAFETY: both results are ours to release, which the wrappers do; the
    // key is a constant string of the framework's.
    let (information, key) = unsafe {
        let mut code = std::ptr::null();
        if SecStaticCodeCreateWithPath(url.as_concrete_TypeRef(), 0, &mut code) != 0 || code.is_null() {
            return Vec::new();
        }
        let _code = CFType::wrap_under_create_rule(code);
        let mut information: CFDictionaryRef = std::ptr::null();
        if SecCodeCopySigningInformation(code, SIGNING_INFORMATION, &mut information) != 0 || information.is_null() {
            return Vec::new();
        }
        let information: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_create_rule(information);
        (information, CFString::wrap_under_get_rule(kSecCodeInfoEntitlementsDict))
    };
    let groups = (|| {
        let entitlements = information.find(&key)?.downcast::<CFDictionary>()?;
        // SAFETY: entitlements are a property list: string keys.
        let entitlements: CFDictionary<CFString, CFType> =
            unsafe { CFDictionary::wrap_under_get_rule(entitlements.as_concrete_TypeRef()) };
        let groups = entitlements.find(CFString::from_static_string("com.apple.security.application-groups"))?;
        let groups = groups.downcast::<CFArray>()?;
        // SAFETY: an array's items are Core Foundation objects.
        Some(
            groups
                .iter()
                .filter_map(|g| unsafe { CFType::wrap_under_get_rule(*g) }.downcast::<CFString>())
                .map(|g| g.to_string())
                .collect(),
        )
    })();
    groups.unwrap_or_default()
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn MDItemCreateWithURL(allocator: *const c_void, url: CFURLRef) -> *const c_void;
    fn MDItemCopyAttribute(item: *const c_void, name: CFStringRef) -> *const c_void;
}

/// When Spotlight saw the app at `path` opened last, in Unix seconds.
pub fn last_used(path: &str) -> Option<i64> {
    const SINCE_2001: f64 = 978_307_200.0;
    let url = CFURL::from_path(path, true)?;
    let name = CFString::from_static_string("kMDItemLastUsedDate");
    // SAFETY: both results are ours to release, which the wrappers do.
    let value = unsafe {
        let item = MDItemCreateWithURL(std::ptr::null(), url.as_concrete_TypeRef());
        if item.is_null() {
            return None;
        }
        let _item = CFType::wrap_under_create_rule(item);
        let value = MDItemCopyAttribute(item, name.as_concrete_TypeRef());
        if value.is_null() {
            return None;
        }
        CFType::wrap_under_create_rule(value)
    };
    // Nothing ran on this Mac before 2001: an archive's placeholder date.
    let seconds = value.downcast::<CFDate>()?.abs_time();
    (seconds > 0.0).then_some((seconds + SINCE_2001) as i64)
}
