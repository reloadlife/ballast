//! The FreeDesktop trash specification, which every desktop's file manager
//! follows: `files/` holds what was thrown away, and `info/` where from.

use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

use super::{delete_inside, is_real_folder, remove};
use crate::paths::{self, join};
use crate::platform;
use crate::volumes::MountTable;

pub(super) fn home() -> String {
    let data = std::env::var("XDG_DATA_HOME").ok().filter(|d| d.starts_with('/'));
    join(&data.unwrap_or_else(|| join(paths::home(), ".local/share")), "Trash")
}

fn user() -> u32 {
    // SAFETY: takes no arguments and can't fail.
    unsafe { libc::getuid() }
}

pub(super) fn put(path: &str) -> io::Result<String> {
    // Its folder's real place, but the item itself even when it's a link.
    let folder = paths::parent(path).ok_or_else(|| io::Error::other("that's a whole disk"))?;
    let path = join(&paths::canonical(folder), paths::name(path));
    let device = std::fs::symlink_metadata(&path)?.dev();
    let trash = home();
    make(&trash)?;
    if std::fs::metadata(&trash)?.dev() == device {
        match put_in(&trash, &path, &path) {
            // One file system can still refuse renames between two mounts.
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {}
            result => return result,
        }
    }
    let table = MountTable::read();
    let top = &table.of(&path).ok_or_else(|| io::Error::other("its disk isn't in the mount table"))?.path;
    let relative = path[top.len()..].trim_start_matches('/');
    let trash = drive_trash(top)
        .map_err(|e| io::Error::new(e.kind(), format!("this disk has no Trash and one can't be made there ({e})")))?;
    put_in(&trash, &path, relative)
}

fn make(folder: &str) -> io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

/// `$topdir/.Trash/$uid` when an administrator set it up safely, or else
/// `$topdir/.Trash-$uid`.
fn drive_trash(top: &str) -> io::Result<String> {
    const STICKY: u32 = 0o1000;
    let shared = join(top, ".Trash");
    if std::fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.mode() & STICKY != 0) {
        let own = join(&shared, &user().to_string());
        if make(&own).is_ok() && is_ours(&own) {
            return Ok(own);
        }
    }
    let own = join(top, &format!(".Trash-{}", user()));
    make(&own)?;
    if is_ours(&own) { Ok(own) } else { Err(io::Error::from_raw_os_error(libc::EACCES)) }
}

/// Not a link someone else left there.
fn is_ours(folder: &str) -> bool {
    std::fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir() && m.uid() == user())
}

fn put_in(trash: &str, path: &str, recorded: &str) -> io::Result<String> {
    let (files, info) = (join(trash, "files"), join(trash, "info"));
    make(&files)?;
    make(&info)?;
    let name = paths::name(path);
    for attempt in 1..10_000 {
        let name = if attempt == 1 { name.to_owned() } else { numbered(name, attempt) };
        let record = join(&info, &format!("{name}.trashinfo"));
        // Whoever makes the record owns the name.
        let made = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&record);
        let mut file = match made {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            made => made?,
        };
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", encoded(recorded), local_time());
        let to = join(&files, &name);
        let moved = file.write_all(text.as_bytes()).and_then(|()| platform::rename_without_replacing(path, &to));
        match moved {
            Ok(()) => return Ok(to),
            Err(e) => {
                let _ = std::fs::remove_file(&record);
                // A file without a record, left by something else.
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
    }
    Err(io::Error::other("the Trash has too many items with this name"))
}

/// "photo.2.jpg", "folder.2".
fn numbered(name: &str, number: u32) -> String {
    match name.rfind('.').filter(|dot| *dot > 0) {
        Some(dot) => format!("{}.{number}{}", &name[..dot], &name[dot..]),
        None => format!("{name}.{number}"),
    }
}

fn encoded(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn local_time() -> String {
    let now = crate::sync::unix_now() as libc::time_t;
    // SAFETY: `parts` is plain data, filled in from a valid time.
    let parts = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut parts);
        parts
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        parts.tm_year + 1900,
        parts.tm_mon + 1,
        parts.tm_mday,
        parts.tm_hour,
        parts.tm_min,
        parts.tm_sec
    )
}

fn decoded(text: &str) -> Option<String> {
    let (mut out, mut rest) = (Vec::with_capacity(text.len()), text.as_bytes());
    while let [byte, after @ ..] = rest {
        rest = after;
        if *byte != b'%' {
            out.push(*byte);
            continue;
        }
        let digits = std::str::from_utf8(rest.get(..2)?).ok()?;
        out.push(u8::from_str_radix(digits, 16).ok()?);
        rest = &rest[2..];
    }
    String::from_utf8(out).ok()
}

/// By the Trash's own record: absolute in the home folder's, relative to
/// the drive on others.
pub(super) fn is_from(trashed: &str, original: &str) -> bool {
    let Some(trash) = paths::parent(trashed).filter(|f| paths::name(f) == "files").and_then(paths::parent) else {
        return false;
    };
    let record = std::fs::read_to_string(format!("{trash}/info/{}.trashinfo", paths::name(trashed)));
    let path = record.ok().and_then(|r| r.lines().find_map(|l| l.strip_prefix("Path=")).and_then(decoded));
    let Some(path) = path else { return false };
    let path = if path.starts_with('/') {
        path
    } else {
        // "$top/.Trash-1000" or "$top/.Trash/1000".
        let folder = paths::parent(trash).unwrap_or("/");
        let top = if paths::name(folder) == ".Trash" { paths::parent(folder).unwrap_or("/") } else { folder };
        join(top, &path)
    };
    let folder = paths::parent(original).map(paths::canonical).unwrap_or_default();
    path == original || path == join(&folder, paths::name(original))
}

