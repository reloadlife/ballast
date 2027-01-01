# The Rust core

Ballast's engine is moving to Rust so that one implementation serves macOS, Linux and Windows. The Mac app stays SwiftUI; a command-line tool and a [GPUI app for Linux and Windows](desktop/README.md) use the same core.

```
rust/crates/ballast-core   the engine: scanner, index, safety rules, cleaning
rust/crates/ballast-cli    `ballast`, on all three systems
rust/crates/ballast-ffi    the C interface the Mac app links
rust/crates/ballast-app    what the apps for Linux and Windows decide and say
rust/crates/ballast-desktop  the app for Linux and Windows, drawn with GPUI
rust/crates/ballast-bhoo   the next one, drawn with Libbhoo
```

`ballast-bhoo` gets the pages one at a time and takes over once it has them all. It's a workspace of its own, which [its README](../rust/crates/ballast-bhoo/README.md) tells how to build.

The Swift engine in `Sources/Ballast/Engine` is what it's checked against. On macOS both use the same files in `~/Library/Application Support/Ballast`, in the same formats and under the same lock. `BALLAST_DATA_DIR` points the command line somewhere else for trials.

## It must not wear out the machine

This is a requirement, checked like any other: `tests/limits.rs` fails when a scan uses more memory or writes more than it should. Scanning 40,000 folders with 80,000 names of hard-linked files takes 6 MB of memory and writes the 3.6 MB index once; asking questions writes nothing.

| Resource | Rule |
|---|---|
| Hard disk | A spinning disk is read by one thread: parallel reads make the head seek. |
| SSD | Scanning writes nothing, not even access times. A full scan writes the index once, in order. An update writes only rows that changed. Small files are saved only when their content differs. |
| Processor | At most half the cores, 8 at the most. Small updates start no threads. Unattended runs use idle priority for processor and disk. |
| Memory | About 24 bytes and the name for each folder during a scan, 16 for each name of a file that has several, plus SQLite's cache. Other files are counted, not kept. 419,000 folders with 500,000 such names peak at 38 MB on Linux. |
| Graphics | The core and the command line never use it. |
| Battery | Nothing polls. Work happens when asked for, or on a schedule the person turned on. |

## Where things are

| Module | What it does |
|---|---|
| `walker`, `scan`, `index`, `changelog` | Measuring a disk and keeping its index current |
| `reader`, `suggestions`, `catalog`, `artifacts`, `knowledge` | What's in the index, what could be cleaned, and what a path is |
| `duplicates`, `growth`, `export` | Files with the same contents, what grew since an earlier day, and lists as files |
| `sharing`, `unshared` | Clones and hard links, and what cleaning something really gives back |
| `safety`, `apps`, `volumes` | Whether something may go: the rules, open and installed apps, drives |
| `cleaner`, `trash`, `history`, `locks` | Removing it, and putting it back |
| `suggestions/*` | One file for each source of suggestions: temporary folders, agents, models, Android… |
| `apps::unused`, `installers`, `media`, `system_data`, `open_deleted` | What people look into one by one, outside the list |
| `snapshots` | Time Machine's local snapshots on macOS; Snapper's, Timeshift's and ZFS's on Linux, restore points and shadow copies on Windows |
| `disk_images` | Mounted images, on macOS |
| `programs` | Apps on Linux and Windows, when the system saw them opened, and uninstalling them by what installed them |
| `status`, `readings`, `dates`, `format` | Figures other surfaces show |
| `homebrew`, `worktrees`, `projects` | Developer tools: packages, Git worktrees and what may go, projects with their build folders |
| `health`, `vulnerabilities` | Drives, encryption, firewall, updates; known vulnerabilities, asked online only with a person's yes |
| `findings` | What's worth doing now, from what the others return |
| `phone` | Photos and videos on a phone connected by cable: ImageCaptureCore, GVfs or Windows' portable devices |
| `autoclean`, `low_space`, `schedule`, `notify` | What runs with nobody watching: rules for unused build folders, the free-space warning, and the system's scheduler starting them |
| `admin_scan` | Measuring folders locked by permissions, as administrator |
| `command`, `docker`, `compaction`, `disk_images`, `temporary` | Tools and special files |
| `monitor` | Load, memory, network, battery, heat and fans, the apps behind it, their history, and quitting them |

