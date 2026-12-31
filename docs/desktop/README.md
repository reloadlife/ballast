# Ballast for Linux and Windows

The app in `rust/crates/ballast-desktop`, made with [GPUI](https://github.com/zed-industries/gpui) on top of the same engine as the `ballast` command. The Mac keeps its SwiftUI app.

| | |
|---|---|
| ![Home](home-light.png) | ![Clean Up](clean-up-dark.png) |
| ![Explorer](explorer-light.png) | ![Duplicates](duplicates-dark.png) |
| ![Phone](phone-light.png) | ![Deleting from a phone](phone-confirm-dark.png) |

Every page, in light and dark, is in this folder.

## What it does

| Page | |
|---|---|
| Home | Free space, what fills the disk, and what's worth doing about it |
| Clean Up | Everything that could go, with a verdict and a reason; tick, confirm once, see what came back, Put Back. Measure turns "up to" into a figure |
| Explorer | Folders with their sizes, as a map and a list; search; the largest files; hotspots, where space concentrates; saving a list as CSV or JSON |
| What Grew | Folders that grew since yesterday, last week or last month |
| Duplicates | Large files with the same contents; pick the copy that stays |
| Unused Apps | Installed apps and when the system last saw each open; uninstalling one through apt, Flatpak, Windows or whatever installed it, after showing what goes with it |
| Media | What media apps keep. On Linux and Windows the engine only knows Spotify so far |
| System Data | What's outside your home folder and the apps, what couldn't be measured, and deleted files a program still has open |
| Snapshots | Snapper's, Timeshift's and ZFS's, restore points and shadow copies: what they take, why some stay, and removing the others. Without an administrator it shows the command |
| Drives | Other drives, each with an index of its own, and the build folders on them |
| Phone | Photos and videos on a phone or camera connected by cable: copying them here, and deleting them there where the phone lets go of them |
| History | The last 20 cleanups, with Put Back |
| Projects | Repositories, what their builds take, and extra Git worktrees |
| Homebrew | Installed packages, updates, uninstalling one or everything nothing needs, where Homebrew is installed |
| Performance | Processor, memory, disk, network and the busiest apps, what stood out in the last day, every temperature and fan; measured only while you look |
| Health | What the system says about its drives and its security; known vulnerabilities, asked online only after a yes each time |
| Settings | Protected and excluded folders, the low-space warning, cleaning on its own every day or now, light or dark |

Holding a fan at a speed stays with the command line: it needs an administrator, and has to give the fan back however it ends. The Performance page shows the command where a fan can be held.

Cleaning goes through the engine's `Cleaner`, to the Trash unless you choose otherwise, and is written to the history item by item. Git removes worktrees and Homebrew its packages; neither is in the history or the Trash. Deleting for good, removing a worktree and forcing an app to quit take a tick at "I understand this can't be undone" first.

Photos on a phone, snapshots and apps are gone for good too, and aren't in the history. There the question lists everything that goes, and in place of the tick you type the same words the `ballast` command asks for. A phone is looked for when you open its page or ask, never on a timer, and let go when you leave.

## Keys

| | |
|---|---|
| Ctrl+1 … Ctrl+9 | Open a page |
| Ctrl+F | Search: in Clean Up there, elsewhere in the Explorer |
| Ctrl+R, F5 | Scan again |
| Ctrl+, | Settings |
| Tab, Shift+Tab | Move between controls |
| Arrows, Enter, Backspace | Move in the sidebar and the Explorer |
| Esc | Close a question without answering it |
| Ctrl+Q | Quit; a cleanup finishes its item first |

## What it costs

Measured on Linux with software rendering, release build, on a disk with 24 suggestions:

| | |
|---|---|
| Window on screen | about 0.2 s |
| Idle, Wayland | 0.02% of one core |
| Idle, X11 | 0.48% of one core: GPUI's X11 backend wakes at the screen's refresh rate, and draws nothing |
| Memory | about 67 MB of its own; 195 MB resident with the software renderer and its libraries |
| Performance page, X11 | 1.4% of one core while it is open and in front |
| Program | 41 MB; the .deb is 14 MB with the `ballast` command |

Nothing in it is animated. It redraws when something changed, reads the index only when asked, and starts no timers but the one on the Performance page, which stops when you leave the page or the window.

## Building

Linux needs a Vulkan driver to run, and these to build: `libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libfontconfig-dev`.

```sh
cd rust
cargo run -p ballast-desktop --release
cargo build -p ballast-desktop -p ballast-cli --release
crates/ballast-desktop/packaging/linux/package.sh target/release out   # a tarball and a .deb
```

The packages have the `ballast` command too: as `/usr/bin/ballast` from the .deb, in `bin` in the tarball and in `cli` in the zip.

The "Rust" workflow builds the Linux packages and a Windows zip for every push and keeps them for 14 days, and a release carries them. Their version is the one in `rust/Cargo.toml`. `rust/crates/ballast-desktop/LICENSES.md` lists what's in it from others.

A page is one file in `src/pages` with a `PAGE`, and its line in `src/pages/mod.rs`. What it decides and says belongs in `src/logic`, which has no GPUI in it and is tested.
