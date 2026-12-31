# Product

<!-- impeccable:product-schema 1 -->

## Platform

macos

Native macOS app (SwiftUI, Swift 6, SwiftPM). The skill's platform list has no `macos` value; Apple-native guidance comes from its iOS reference plus the macOS Human Interface Guidelines.

## Users

Everyone who runs out of space on a Mac, with developers as the core audience. The typical moment: the disk is nearly full, something failed to install or build, and the person wants to know where the space went and get it back without breaking anything. Developers bring extra weight: `node_modules`, build output, toolchains, simulators, Docker and VM images, package-manager caches.

## Product Purpose

Ballast maps the whole disk once, keeps that map current, and turns what it finds into a short, safe list to clean. Success: the user sees where space went within seconds of opening the app, cleans a meaningful amount with confidence, and nothing they rely on breaks afterwards.

## Positioning

Two halves carry equal weight:

- **See everything, instantly.** A full-disk index (every folder, not a sample) that updates incrementally from the macOS FSEvents change log, so reopening the app costs seconds, not a rescan.
- **Never breaks anything.** Every item on the Clean Up page carries a safety verdict with a plain reason: safe, quit the app first, check first, or protected. The check runs again at the moment of deletion. Caches of running apps are left alone, installed apps' data is protected, and the default is Move to Trash.

## Operating Context

- Opened when space runs low, or regularly to see how the disk is trending; the index makes reopening cheap.
- Flow: Home (free space, the disk as a block, at most five things to do) → Disk or Big Files to look around, or straight to Clean Up (everything that can go, on one page) → see space freed.
- Items join Clean Up from ⊕ buttons, drag and drop from Finder, or a file picker.
- Some folders need Full Disk Access (privacy-protected) or an administrator scan (Unix-permission-protected); the app explains which and why.

## Capabilities and Constraints

- Full scan of `/System/Volumes/Data` (about 105–140 s for ~620k folders and ~4M files); incremental updates through FSEvents (seconds); SQLite index at `~/Library/Application Support/Ballast/`.
- Pages, each with its own sidebar row (owner's decision, 2026-12-31: nothing hidden behind submenus): Home, Clean Up, Disk (treemap, Size/Age, list, search), Big Files (largest folders and files, duplicates, installers, unused apps), Growth, Performance (load, history, processes, sensors, fans), Health, Phone, Projects (repositories, build output, worktrees), Tools (Homebrew, developer tools, models).
- On-device AI (Apple's FoundationModels only, never a server): Ask on Home turns a question into a filter over Ballast's own data; "What is this?" can add a labelled guess for unknown folders. The model never supplies a figure, a verdict or an action, and both are hidden where Apple Intelligence isn't available.
- iPhone, iPad and Android phones (in PTP mode) over a cable, through ImageCaptureCore: photos and videos only, because that is all it shows a Mac. An original is deleted only after its copy is complete, or after a confirmed delete. iCloud Photos on means copy only.
- Command line and MCP server for scripts and AI agents: read what the app reads; clean only listed items with a safe verdict, only to the Trash, only after `--yes` / `confirm`. Everything else stays in the app.
- Health provides read-only physical-drive SMART status, optional SSD endurance, spare-capacity and media-error readings where macOS exposes them, and startup-disk free space. Unavailable readings remain unavailable. It reads FileVault, SIP, Gatekeeper and firewall status; its macOS update action opens System Settings for a manual check.
- Health prepares its package inventory locally from installation receipts for stable Homebrew core formulae in `/opt/homebrew` and `/usr/local`. Each OSV advisory check requires opt-in after reviewing package names and versions; OSV receives those names and versions plus the network IP address, not paths, files or disk-health readings. App bundles, casks, custom prefixes, third-party taps, HEAD installs and other package managers are excluded. No matches means no known matches in that source; Health is not a malware scan or a security or drive-reliability guarantee.
- Safety engine (`SafetyCheck`) with four levels; the Cleaner re-checks each item at deletion time.
- Admin scan runs the same binary as root through `osascript`, only for folders that failed with Unix permission errors (EACCES).
- All current features must survive any redesign.
- UI is SwiftUI only, no web technology. The look is Ballast's own (DESIGN.md), minimal, not the stock macOS one.
- Update checks (Sparkle) are off until the user allows them. Anonymous usage data (PostHog) is on by default (owner's decision, 2026-12-31): it starts only once a notice with Turn Off has been on screen, and an earlier No Thanks is kept. It carries only fixed-list values, booleans and ranges, never paths, names or exact sizes, and every event is defined in one file (`Telemetry.swift`) that Settings › Privacy lists from.
- Signed with the owner's Apple Development identity so the Full Disk Access grant survives rebuilds.
- `Catalog.isProjectArtifact` recognizes every `ArtifactKind` (each confirmed by its marker file) plus Xcode DerivedData kept inside a project; virtualenvs without a lockfile, Pods Git doesn't ignore, Composer `vendor` and Elixir `deps` need a tick.
- A knowledge base (`Knowledge`, `Engine/Knowledge*.swift`) names known locations, who owns them, their verdict and how they come back; `SafetyCheck` consults it before its general rules.

## Brand Commitments

- Name: **Ballast**, fixed. The metaphor is the dead weight a ship carries and drops to rise.
- Needs an app icon (none exists yet).
- To be open-sourced and published on GitHub.

## Evidence on Hand

- The working app itself and its real measurements on the owner's Mac.
- No users, testimonials, benchmarks against competitors, or press yet. Do not fabricate any.

## Product Principles

1. **Safety is visible, not implied.** Every destructive action shows why it's safe before it happens.
2. **Truth over comfort.** Numbers are measured, never estimated; gaps (locked folders, snapshots) are named, not hidden.
3. **Understand, then act.** Seeing the disk and cleaning it are one continuous flow, not separate modes.
4. **Native first.** It should feel like it shipped with macOS: standard controls, keyboard shortcuts, system materials.
5. **Developer-literate, human-readable.** Paths and commands are available for those who want them, with plain-language reasons for everyone else.

## Accessibility & Inclusion

- Must respect Reduce Motion: every animation has a calm fallback.
- Follow macOS standards for VoiceOver labels, keyboard navigation, Dynamic Type where available, and Increase Contrast and Reduce Transparency.