Rules for changing it:

- **Safety first.** Verdicts come from `safety::Rules` and are checked again by `cleaner::Cleaner` right before anything goes. Nothing else removes files. No code path skips the Trash unless a person chose that.
- **The three systems are values.** `System` is passed in, so the rules for all three are tested on every machine. `cfg` is for system calls only.
- **Nothing reads the disk when the index knows.** Folder sizes come from `Reader`, never from a walk. No polling, no background threads that outlive the work, nothing written unless its content changed.
- **Files shared with the Mac app keep their format.** Unknown keys survive. Every read-modify-write holds a `FileLock` on that file.
- **Programs are run through `command::Run`**, with a time limit, never through a shell unless the command is one of Ballast's own strings. Never run what a repository's Git configuration names.
- **A command's JSON** has snake_case keys, sizes in bytes beside readable ones, and dates as ISO 8601.
- Clean through `Cleaner::clean_logged`, never `clean` alone: it writes each move down as it happens, so a cleanup that's cut off can still be undone. Note what came back with `TrashLog::mark_restored`.
- A folder is emptied without what needs a look, even when the folder itself is safe. A disk mounted at a folder counts as inside it.
- An IDE's `LocalHistory` is never a cache. On macOS this is stricter than the app's own rules.
- What's in the Trash under a name may not be what was put there: check with `trash::is_from` before moving it back.

## Snapshots on Linux and Windows

`ballast snapshots` lists them, `ballast snapshots remove <id>…` or `--oldest <count>` removes some, and `system-data` counts what they hold. The API for a page is in the docs of the `snapshots` module: `survey`, `plan`, a person's typed answer, `remove`.

| Made by | Listed with | Removed with | What they take |
|---|---|---|---|
| Snapper | `snapper list --disable-used-space` | `snapper delete` | Btrfs' quota groups, only if they're already on |
| Timeshift | `timeshift --list`, as administrator | `timeshift --delete` | The same |
| zfs-auto-snapshot | `zfs list` | `zfs destroy` of that one name, as it does itself | `used` for each, `usedbysnapshots` for all |
| System Restore | WMI's `SystemRestore`, as administrator | `SRRemoveRestorePoint` | Only for the whole drive, with its limit |
| `vssadmin`, Previous Versions | WMI's `Win32_ShadowCopy`, as administrator | `vssadmin delete shadows` | The same |
| Anything else | `btrfs subvolume list`, `zfs list`, WMI | Never: only shown | Where it's known |

- **Snapper's own "used space" is never asked for.** Working it out starts a quota rescan, which reads all of a disk's metadata. The kernel keeps the same figures in `/sys/fs/btrfs/<id>/qgroups`. Nothing switches quota groups on, and figures marked inconsistent, or of the simple kind, count as unknown.
- **What always stays:** the newest of each tool and place, so also the last restore point; what's marked important, mounted, started from or next to be, held or cloned; copies that can be written to, or that nobody can tell about; and the first half of a change that began less than a day ago. A pre/post pair goes in one piece.
- **It can't be undone,** so a person types it. Right before the first one goes, everything is looked at again: anything that isn't as it was shown stops it, since Snapper gives numbers out again. A mount in between keeps a snapshot. Control-C stops before the next one; a tool is never cut off halfway.
- **The tools are asked again afterwards.** Timeshift and Snapper can report success for a snapshot that's still there.
- **A tool that isn't set up isn't started,** and without an administrator Ballast shows the exact command. It never uses sudo itself. Where sudo started Ballast, the programs that called it are checked for an AI agent too, since sudo hides an agent's mark. run0 hides those programs as well, so it's refused with a pointer to sudo. On macOS they can't be checked: an agent that may use sudo and has a terminal passes for a person there.
- **A restore point may take other drives' copies along.** Windows doesn't say, so the ones made at the same moment are named before anything goes.
- **`timeshift --list` mounts its disk for a moment and writes a small log,** as always. There's no other way to its tags and notes.

