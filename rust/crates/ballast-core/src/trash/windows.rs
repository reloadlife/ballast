//! The Recycle Bin, written the way Explorer writes it: `$R…` is the item and
//! `$I…` says where it came from. Explorer's own call could delete for good
//! when an item is too big for the bin, or put up a dialog; a rename can't.

use std::io;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW};

use crate::{paths, platform};

/// This account's folder in each drive's Recycle Bin: "S-1-5-21-…".
pub(crate) fn user_folder() -> Option<&'static str> {
    static FOLDER: OnceLock<Option<String>> = OnceLock::new();
    FOLDER.get_or_init(read_user).as_deref()
}

fn read_user() -> Option<String> {
    // SAFETY: the token is closed and the string freed; the buffer is
    // aligned for the struct and its size is passed along.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut buffer = [0u64; 32];
        let mut length = 0;
        let ok =
            GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), size_of_val(&buffer) as u32, &mut length);
        CloseHandle(token);
        let mut text = std::ptr::null_mut();
        if ok == 0 || ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) == 0 {
            return None;
        }
        let length = (0..).take_while(|i| *text.add(*i) != 0).count();
        let folder = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Some(folder)
    }
}

pub(super) fn home() -> String {
    format!("{}$Recycle.Bin/{}", paths::volume_root(), user_folder().unwrap_or(""))
}

pub(super) fn put(path: &str) -> io::Result<String> {
    let user = user_folder().ok_or_else(|| io::Error::other("Windows didn't say whose Recycle Bin to use"))?;
    let drive = path
        .get(..2)
        .filter(|d| d.ends_with(':'))
        .ok_or_else(|| io::Error::other("only drives with a letter have a Recycle Bin"))?;
    let bin = format!("{drive}/$Recycle.Bin/{user}");
    std::fs::create_dir_all(paths::native(&bin))?;
    let bytes = crate::walker::measure(path).unwrap_or(0);
    let info = std::fs::symlink_metadata(paths::native(path))?;
    let extension = paths::name(path)
        .rfind('.')
        .filter(|dot| *dot > 0 && !info.is_dir())
        .map_or("", |dot| &paths::name(path)[dot..]);
    let mut seed =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64)
            ^ u64::from(std::process::id()) << 40;
    for _ in 0..100 {
        let mut name = String::new();
        for _ in 0..6 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            name.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"[(seed >> 33) as usize % 36] as char);
        }
        let (item, record) = (format!("{bin}/$R{name}{extension}"), format!("{bin}/$I{name}{extension}"));
        let made = std::fs::OpenOptions::new().write(true).create_new(true).open(paths::native(&record));
        let mut file = match made {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            made => made?,
        };
        let moved = io::Write::write_all(&mut file, &information(path, bytes, crate::sync::unix_now()))
            .and_then(|()| platform::rename_without_replacing(path, &item));
        drop(file);
        match moved {
            Ok(()) => return Ok(item),
            Err(e) => {
                let _ = std::fs::remove_file(paths::native(&record));
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
    }
    Err(io::Error::other("the Recycle Bin has no free name"))
}

/// Version 2 of the record, which Windows 10 and later write.
fn information(path: &str, bytes: i64, now: i64) -> Vec<u8> {
    const SECONDS_1601_TO_1970: i64 = 11_644_473_600;
    let name: Vec<u16> = path.replace('/', "\\").encode_utf16().chain([0]).collect();
    let mut out = Vec::with_capacity(28 + name.len() * 2);
    out.extend(2i64.to_le_bytes());
    out.extend(bytes.to_le_bytes());
    out.extend(((now + SECONDS_1601_TO_1970) * 10_000_000).to_le_bytes());
    out.extend((name.len() as u32).to_le_bytes());
    out.extend(name.iter().flat_map(|c| c.to_le_bytes()));
    out
}

/// Names in here are random, so one is never used again.
pub(super) fn is_from(_: &str, _: &str) -> bool {
    true
}

pub(super) fn forget(trashed: &str) {
    let (Some(bin), Some(rest)) = (paths::parent(trashed), paths::name(trashed).strip_prefix("$R")) else { return };
    let _ = std::fs::remove_file(paths::native(&format!("{bin}/$I{rest}")));
}

pub(super) fn empty(_: &[String]) -> io::Result<usize> {
    const ALREADY_EMPTY: i32 = 0x8000_FFFF_u32 as i32;
    // SAFETY: no window and no path: every drive's bin, asking nothing.
    let result = unsafe {
        SHEmptyRecycleBinW(
            std::ptr::null_mut(),
            std::ptr::null(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        )
    };
    if result >= 0 || result == ALREADY_EMPTY { Ok(0) } else { Err(io::Error::from_raw_os_error(result)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_record_explorer_reads() {
        let record = information("C:/a", 5, 0);
        assert_eq!(record.len(), 28 + 5 * 2);
        assert_eq!((record[0], record[8], record[24]), (2, 5, 5));
        assert_eq!(&record[28..34], [b'C', 0, b':', 0, b'\\', 0]);
        assert_eq!(i64::from_le_bytes(record[16..24].try_into().unwrap()), 116_444_736_000_000_000);
    }

    #[test]
    fn a_round_trip_through_the_recycle_bin() {
        let dir = tempfile::tempdir().unwrap();
        let folder = paths::canonical(&paths::from_native(dir.path()).unwrap());
        let file = paths::join(&folder, "ballast test.txt");
        std::fs::write(paths::native(&file), "x").unwrap();
        let to = put(&file).unwrap();
        assert!(!paths::exists(&file) && paths::exists(&to) && to.ends_with(".txt"));
        crate::trash::restore(&to, &file).unwrap();
        assert!(paths::exists(&file) && !paths::exists(&to.replace("$R", "$I")));
    }
}
