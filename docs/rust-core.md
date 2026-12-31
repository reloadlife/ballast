# The Rust core

Ballast's engine is moving to Rust so that one implementation serves macOS, Linux and Windows. The Mac app stays SwiftUI; a command-line tool and, later, a GPUI app for Linux and Windows use the same core.

```
rust/crates/ballast-core   the engine: scanner, index, safety rules, cleaning
rust/crates/ballast-cli    `ballast`, on all three systems
rust/crates/ballast-ffi    Swift bindings (stage 3)
rust/crates/ballast-desktop  the GPUI app (stage 4)
```

The Swift engine in `Sources/Ballast/Engine` is the reference. On macOS both use the same files in `~/Library/Application Support/Ballast`, in the same formats and under the same lock. `BALLAST_DATA_DIR` points the command line somewhere else for trials.

## It must not wear out the machine

This is a requirement, checked like any other.

| Resource | Rule |
|---|---|
| Hard disk | A spinning disk is read by one thread: parallel reads make the head seek. |
| SSD | Scanning writes nothing, not even access times. A full scan writes the index once, in order. An update writes only rows that changed. Small files are saved only when their content differs. |
| Processor | At most half the cores, 8 at the most. Small updates start no threads. Unattended runs use idle priority for processor and disk. |
| Memory | About 60 bytes for each folder during a scan. Files are counted, not kept. |
| Graphics | The core and the command line never use it. |
| Battery | Nothing polls. Work happens when asked for, or on a schedule the person turned on. |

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
