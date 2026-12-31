//! Linux's mount table, as text: read there, tested everywhere.

/// A line of /proc/self/mountinfo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// The part of the file system that's mounted: "/", or a subvolume.
    pub root: String,
    pub path: String,
    pub fs_type: String,
    /// "/dev/nvme0n1p2", or whatever the file system calls its source.
    pub source: String,
    pub read_only: bool,
}

pub(crate) fn parse_mounts(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (before, after) = line.split_once(" - ")?;
            let mut before = before.split(' ').skip(3);
            let (root, path, options) = (before.next()?, before.next()?, before.next()?);
            let mut after = after.split(' ');
            let (fs_type, source) = (after.next()?, after.next()?);
            Some(Mount {
                root: unescaped(root),
                path: unescaped(path),
                fs_type: fs_type.to_owned(),
                source: unescaped(source),
                read_only: options.split(',').any(|o| o == "ro"),
            })
        })
        .collect()
}

/// Spaces, tabs, newlines and backslashes are written as octal: `\040`.
fn unescaped(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'\\').then(|| text.get(at + 1..at + 4)).flatten();
        if let Some(byte) = code.and_then(|c| u8::from_str_radix(c, 8).ok()) {
            out.push(byte);
            at += 4;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The mount holding `path`: the deepest one, and of those stacked on one
/// folder the last, which hides the others.
pub fn mount_of<'a>(path: &str, mounts: &'a [Mount]) -> Option<&'a Mount> {
    mounts.iter().filter(|m| m.path == path || crate::paths::is_inside(path, &m.path)).max_by_key(|m| m.path.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_mount_table() {
        let text = "22 1 0:21 /@ / rw,relatime shared:1 - btrfs /dev/nvme0n1p2 rw,ssd\n\
                    90 22 8:1 / /media/My\\040Drive ro,nosuid shared:2 master:1 - ext4 /dev/sda1 ro\n\
                    nonsense\n";
        let mounts = parse_mounts(text);
        assert_eq!((mounts.len(), mounts[0].root.as_str()), (2, "/@"));
        assert_eq!((mounts[1].path.as_str(), mounts[1].read_only), ("/media/My Drive", true));
        assert_eq!(mount_of("/media/My Drive/x", &mounts).unwrap().fs_type, "ext4");
        assert_eq!(mount_of("/media/My Drives", &mounts).unwrap().fs_type, "btrfs");
    }
}
