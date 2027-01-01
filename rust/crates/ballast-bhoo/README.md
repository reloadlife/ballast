# Ballast, drawn with Libbhoo

The next app for Linux and Windows. It gets the pages of [`ballast-desktop`](../ballast-desktop) one at a time, and takes over once it has them all. Until then it isn't part of a release.

It has one page so far: Explorer, with the disk map, the folders, large files, hotspots, search and the export. "Add to Clean Up" and other drives come with their own pages.

What the pages decide and say is in [`ballast-app`](../ballast-app), which both apps use. This one only draws it, with [Libbhoo](https://github.com/reloadlife/spectreos/tree/main/codes/libs/libbhoo).

```bash
./fetch-libbhoo.sh   # once, and after the commit in it changes
cargo run --release
cargo run -- --check # draws one frame and exits
```

It's a workspace of its own, so that building the rest never needs Libbhoo. On Linux it needs OpenGL ES 3 to run, and nothing extra to build.

On Windows, put ANGLE's `libEGL.dll` and `libGLESv2.dll` next to the program where the graphics driver has no OpenGL of its own, as in a virtual machine.

Libbhoo is GPL-3.0-only, and Ballast AGPL-3.0-only. Section 13 of both licenses allows using them together.
