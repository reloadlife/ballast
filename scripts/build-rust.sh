#!/bin/sh
# Builds the Rust engine (rust/crates/ballast-ffi) that the app links, into
# rust/target/app. Run it before `swift build`, and again after changing
# anything in rust/. ARCHS="arm64 x86_64" makes a universal library; the
# default is this Mac's.
set -e
cd "$(dirname "$0")/../rust"

# Xcode and launchers start without the shell's PATH.
PATH="$PATH:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin"
if ! command -v cargo >/dev/null 2>&1; then
    echo "error: Ballast's engine is written in Rust, which isn't installed. Install it from https://rustup.rs, then run this again." >&2
    exit 1
fi

# The same as Package.swift, or the linker warns about every object.
export MACOSX_DEPLOYMENT_TARGET=26.0
OUT=target/app
mkdir -p "$OUT"
set --
for arch in ${ARCHS:-$(uname -m)}; do
    case "$arch" in
        arm64) triple=aarch64-apple-darwin ;;
        x86_64) triple=x86_64-apple-darwin ;;
        *) echo "error: unknown architecture $arch" >&2; exit 1 ;;
    esac
    # Homebrew's Rust has no rustup and only this Mac's target.
    if command -v rustup >/dev/null 2>&1; then rustup target add "$triple" >/dev/null 2>&1 || true; fi
    if [ ! -d "$(rustc --print target-libdir --target "$triple")" ]; then
        echo "error: this Rust can't build for $arch. Install Rust from https://rustup.rs (Homebrew's only builds for this Mac), then run this again." >&2
        exit 1
    fi
    cargo build --release --locked --package ballast-ffi --target "$triple"
    set -- "$@" "target/$triple/release/libballast_ffi.a"
done
lipo -create "$@" -output "$OUT/libballast_ffi.a.new"

# Two copies of SQLite in one process corrupt a database both have open:
# the library has to call the system's, as the app does.
if nm -gU "$OUT/libballast_ffi.a.new" 2>/dev/null | grep -q " _sqlite3_"; then
    echo "error: the Rust engine was built with its own copy of SQLite" >&2
    exit 1
fi
mv "$OUT/libballast_ffi.a.new" "$OUT/libballast_ffi.a"

# See Sources/CBallast/CBallast.c. Left alone when nothing changed, so
# nothing is compiled again.
checksum="#define BALLAST_LIBRARY_CHECKSUM \"$(shasum -a 256 "$OUT/libballast_ffi.a" | cut -d ' ' -f 1)\""
if [ "$(cat "$OUT/checksum.h" 2>/dev/null)" != "$checksum" ]; then
    echo "$checksum" > "$OUT/checksum.h"
fi
