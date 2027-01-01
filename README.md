<div align="center">

<img src="docs/icon.png" width="128" alt="Ballast app icon">

# Ballast: Mac disk space analyzer and safe cleaner

**See where your Mac's disk space went, and get it back without breaking anything.**

[![CI](https://github.com/reloadlife/ballast/actions/workflows/ci.yml/badge.svg)](https://github.com/reloadlife/ballast/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/reloadlife/ballast)](https://github.com/reloadlife/ballast/releases/latest)
[![License: AGPL v3](https://img.shields.io/badge/license-AGPL--3.0-blue.svg)](LICENSE)
![macOS 26+](https://img.shields.io/badge/macOS-26%2B-black?logo=apple)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/overview-dark.png">
  <img src="docs/overview-light.png" width="720" alt="Ballast's Home with sample figures: 73 GB free, the disk drawn in 3D with a block for each kind of data, and what to do first">
</picture>

[Download](https://github.com/reloadlife/ballast/releases/latest) · [Features](docs/features.md) · [FAQ](#faq) · [How it works](docs/how-it-works.md) · [Privacy](docs/privacy.md)

</div>

**Ballast is a free, open-source app for the Mac, with a preview for Linux and Windows, that measures every folder on your disk, shows what is using the space, and cleans what is safe to remove.** It is built for anyone whose Mac is full, and especially for developers: `node_modules`, Xcode DerivedData, Docker images, package caches and build output pile up fast and are hard to find.

## Quick start

1. Download `Ballast.zip` from the [latest release](https://github.com/reloadlife/ballast/releases/latest), unzip it, and move **Ballast** to Applications.
2. Open it. Releases are signed and notarized by Apple.
3. Recommended: turn on Ballast in **System Settings › Privacy & Security › Full Disk Access**, then reopen it, so it can measure Mail, Photos and app data too.

The first scan takes about two minutes on a 500 GB Mac. After that, Ballast keeps itself current from the macOS change log, in seconds.

### Linux and Windows

There's a preview for 64-bit Linux and Windows with an app of its own and the `ballast` command, on the same [latest release](https://github.com/reloadlife/ballast/releases/latest): a `.deb`, a `.tar.gz` and a Windows `.zip`. [What it does and needs](docs/desktop/README.md).

## What Ballast finds

| Where space hides | Examples |
|---|---|
| **Caches** | `~/Library/Caches`, safe Chrome caches, Electron `Cache.noindex` & `Partitions`, npm, Bun, pnpm, Yarn, pip, uv, Go (`go-build`), Cargo, Gradle, Maven, CocoaPods, logs |
| **App & media cleaners** | Telegram (temp, caches, downloaded media & Postbox databases), Photos library caches (Spotlight index, thumbnails, compute & analysis caches), SQLite `VACUUM` compaction, forgotten Screen Recordings |
| **Coding agents & AI models** | Claude Desktop & Claude Code, T3 Code, Codex, Cursor (including `$TMPDIR/cursor-sandbox-cache`), Antigravity CLI, Grok, AgentHarness VMs, Ollama / Hugging Face / LM Studio / MLX models, agent worktrees, runaway logs & old CLI versions |
| **Build output** | `node_modules`, `.next`, `dist`, Rust `target`, `.build`, Flutter `build`, CMake, `.codegraph`, `.vite`, `Pods`, Python venvs, `.terraform`, Git LFS caches and [many more](docs/features.md#suggestions) |
| **Developer tools** | Xcode DerivedData, per-app Archives, per-device Simulators & MobileAsset runtimes/Metal toolchains, Android unreferenced images & older NDKs, `uv`/`mise`/`asdf`, Homebrew |
| **Containers and VMs** | Docker & Buildx build caches, unused images (local contexts only, volumes kept), OrbStack, Colima, Lima, Podman, Rancher Desktop |
| **System Data** | macOS, updates, swap, snapshots, deleted files held open (`lsof +L1`), CoreSpotlight embeddings and caches, each explained with one-click Copy Command |

## Safe by design

Every item gets a verdict with a plain reason, and the check runs again at the moment of deletion.

| Verdict | Examples | What happens |
|---|---|---|
| ✅ **Safe** | App caches, `node_modules`, DerivedData, old installers | Cleaned |
| ⏸ **Quit the app first** | Chrome's cache while Chrome is open | Waits for the app to close |
| ⚠️ **Check first** | Git repositories, temporary working copies, apps | Cleaned only after you confirm |
| ⛔ **Protected** | App data, Keychains, Mail, Photos, `.ssh`, `.git` | Never cleaned |

Files go to the Trash by default, and **Put Back** restores any cleanup. Tools with their own cleanup command (`npm cache clean`, `brew cleanup`, `docker system prune`) run that command instead.

## Check your Mac’s health

Open **Health** in the sidebar—no disk scan needed.

- **Storage:** SMART status, SSD endurance used, available spare capacity and media errors where macOS exposes them, plus low-space checks. Missing readings show **Unavailable**. SMART cannot predict every failure.
- **Security settings:** FileVault, System Integrity Protection, Gatekeeper and the firewall, with links to System Settings. Checks are read-only.
- **Known vulnerabilities:** review installed Homebrew core formula names and versions, then choose to check them against OSV. Package review is offline; sending to OSV requires confirmation each time.

Vulnerability coverage currently includes Homebrew core formulae in `/opt/homebrew` and `/usr/local`. Mac apps, casks, third-party taps, custom prefixes and other package managers are not covered. No known advisory matches is not a guarantee of security. Ballast does not provide malware protection or automatically repair disks, change security settings or update packages.

## Highlights


- **Whole-disk index.** Every folder is measured, the way `du` counts it, not sampled.
- **Always current.** Changes are replayed from FSEvents while the app runs; no rescans.
- **What grew.** See which folders grew since yesterday, last week or last month.
- **A page for everything.** Home, Clean Up, Disk, Big Files, Growth, Performance, Health, Phone, Projects and Tools, each one click away.
- **Your disk as a solid block.** Home draws what's on it in 3D, to scale. Drag to turn it.
- **Ask in your own words.** "Videos I haven't touched in a year." Apple's on-device model reads the question; the answer is Ballast's own list. Nothing leaves your Mac.
- **iPhone, iPad and Android over a cable.** Find large videos, screenshots and burst leftovers, then copy them to your Mac, move them or delete them.
- **Disk.** A clickable treemap and table, with folder search across the whole disk.
- **Auto-clean rules.** For example, "delete `.next` once its project is untouched for 3 days".
- **Low-space alert, menu bar item and desktop widget.**
- **Shortcuts, Siri and Spotlight actions.**
- **For the terminal, scripts and AI agents.** The whole app is a [`ballast` command](docs/how-it-works.md#command-line) too, the same on all three systems. Its MCP server lets an agent see what fills the disk and clean what's safe, to the Trash only. See [how to connect one](docs/how-it-works.md#ai-agents-mcp).
- **Homebrew and Git worktree management**, with checks before anything is removed.
- **Other drives.** External drives and disk images get their own index.
- **An engine in Rust**, shared by all three systems. [How it works](docs/rust-core.md).
- **Native SwiftUI** on the Mac, Dark Mode, keyboard shortcuts and Reduce Motion.

See [every feature in detail](docs/features.md).

## FAQ

### How do I find out what is taking up space on my Mac?

Open Ballast. Home splits used space into Applications, your files, caches, build files and System Data. **Big Files** lists the largest folders and files, **Growth** shows what got bigger recently, and **Disk** lets you drill into any folder.

### What is "System Data" on a Mac, and how do I reduce it?

System Data is everything macOS doesn't put in another category: temporary files, caches, swap, local Time Machine snapshots, logs, Homebrew, containers and VM disk images. Ballast breaks it down line by line and says what each part is. Where you can clean a part safely, it offers to, for example by thinning local snapshots.

### Is it safe to delete `node_modules`, DerivedData or `~/Library/Caches`?

Yes, they are rebuilt on the next install, build or launch. Ballast confirms each build folder by the file that proves it (`target/` only counts next to a `Cargo.toml`). It leaves the caches of running apps alone.

### How do I free up space used by Docker or OrbStack on a Mac?

Ballast measures their disk images where each tool keeps them. It offers `docker system prune`, which removes stopped containers, unused networks, dangling images and the build cache, and keeps your volumes.

### Does Ballast delete files permanently?

No, not by default. Items go to the Trash and every cleanup can be put back. Deleting permanently is a separate choice you have to make.

### Why does Ballast need Full Disk Access?

macOS hides Mail, Photos, iOS backups and some app data from every app unless you grant it. Without it, those folders can't be measured and Ballast says how many it couldn't read.

### Can it clean my phone?

Its photos and videos, yes: connect it with a cable and open **Phone**. On Android, tap the USB notification and choose PTP first. iOS doesn't let a Mac see or clean app data, messages or caches, so Ballast doesn't claim to. With iCloud Photos on, an iPhone lets a Mac copy but not delete.

### Is Ballast free? Does it collect data?

Ballast is free and open source under the AGPL-3.0. Disk indexing and cleanup stay on your Mac. Update checks are off until you turn them on. Anonymous usage data (which features get used, rough size ranges, never file names or paths) is on by default: Ballast tells you before any is sent, and you can turn it off there or in Settings › Privacy. Health’s optional vulnerability check sends only reviewed package names and versions to OSV after confirmation; OSV also receives your IP address. [Privacy details](docs/privacy.md).

### Which Macs does it run on?

Any Mac running macOS 26 or later.

## Build from source

```sh
git clone https://github.com/reloadlife/ballast.git
cd ballast
./scripts/bundle.sh
open Ballast.app
```

Needs macOS 26 or later and Xcode (Xcode 27 adds the Shortcuts actions). See [Contributing](CONTRIBUTING.md) for tests and releases.

## License

[GNU AGPL v3](LICENSE) © Mohammad Mahdi Afshar