/// Drops the record of something that left `files/`.
pub(super) fn forget(trashed: &str) {
    let Some(files) = paths::parent(trashed).filter(|f| paths::name(f) == "files") else { return };
    if let Some(trash) = paths::parent(files) {
        let _ = std::fs::remove_file(format!("{trash}/info/{}.trashinfo", paths::name(trashed)));
    }
}

pub(super) fn empty(drives: &[String]) -> io::Result<usize> {
    Ok(empty_one(&home()) + drives.iter().map(|d| empty_one(d)).sum::<usize>())
}

/// Returns how much couldn't be removed.
fn empty_one(trash: &str) -> usize {
    let mut failed = 0;
    let (files, info) = (join(trash, "files"), join(trash, "info"));
    match delete_inside(&files) {
        Ok(count) => failed += count,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        // One drive's trouble doesn't keep the others full.
        Err(_) => failed += 1,
    }
    // Records only, and only of what's really gone.
    let records = if is_real_folder(&info) { paths::names_in(&info) } else { Vec::new() };
    for record in records {
        let Some(name) = record.strip_suffix(".trashinfo") else { continue };
        if std::fs::symlink_metadata(join(&files, name)).is_err() {
            let _ = std::fs::remove_file(join(&info, &record));
        }
    }
    for rest in ["expunged", "directorysizes"] {
        let _ = remove(join(trash, rest).as_ref());
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_paths_follow_the_specification() {
        assert_eq!(
            (numbered("a.jpg", 2).as_str(), numbered(".env", 3).as_str(), numbered("dir", 2).as_str()),
            ("a.2.jpg", ".env.3", "dir.2")
        );
        assert_eq!(encoded("/home/me/a b%ü"), "/home/me/a%20b%25%C3%BC");
        assert_eq!(decoded("/home/me/a%20b%25%C3%BC").as_deref(), Some("/home/me/a b%ü"));
        assert_eq!((decoded("a%2"), decoded("a%zz"), decoded("%FF")), (None, None, None));
        assert_eq!(local_time().len(), 19);
    }

    #[test]
    fn keeps_both_of_two_files_with_one_name_and_puts_them_back() {
        let dir = tempfile::tempdir_in(paths::home()).unwrap();
        let root = paths::canonical(dir.path().to_str().unwrap());
        let trash = join(&root, "trash");
        let file = join(&root, "sub/x.txt");
        let mut put = Vec::new();
        for text in ["one", "two"] {
            std::fs::create_dir_all(join(&root, "sub")).unwrap();
            std::fs::write(&file, text).unwrap();
            put.push(put_in(&trash, &file, &file).unwrap());
        }
        assert_eq!(put, [join(&trash, "files/x.txt"), join(&trash, "files/x.2.txt")]);
        let record = std::fs::read_to_string(join(&trash, "info/x.2.txt.trashinfo")).unwrap();
        assert!(
            record.starts_with("[Trash Info]\nPath=/") && record.contains("/sub/x.txt\nDeletionDate=2"),
            "{record}"
        );
        std::fs::remove_dir(join(&root, "sub")).unwrap();
        super::super::restore(&put[1], &file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        assert!(!paths::exists(&join(&trash, "info/x.2.txt.trashinfo")));
        // Something is there now: nothing moves.
        assert!(super::super::restore(&put[0], &file).is_err());
        assert_eq!(std::fs::read_to_string(&put[0]).unwrap(), "one");
    }

    /// A drive someone hands you can hold links where its Trash should be.
    #[test]
    fn emptying_never_follows_a_link_out_of_the_trash() {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::canonical(dir.path().to_str().unwrap());
        let mine = join(&root, "Documents");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(join(&mine, "letter"), "x").unwrap();
        std::fs::write(join(&mine, "gone.trashinfo"), "x").unwrap();
        let trash = join(&root, "drive/.Trash-1");
        std::fs::create_dir_all(&trash).unwrap();
        for name in ["files", "info"] {
            std::os::unix::fs::symlink(&mine, join(&trash, name)).unwrap();
        }
        assert_eq!(empty_one(&trash), 1);
        assert_eq!(paths::names_in(&mine).len(), 2);
        // A real one empties, and keeps what isn't a record.
        std::fs::remove_file(join(&trash, "files")).unwrap();
        std::fs::remove_file(join(&trash, "info")).unwrap();
        for file in ["files/a/b", "info/a.trashinfo", "info/notes"] {
            let file = join(&trash, file);
            std::fs::create_dir_all(paths::parent(&file).unwrap()).unwrap();
            std::fs::write(file, "x").unwrap();
        }
        assert_eq!(empty_one(&trash), 0);
        assert_eq!(
            (paths::names_in(&join(&trash, "files")).len(), paths::names_in(&join(&trash, "info"))),
            (0, vec!["notes".to_owned()])
        );
    }

    #[test]
    fn a_reused_name_is_not_what_was_taken() {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::canonical(dir.path().to_str().unwrap());
        let (a, b) = (join(&root, "a/dist"), join(&root, "b/dist"));
        for folder in [&a, &b] {
            std::fs::create_dir_all(folder).unwrap();
        }
        // On a drive, records are relative to its top.
        let trash = join(&root, ".Trash-1");
        let to = put_in(&trash, &a, "a/dist").unwrap();
        assert!(is_from(&to, &a) && !is_from(&to, &b));
        empty_one(&trash);
        assert!(!is_from(&to, &a));
        assert_eq!(put_in(&trash, &b, "b/dist").unwrap(), to);
        assert!(is_from(&to, &b) && !is_from(&to, &a));
    }
}
