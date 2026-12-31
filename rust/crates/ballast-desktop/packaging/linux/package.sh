#!/usr/bin/env bash
# Makes a tarball and a .deb with the app and the `ballast` command.
#   package.sh <folder with both programs> <folder for the results>
set -euo pipefail

programs=$(cd "$1" && pwd)
mkdir -p "$2"
out=$(cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
rust=$(cd "$here/../../../.." && pwd)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$rust/Cargo.toml")
arch=$(dpkg --print-architecture)
id=dev.mamad.ballast
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

place() { # <root> <prefix>: the same files, wherever they go
  install -Dm755 -t "$1$2/bin" "$programs/ballast-desktop" "$programs/ballast"
  install -Dm644 "$here/$id.desktop" "$1$2/share/applications/$id.desktop"
  install -Dm644 "$here/$id.png" "$1$2/share/icons/hicolor/256x256/apps/$id.png"
}

name=ballast-desktop-$version-linux-$(uname -m)
python3 "$here/../third-party.py" "$work/THIRD-PARTY.txt"

place "$work/$name" ""
install -Dm644 "$rust/../LICENSE" "$work/$name/LICENSE"
install -Dm644 "$here/../../LICENSES.md" "$work/$name/LICENSES.md"
install -Dm644 "$work/THIRD-PARTY.txt" "$work/$name/THIRD-PARTY.txt"
tar -C "$work" --owner=0 --group=0 --sort=name -czf "$out/$name.tar.gz" "$name"

deb=$work/deb
place "$deb" /usr
docs=$deb/usr/share/doc/ballast-desktop
install -Dm644 "$here/../../LICENSES.md" "$docs/LICENSES.md"
gzip -9nc "$work/THIRD-PARTY.txt" | install -Dm644 /dev/stdin "$docs/THIRD-PARTY.txt.gz"
cat > "$docs/copyright" <<TEXT
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Ballast
Source: https://github.com/reloadlife/ballast

Files: *
Copyright: Mohammad Mahdi Afshar
License: AGPL-3.0-only
 The full text is at https://www.gnu.org/licenses/agpl-3.0.txt
TEXT
chmod 644 "$docs/copyright"

# What the program links to, worked out from the file itself.
mkdir -p "$work/shlibs/debian"
touch "$work/shlibs/debian/control"
needs=$(cd "$work/shlibs" && dpkg-shlibdeps -O "$deb/usr/bin/ballast-desktop" "$deb/usr/bin/ballast" 2>/dev/null | sed 's/^shlibs:Depends=//')
mkdir -p "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<TEXT
Package: ballast-desktop
Version: $version
Architecture: $arch
Maintainer: Mohammad Mahdi Afshar <noreply@github.com>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: $needs, libvulkan1
Recommends: mesa-vulkan-drivers | vulkan-icd, xdg-desktop-portal
Section: utils
Priority: optional
Homepage: https://github.com/reloadlife/ballast
Description: See what fills your disk, and clean what's safe to remove
 Ballast measures every folder, shows what uses the space, and gives each
 thing that could go a verdict and a reason. Cleaning moves to the Trash,
 and Put Back returns it. The ballast command does the same in a terminal.
TEXT
dpkg-deb --build --root-owner-group -Zxz "$deb" "$out/ballast-desktop_${version}_$arch.deb" >/dev/null
ls -l "$out"