## Uninstalling on Linux and Windows

`ballast apps` lists what `ballast uninstall` can remove. macOS uses `apps::unused`; the other two use `programs`, whose module docs have the calls an app needs. Ballast never deletes an app's folder: what installed it removes it.

| From | Listed with | What it would do | Removed with | Who asks |
|---|---|---|---|---|
| dpkg | `dpkg-query -S`, `-W` | `apt-get -s remove`, then `dpkg --simulate` with what that says | `dpkg --remove` with exactly those | pkexec |
| rpm | `rpm -qf` | `rpm -e --test` | `rpm -e` | pkexec |
| pacman | `pacman -Qo` and its records | `pacman -Rp` | `pacman -R` | pkexec |
| Flatpak | `flatpak list` | `flatpak uninstall`, which shows its list and takes no for an answer without a terminal | `flatpak uninstall -y` | Flatpak itself |
| Snap | snapd's files | `snap connections`, for who uses it | `snap remove` | pkexec |
| Windows installer | The registry, both views, computer and account | Only its uninstaller knows, and it says so | The program its key names, or `msiexec /X` | UAC |
| Windows package | The registry and the package's manifest | The one package, if `Get-AppxPackage` says it can go | `Remove-AppxPackage` | Nobody has to |

- **It's gone for good**, so the package's name is typed at a terminal, and every other package that goes with it too. Right before it runs, the preview is made again; if it says anything else, nothing happens. What comes to need the app while the password is typed stays too: dpkg, rpm and pacman refuse then, where apt would take more along.
- **What stays:** packages marked essential, protected or important, metapackages, whatever starts the desktop or the log-in screen, dnf's protected and apt's and pacman's held packages, and a list of names in `programs/needed.rs`. On Windows, parts of Windows, runtimes other programs share, and apps that hold a Linux system of WSL. If any of these would go along, the app stays. So does one that's open, one that another package needs (rpm, pacman, Snap), one apt would replace with something else, and one whose files the package manager can't list.
- **Without pkexec** the command to type is shown. Ballast never runs sudo here.
- **A removal has no deadline** and can't be cancelled from Ballast, nor with Control-C: a package manager stopped halfway leaves a broken system.
- **"Unused" takes a record.** On Linux that's GNOME's `application_state`, which has the apps whose windows were used, Flatpak and Snap ones included. Flatpak keeps no such record itself. On Windows it's UserAssist: what was started from Start, the taskbar or a folder. Access times don't count.
- **A record has to be one that would know.** An app isn't called unused when the record lacks one of the apps in its package, when it runs in a terminal, starts with the session or is open now, or when GNOME hasn't saved its file for a week. `--all` still shows the date. A program a script or another program starts is in neither record.
- **"Installed" is when it was last updated**, where that's all a package manager keeps.
- **Leftover data** is offered after, as a separate question, and goes to the Trash through `clean_logged`: only `~/.var/app/<id>` and `AppData/Local/Packages/<family>`, whose names say whose they are, and only once nothing installed has that name. Other apps' data stays: nothing says which folders are theirs. snapd and Windows delete an app's data themselves, and the preview says so.

## In the Mac app

`scripts/build-rust.sh` builds `ballast-ffi` into a static library, and `Package.swift` links it through `Sources/CBallast`. The contract is `rust/crates/ballast-ffi/include/ballast.h`; on the Swift side only the `RustEngine` files know about it. It calls the system's SQLite, as the app does: two copies in one process corrupt a database both have open, and the script and a test check there's one.

