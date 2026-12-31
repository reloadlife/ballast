# The Rust core

Ballast's engine is moving to Rust so that one implementation serves macOS, Linux and Windows. The Mac app stays SwiftUI; a command-line tool and, later, a GPUI app for Linux and Windows use the same core.

```
rust/crates/ballast-core   the engine: scanner, index, safety rules, cleaning
rust/crates/ballast-cli    `ballast`, on all three systems
rust/crates/ballast-ffi    the C interface the Mac app links
rust/crates/ballast-desktop  the GPUI app (stage 4)
```

The Swift engine in `Sources/Ballast/Engine` is the reference. On macOS both use the same files in `~/Library/Application Support/Ballast`, in the same formats and under the same lock. `BALLAST_DATA_DIR` points the command line somewhere else for trials.

## It must not wear out the machine

This is a requirement, checked like any other: `tests/limits.rs` fails when a scan uses more memory or writes more than it should. Scanning 40,000 folders takes 6 MB of memory and writes the 3.6 MB index once; asking questions writes nothing.

| Resource | Rule |
|---|---|
| Hard disk | A spinning disk is read by one thread: parallel reads make the head seek. |
| SSD | Scanning writes nothing, not even access times. A full scan writes the index once, in order. An update writes only rows that changed. Small files are saved only when their content differs. |
| Processor | At most half the cores, 8 at the most. Small updates start no threads. Unattended runs use idle priority for processor and disk. |
| Memory | About 60 bytes for each folder during a scan. Files are counted, not kept. |
| Graphics | The core and the command line never use it. |
| Battery | Nothing polls. Work happens when asked for, or on a schedule the person turned on. |

## Where things are

| Module | What it does |
|---|---|
| `walker`, `scan`, `index`, `changelog` | Measuring a disk and keeping its index current |
| `reader`, `suggestions`, `catalog`, `artifacts`, `knowledge` | What's in the index, what could be cleaned, and what a path is |
| `safety`, `apps`, `volumes` | Whether something may go: the rules, open and installed apps, drives |
| `cleaner`, `trash`, `history`, `locks` | Removing it, and putting it back |
| `status`, `readings`, `dates`, `format` | Figures other surfaces show |
| `command`, `docker`, `compaction`, `disk_images`, `temporary` | Tools and special files |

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

## In the Mac app

`scripts/build-rust.sh` builds `ballast-ffi` into a static library, and `Package.swift` links it through `Sources/CBallast`. The contract is `rust/crates/ballast-ffi/include/ballast.h`; on the Swift side only the `RustEngine` files know about it. It calls the system's SQLite, as the app does: two copies in one process corrupt a database both have open, and the script and a test check there's one.

The Swift engine does everything until `settings.json` says otherwise. There's no switch in the app:

```json
"rustEngine": ["scan", "reading", "cleaning"]
```

| Name | What the Rust engine does then |
|---|---|
| `scan` | Full scans, updates and rescans |
| `reading` | Questions about an index, and the suggestion list. The command line's `list` and `status` still ask Swift. |
| `cleaning` | Cleaning. Both engines judge every path, again right before it goes, and the stricter verdict stands. A difference is logged as a fault. |

`BALLAST_RUST=scan,cleaning` (or `all`) does the same for one process, and `BALLAST_DISAGREEMENTS=<file>` collects verdicts that differ. CI runs every Swift test a second time that way. On people's machines nothing is ever scanned twice to compare.

`Rust*Tests.swift` put the same folders, index, paths and cleanups to both. After changing a `Knowledge*.swift` table, write the Rust copy again:

```sh
BALLAST_WRITE_KNOWLEDGE=1 swift test --filter KnowledgeTableTests
```

`scripts/benchmark-scan.py` measures a full scan with each; the "Full scan benchmark" job has the figures.

## Stages

1. **Core and command line**, with every engine feature of the Mac app.
2. **Mac app uses the core.** The full scan first, behind a hidden setting, then the default a release later. Only if it's at least twice as fast on a real Mac.
3. **Linux app** in GPUI: overview, explorer, build-folder cleanup.
4. **Windows app**, from the same code, with faster updates from the NTFS journal.

## Differences from the Swift engine

- **Hard links.** Swift counts a file with several names in whichever folder it reaches first. Here it's always the first in path order, so a scan gives the same answer every time. Totals are equal; single folders can differ.
- **Settings that can't be read are an error**, not the defaults: the defaults would forget which folders are protected.
- **Names that aren't valid Unicode** are shown with `�` and never acted on.
- **Linux and Windows have no change log Ballast can read** without extra rights, so an update there is a full scan.
