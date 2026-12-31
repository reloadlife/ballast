//! `getattrlistbulk`: names, sizes and dates of hundreds of entries in one
//! system call, where `readdir` and `lstat` need one call for each file.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::unix::{Buffer, Folder, errno};
use super::{Entry, EntryKind, Walk};

fn x(name: &str) -> bool {
    static X: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    X.get_or_init(|| std::env::var("X").unwrap_or_default()).contains(name)
}

pub(super) enum Bulk {
    Done,
    /// The errno the first call failed with.
    Failed(i32),
    /// This file system doesn't answer it: read the folder the usual way.
    Unsupported,
}

#[repr(C)]
struct AttrList {
    bitmap_count: u16,
    reserved: u16,
    common: u32,
    volume: u32,
    directory: u32,
    file: u32,
    fork: u32,
}

unsafe extern "C" {
    fn getattrlistbulk(
        dirfd: i32,
        list: *mut AttrList,
        buffer: *mut libc::c_void,
        size: libc::size_t,
        options: u64,
    ) -> i32;
}

const CMN_NAME: u32 = 0x0000_0001;
const CMN_DEVID: u32 = 0x0000_0002;
const CMN_OBJTYPE: u32 = 0x0000_0008;
const CMN_MODTIME: u32 = 0x0000_0400;
const CMN_FILEID: u32 = 0x0200_0000;
const CMN_ERROR: u32 = 0x2000_0000;
const CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
const DIR_ENTRYCOUNT: u32 = 0x0000_0002;
const DIR_MOUNTSTATUS: u32 = 0x0000_0004;
const DIR_ALLOCSIZE: u32 = 0x0000_0008;
const FILE_LINKCOUNT: u32 = 0x0000_0001;
const FILE_ALLOCSIZE: u32 = 0x0000_0004;
const FILE_DATALENGTH: u32 = 0x0000_0200;

const VREG: u32 = 1;
const VDIR: u32 = 2;

/// 64 KB: about 500 entries a call, and it stays in the processor's cache.
const WORDS: usize = 8 * 1024;

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    /// Attributes are packed on 4-byte boundaries, whatever their size.
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let value = self.bytes.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N.next_multiple_of(4);
        Some(value)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_ne_bytes)
    }
    fn i64(&mut self) -> Option<i64> {
        self.take().map(i64::from_ne_bytes)
    }
}

pub(super) fn list(
    folder: &Folder,
    entries: Option<u32>,
    walk: &Walk,
    buffer: &mut Buffer,
    each: &mut dyn FnMut(Entry),
) -> Bulk {
    if buffer.bulk.is_empty() {
        buffer.bulk = vec![0; if x("big") { WORDS * 4 } else { WORDS }];
    }
    let mut request = AttrList {
        bitmap_count: 5,
        reserved: 0,
        common: CMN_RETURNED_ATTRS | CMN_ERROR | CMN_NAME | CMN_DEVID | CMN_OBJTYPE | CMN_MODTIME | CMN_FILEID,
        volume: 0,
        directory: DIR_ENTRYCOUNT | DIR_MOUNTSTATUS | DIR_ALLOCSIZE,
        file: FILE_LINKCOUNT | FILE_ALLOCSIZE | FILE_DATALENGTH,
        fork: 0,
    };
    let mut first = true;
    let mut seen = 0;
    loop {
        let size = buffer.bulk.len() * 8;
        // SAFETY: the buffer is `size` bytes and outlives the call.
        let count = unsafe { getattrlistbulk(folder.0, &mut request, buffer.bulk.as_mut_ptr().cast(), size, 0) };
        if count < 0 {
            let err = errno();
            return match err {
                _ if !first => Bulk::Done, // part of a listing still counts
                libc::ENOTSUP | libc::EINVAL | libc::ENOSYS => Bulk::Unsupported,
                _ => Bulk::Failed(err),
            };
        }
        if count == 0 {
            return Bulk::Done;
        }
        first = false;
        // SAFETY: the same bytes, now holding `count` entries.
        let bytes = unsafe { std::slice::from_raw_parts(buffer.bulk.as_ptr().cast::<u8>(), size) };
        let mut start = 0;
        for _ in 0..count {
            let Some(length) = bytes.get(start..start + 4) else { break };
            let length = u32::from_ne_bytes(length.try_into().unwrap()) as usize;
            let Some(entry) = bytes.get(start..start + length) else { break };
            parse(entry, walk, each);
            start += length;
        }
        seen += count as u32;
        // A last call that finds nothing is one in three for most folders.
        if entries == Some(seen) && x("last") {
            return Bulk::Done;
        }
    }
}

fn parse(bytes: &[u8], walk: &Walk, each: &mut dyn FnMut(Entry)) -> Option<()> {
    let mut reader = Reader { bytes, at: 4 };
    let common = reader.u32()?;
    let _volume = reader.u32()?;
    let directory = reader.u32()?;
    let file = reader.u32()?;
    let _fork = reader.u32()?;
    if common & CMN_ERROR != 0 && reader.u32()? != 0 {
        return None; // its attributes couldn't be read
    }
    let mut name: &[u8] = &[];
    if common & CMN_NAME != 0 {
        let base = reader.at;
        let offset = reader.u32()? as i32;
        let length = reader.u32()? as usize;
        let from = base.checked_add_signed(offset as isize)?;
        name = bytes.get(from..from + length.checked_sub(1)?)?; // without the NUL
    }
    let device = if common & CMN_DEVID != 0 { reader.u32()? as i32 as u64 } else { walk.device };
    let kind = if common & CMN_OBJTYPE != 0 { reader.u32()? } else { 0 };
    let modified = if common & CMN_MODTIME != 0 {
        let seconds = reader.i64()?;
        reader.i64()?;
        seconds
    } else {
        0
    };
    let inode = if common & CMN_FILEID != 0 { reader.i64()? as u64 } else { 0 };
    if name.is_empty() {
        return None;
    }
    let native = OsStr::from_bytes(name);
    let text = native.to_string_lossy();

    if kind == VDIR {
        // A mount point, or something an automounter would mount if opened.
        let entries = if directory & DIR_ENTRYCOUNT != 0 { Some(reader.u32()?) } else { None };
        let mounted = directory & DIR_MOUNTSTATUS != 0 && reader.u32()? & 3 != 0;
        let allocated = if directory & DIR_ALLOCSIZE != 0 { Some(reader.i64()?) } else { None };
        if (mounted || device != walk.device) && !walk.options.also.contains(&device) {
            return None;
        }
        each(Entry {
            name: &text,
            kind: EntryKind::Folder { native, meta: allocated.filter(|_| x("meta")).map(|a| (a, modified)), entries },
        });
        return Some(());
    }
    let links = if file & FILE_LINKCOUNT != 0 { reader.u32()? } else { 1 };
    let allocated = if file & FILE_ALLOCSIZE != 0 { reader.i64()? } else { 0 };
    let size = if file & FILE_DATALENGTH != 0 { reader.i64()? } else { 0 };
    let regular = kind == VREG;
    each(Entry {
        name: &text,
        kind: EntryKind::File {
            bytes: allocated,
            size,
            modified,
            link: (regular && links > 1).then_some((device, inode)),
            inode,
            regular,
        },
    });
    Some(())
}