The Rust engine does everything below. `settings.json` can leave some of it, or with `[]` all of it, to the Swift engine it took over from. There's no switch in the app: this is the way back should something go wrong.

```json
"rustEngine": ["scan", "reading"]
```

| Name | What the Rust engine does |
|---|---|
| `scan` | Full scans, updates and rescans |
| `reading` | Questions about an index, and the suggestion list |
| `cleaning` | Cleaning. Both engines judge every path, again right before it goes, and the stricter verdict stands. A difference is logged as a fault. |

The `ballast` command is the one in `ballast-cli`, run by the app's own program: `main.swift` hands its arguments to `ballast_command_line`. A second program in the bundle would be another 9 MB to sign and update, macOS can't keep `Ballast` and `ballast` in one folder, and links and agents already start this one. `safety::ask_too` has the Swift rules asked wherever the command takes `Rules::current`. With any part above left to Swift, the nine commands Swift has are its own again. The scheduled runs (`--auto-clean`, `--check-space`, `--index`) are the app's: it has the notifications and the widget. `scripts/smoke-command.py` tries the command in the bundle, in CI.

`BALLAST_RUST=scan,cleaning` (or `all`, or `none`) does the same for one process, and `BALLAST_DISAGREEMENTS=<file>` collects verdicts that differ. CI runs every Swift test with each engine. On people's machines nothing is ever scanned twice to compare.

`Rust*Tests.swift` put the same folders, index, paths and cleanups to both. After changing a `Knowledge*.swift` table, write the Rust copy again:

```sh
BALLAST_WRITE_KNOWLEDGE=1 swift test --filter KnowledgeTableTests
```

`scripts/benchmark-scan.py` measures a full scan with each; the "Full scan benchmark" job has the figures.

## Settings changed while the Mac app is open

`ballast settings` and `ballast auto-clean` change the same `settings.json` and `autoclean.json` the app has in memory. The app takes such a change in when it comes to the front, before it cleans, and whenever the engine asks for a setting (`SharedSettings.swift`):

- **Noticing:** every writer replaces the file, so a changed one has another inode, size or date. That's one `stat` when the settings are used, with no watcher and no timer.
- **Saving:** only what was changed in the app is written, over what the file holds now, under the file's lock (`settings.json.lock`, `autoclean.json.lock`). Auto-clean's rules count one by one. Keys and rules it doesn't know stay.
- **A file that can't be read** changes nothing: the folders protected so far stay protected. Saving then writes what's known and keeps the broken one as `….unreadable.json`. When it couldn't be read from the start, nothing is saved over it, and the Rust engine cleans nothing until it's repaired or removed.

## Phones

`ballast phone` lists photos and videos on a phone or camera connected by cable, copies them, and deletes originals once their copies are whole. `phone/mod.rs` has the rules and the calls for an app, the same on all three systems.

| | Linux | Windows |
|---|---|---|
| Asked through | GVfs, with its `gio` command | The portable devices API |
| Needs | `gvfs-backends`, or `gvfs-gphoto2` and `gvfs-mtp` | Nothing; the Media Feature Pack on N editions |
| iPhone, iPad | List and copy | List and copy |
| Android, cameras | List, copy, delete | List, copy, delete |

