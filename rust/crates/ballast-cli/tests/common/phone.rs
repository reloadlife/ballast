//! A phone that's a folder on this computer, for tests on Linux.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Answers as GVfs 1.54 did for a phone that's a folder here, and writes
/// down what it was asked. Its phone is mounted once someone mounts it, and
/// as with GVfs, sizes and dates are remembered until it's let go.
const GIO: &str = r#"#!/bin/sh
cd "$(dirname "$0")/.." || exit 1
echo "$*" >> asked
for last; do :; done
root=mtp://Google_Pixel_9_123/
path="phone/${last#"$root"}"
fail() { echo "gio: $last: $1" >&2; exit 2; }
needs_mount() { [ -e mounted ] || fail "The specified location is not mounted"; }
remembered() {
    memory="remembered/$(echo "$1" | tr / _)"
    [ -e "$memory" ] || { mkdir -p remembered; stat -c '%s %Y %i' "$1" > "$memory"; }
    cat "$memory"
}
row() { set -- "$1" "$2" $(remembered "$1")
    printf '%s%s\t%s\t(%s)\ttime::modified=%s access::can-delete=TRUE id::file=%s\n' \
    "$root" "${1#phone/}" "$3" "$2" "$4" "$5"; }
case "$1 $2" in
"mount -li")
    printf "Volume(0): Pixel 9\n  Type: GProxyVolume (GProxyVolumeMonitorMTP)\n  ids:\n"
    printf "   unix-device: '/dev/bus/usb/001/024'\n  activation_root=%s\n" "$root"
    [ -e mounted ] && printf "Mount(1): Pixel 9 -> %s\n  default_location=%s\n" "$root" "$root" ;;
"mount -u") [ -e in-use ] && fail "Mount is busy"; rm -rf mounted remembered ;;
mount*) [ -e refuses ] && fail "Unable to open MTP device"; touch mounted ;;
list*) needs_mount; path="${path%/}"
    for f in "$path"/*; do
        if [ -d "$f" ]; then row "$f" directory; elif [ -e "$f" ]; then row "$f" regular; fi
    done ;;
info*) needs_mount; [ -e "$path" ] || fail "File not found"
    printf 'attributes:\n  standard::size: %s\n  time::modified: %s\n  id::file: %s\n' $(remembered "$path") ;;
copy*) needs_mount; cp "phone/${2#"$root"}" "$last"
    [ -e cuts ] && printf x > "$last"
    # While this one is copied, someone crops another on the phone.
    case "$2" in *PXL_2*) [ -e crops ] && printf cropped > phone/Internal/DCIM/Camera/PXL_1.jpg ;; esac ;;
remove*) needs_mount; rm "$path" || fail "refused" ;;
esac
exit 0
"#;

pub struct Phone {
    pub dir: tempfile::TempDir,
}

#[allow(dead_code)]
impl Phone {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, bytes: &[u8]| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        };
        write("bin/gio", GIO.as_bytes());
        std::fs::set_permissions(dir.path().join("bin/gio"), std::fs::Permissions::from_mode(0o755)).unwrap();
        for (file, text) in [("busnum", "1"), ("devnum", "24"), ("idVendor", "18d1"), ("product", "Pixel 9")] {
            write(&format!("usb/1-1/{file}"), text.as_bytes());
        }
        write("usb/1-1:1.0/interface", b"MTP\n");
        write("phone/Internal/DCIM/Camera/PXL_1.jpg", &[1; 3000]);
        write("phone/Internal/DCIM/Camera/PXL_2.mp4", &[2; 5000]);
        write("phone/Internal/Android/private.jpg", &[3; 10]);
        write("out/PXL_1.jpg", b"mine");
        Self { dir }
    }

    /// What makes Ballast see it.
    pub fn environment(&self) -> Vec<(&'static str, String)> {
        let path = |name: &str| self.dir.path().join(name).to_str().unwrap().to_owned();
        let folders = format!("{}:{}", path("bin"), std::env::var("PATH").unwrap());
        // A terminal, or the login shell is asked for its PATH.
        let terminal = ("TERM", "dumb".to_owned());
        vec![("PATH", folders), terminal, ("BALLAST_USB_DEVICES", path("usb")), ("BALLAST_DATA_DIR", path("data"))]
    }

    pub fn asked(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.dir.path().join("asked")).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    pub fn has(&self, path: impl AsRef<Path>) -> bool {
        self.dir.path().join(path).exists()
    }
}
