# Ballast, drawn with Libbhoo

The next app for Linux and Windows. It gets the pages of [`ballast-desktop`](../ballast-desktop) one at a time, and takes over once it has them all. Until then it isn't part of a release.

It has fifteen pages so far:

- **Home**: what's free, what fills the disk, as a block you can look around, and what's worth doing about it. What another page would settle joins the list with that page.
- **Clean Up**: everything that can go, by kind, with why. Tick, confirm, and see what came back; Put Back returns what went to the Trash.
- **Explorer**: the disk map, the folders, large files, hotspots, search, the export, and "Add to Clean Up".
- **What Grew**: free space over time, and the folders that grew since yesterday, last week or last month. Look at one in the Explorer, or add it to Clean Up.
- **Duplicates**: large files with the same contents, compared only when asked. One copy of each stays, and the others go to the Trash after a yes.
- **Unused Apps**: what's installed, and when each app was last opened where the system keeps a record. One goes through what installed it, and only after its name was typed.
- **Media**: what music and media apps keep. Some can be cleaned from here; for the rest it says how the app does it.
- **System Data**: what's outside the home folder and the apps, with what cleans each part, and deleted files that programs still have open.
- **Snapshots**: what Snapper, Timeshift, ZFS, Btrfs and Windows keep, what it takes, and removing some through the tool that made them. Where only an administrator may, it gives the command.
- **Drives**: each other drive with its space and its last scan. Scan it, look around it in the Explorer, find its build folders to clean, or forget it. It shows what can't be scanned, and why.
- **Phone**: photos and videos on a phone or camera connected by cable. Copy them to a folder, and delete them from the phone only after the word was typed. It's looked for when the page opens, and let go when it's left.
- **History**: the last cleanups, what was in them, and Put Back for as long as it's in the Trash.
- **Projects**: each repository, or folder with build output, with what its builds take up and when it last changed. Clean them from there, and look through the extra Git worktrees. One is removed by Git after a yes, and only when nothing in it would be lost.
- **Performance**: how busy the computer is, what slows it down, and every app with its helpers, which can be quit from there. Under it, the last week's readings and the temperatures. It measures every two seconds while the page is open and the window is in front, and nothing otherwise. Holding a fan at a speed stays with the `ballast` command.
- **Health**: what the system says about its drives, encryption, firewall and updates, and known vulnerabilities in installed packages. Those are looked up online only after a yes, each time. Home shows what needs attention.

Around them are the sidebar, the scan with its progress, and the first start. `Ctrl+1` to `Ctrl+9` open the first nine pages, `Ctrl+F` searches it, `Ctrl+R` scans again and `Ctrl+Q` quits.

What the pages decide and say is in [`ballast-app`](../ballast-app), which both apps use. This one only draws it, with [Libbhoo](https://github.com/reloadlife/spectreos/tree/main/codes/libs/libbhoo).

```bash
./fetch-libbhoo.sh   # once, and after the commit in it changes
cargo run --release
cargo run -- --check # draws one frame and exits
```

It's a workspace of its own, so that building the rest never needs Libbhoo. On Linux it needs OpenGL ES 3 to run, and nothing extra to build.

On Windows, put ANGLE's `libEGL.dll` and `libGLESv2.dll` next to the program where the graphics driver has no OpenGL of its own, as in a virtual machine.

Libbhoo is GPL-3.0-only, and Ballast AGPL-3.0-only. Section 13 of both licenses allows using them together.