- **Nothing runs while no phone is there.** Linux reads the kernel's list of USB devices, and starts `gio` only for a phone. Each folder is listed once, and on Android only `DCIM`, `Pictures` and `Movies`.
- **Not through GVfs's mounted folder.** Opening a file there loads all of it into memory when the phone is read over PTP. `gio copy` streams it to the disk.
- **An iPhone's originals aren't deleted** on Linux and Windows. It can convert photos on the way, and there nothing says whether it did, so no copy is known to stand for its original.
- **A copy arrives under a name of its own**, `.ballast-copying-…`, and gets the photo's name once it has the size the phone listed. An HEIC photo also has to start like one. Nothing that failed is left.
- **Right before the first deletion** the phone is opened anew, and the folders with those photos are listed again. A photo whose size or date isn't what was read stays: someone edited it since. GVfs and the libraries under it remember both for as long as a phone is mounted, so on Linux it's unmounted and mounted again. If that fails, as while another program has a file open there, nothing is deleted. Windows opens the phone anew too; whether its own driver then forgets what it knew isn't documented, and wasn't tried with a real phone. Photos edited while the deletion itself runs aren't noticed.
- **It counts as gone** only when the phone said so for that one file, and only after the copy, and on Linux its name in the folder, are on the disk itself. When the phone says nothing, because it was unplugged or took too long, that's counted apart as unknown.
- **Anything but all of it is a failure.** `ballast phone copy` and `delete` end with an error status when something stayed, failed, is unknown or was stopped, so a script doesn't go on.
- **A locked phone is an error that says what to tap.** Only macOS says when a phone is unlocked; elsewhere waiting for it would be polling.
- **A phone Ballast mounted is let go** when the command ends, and one a file manager mounted stays, or is mounted again after a deletion. A copy that's stopped with Control-C can leave it mounted, as GVfs finishes that file first.
- **Agents can only look**: `connected_phones` gives the totals.
- **On a Mac** photos aren't asked about again before they're deleted. Untested: whether deleting a photo there takes its RAW, edits or Live Photo video along, and whether those were copied whole. Only the photo's own copy is checked.

`BALLAST_USB_DEVICES` names another folder than `/sys/bus/usb/devices`, for trials on Linux.

## Stages

1. **Core and command line**, with every engine feature of the Mac app.
2. **Mac app uses the core**, by default since 0.20.0. The Swift engine goes once that has proved itself.
3. **Linux app** in GPUI: overview, explorer, build-folder cleanup. Its next version is drawn with Libbhoo.
4. **Windows app**, from the same code, with faster updates from the NTFS journal.

## Differences from the Swift engine

- **Rust keeps more.** An IDE's Local History is blocked, the folder around it and a tool's `logs` need a look, the inside of an app is blocked wherever it is, emptying a folder leaves what needs one, and a drive's `.Trashes` that is a link isn't followed. The Swift engine stays as it is until the port replaces it.

- **Hard links.** Swift counts a file with several names in whichever folder it reaches first. Here it's always the first in path order, so a scan gives the same answer every time. Totals are equal; single folders can differ.
- **Protected folders and auto-clean's rules stay in one place** under the home folder on Linux and Windows. `XDG_DATA_HOME` and `LOCALAPPDATA` move everything else, not these, and the account's own protected folders always count too, even in a trial. `auto-clean run --scheduled` only follows the account's own rules.
- **Settings that can't be read are an error**, not the defaults: the defaults would forget which folders are protected.
- **Names that aren't valid Unicode** are shown with `�` and never acted on.
- **The monitor's history is written every two minutes**, not every 15 seconds, and a sample the app saved in the same 15 seconds isn't saved twice. Drive temperatures are read once a minute at most, so drives can sleep.
- **Holding a fan lasts only as long as the command.** Swift leaves it held. Here the fans go back to automatic when the command ends, is killed, something else changes them, the processor reaches 92 °C, or any part gets near its own limit. Only one hold runs at a time, and a graphics card keeps its own fan.
- **The system's own processes can't be quit**, even those of this account, such as Finder.
- **Screen recordings and big databases come from the index's list of big files**, so they're missing until a full scan has made one.
- **An Android virtual device whose settings can't be read** keeps every system image: any of them may be in use.
- **Commands for a repository or a model server that names a program or another computer aren't offered**: Git LFS where the repository's own settings could, `ollama rm` with a remote `OLLAMA_HOST`.
- **`git lfs prune` checks every object with the server**, those no commit uses any more too: otherwise it deletes the only copy of a file that was committed, amended away and never uploaded. It's offered only when Git LFS can do that and every setting of the repository is on a short list of harmless ones, without a `.lfsconfig`, which could name another server to ask.
- **Anything inside an app stays**, wherever the app is, not just in /Applications.
- **When an app was installed** is taken from when its folder last changed on this disk, not from Finder's "Date Added". It's never earlier, so an app isn't called unused too soon.
- **Installers include Linux's and Windows' own kinds** (`.deb`, `.rpm`, `.msi`, `.msix`, "setup" programs).
- **Clones on Linux.** Btrfs and XFS say that a block is shared, not by how many files, and ReFS and ZFS don't say which are. What isn't known counts as shared, so "at least" is never too much, but two clones cleaned together aren't promised either.
- **A copy to remove is checked again.** Duplicates only go while the kept copy and the one leaving are the very files that were compared. A copy in the Trash can't be the one to keep.
- **Never keep a copy that cleaning would take.** One in a cache, a build folder, a temporary folder or anything else on the list isn't kept by default, and is refused while another copy is somewhere lasting. If all of them are in such places, nothing is suggested. Swift only avoids Downloads, the Desktop and the Trash, so the kept copy can go with the next cleanup there; this is stricter on purpose.
- **Growth writes only sizes that changed**, not the whole day's list again.
- **Safe to clean has two ends.** What's certain, as in the app, and the most it can be, so items nobody has measured yet don't read as 0. status.json has the second as `safeToCleanUpTo`.
- **A drive is checked again before each item**: still connected, still the one its index is for, and writable.
- **Linux and Windows have no change log Ballast can read** without extra rights, so an update there is a full scan.
- **Only clearly public packages are sent to OSV**, on purpose stricter than Swift, which sends every name it finds. What a private registry, a path, a repository, `GOPRIVATE`, a replaced module or an index of someone's own could explain is counted and left out, and so is a lockfile entry that doesn't say where it's from. It takes a person's yes at a terminal, each time.
- **An older version of a tool stays while a command in `~/.local/bin` starts it**, for someone who went back to it. Swift only looks at the numbers.
- **Build output with a repository in it stays**, wherever in it that is, unless a package manager cloned it (`.build/checkouts`, `_deps`, `.terraform/modules`). Swift looks two folders down, and only for worktrees.
- **A worktree stays for more reasons**, on purpose stricter than Swift: a repository or worktree inside a build folder (or one too big to look through), files marked skip-worktree or assume-unchanged, a rebase or merge that hasn't finished, and a config that points Git's checks at another folder.
- **Two photos copied to one file delete neither original**, and a file that was there before never counts as a copy.
- **Worktrees say what's on no remote.** It doesn't stop a removal, since the branch stays, but whoever decides sees it.
- **A moved photo's copy is on the disk itself** before the phone is told to delete the original, not only in the system's cache.
- **Auto-clean looks at each project on the disk** once, right before its first folder goes: the index only proposes. It leaves a project alone when nobody can tell when it last changed: something in it is dated more than a day ahead, can't be read or is on another disk. Changes in excluded folders count too. The Swift app goes by the index alone, where a date in the future counts as none and excluded folders are missing, so it can take a project in use for an old one.
- **A yes to auto-clean covers what was shown**, and how: a folder whose rule changed in the meantime stays.
- **Auto-clean without a change log** doesn't read the whole disk every day. It picks from an index up to a week old. Without Full Disk Access on macOS it does the same and leaves the index alone.
- **Auto-clean that can't log a cleanup stops there**, since it couldn't be put back. Rules that can't be read are an error, and nothing is saved over them.
- **Nothing is scheduled by itself.** The app installs its hourly check while the low-space alert is on, which it is at first. Here a person turns it on (`check-space on`). On macOS both use the same two launch agents, and one the app installed stays the app's.
- **The administrator's process writes only into a file made for it**: empty, with one name, belonging to the person who asked. The Swift app gives it a path to write to.
- **Changing rules and settings, and putting back a person's cleanup, needs someone at a terminal.** Agents can look, and undo what they cleaned. `undo` typed at a terminal puts back the last cleanup, a person's own included.
