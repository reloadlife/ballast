# Ballast rebuild: four screens

Status: approved 2026-12-31, all three changes to the November design included. Built. Later the same day the owner chose a flat list of pages over four screens with tabs, and a new look; see Progress and [DESIGN.md](../DESIGN.md).

## Decision

Ballast is a **disk and project cleaner for developers**. System monitoring stays as a supporting screen. The interface is rebuilt from zero; the engine stays.

A new feature adds a *finding*, not a screen.

| Screen | Question it answers |
|---|---|
| **Home** | What should I do now? |
| **Space** | Where did my disk go? |
| **Projects** | What is each repository and tool costing me? |
| **Activity** | What is slowing my Mac right now? |

Cleaning is a flow (choose → clean → result) that opens over the current screen and then gets out of the way. It isn't a permanent column.

## Fix first: sizes that don't come back

Ballast promises measured truth, and two kinds of rows break that promise today. Home would only make the wrong numbers bigger, so this comes first.

**1. Commands that clear only part of a folder show the whole folder's size.** `brew cleanup` is listed at 16.6 GB because the row measures `/opt/homebrew`; the Homebrew screen's saved preview said 3 kB (it was rechecking at the time). The same pattern applies to `docker system prune`, `simctl delete unavailable`, `simctl runtime delete --unusable` and `pnpm store prune`. The pnpm one matters most: it is in Caches, so on a Mac that uses pnpm it also inflates the "safe to clean" total, the widget and the low-space alert.

**2. Cloned files are counted as if deleting them frees space.** Bun installs packages as APFS clones of its cache, and worktrees with cloned dependencies do the same. Measured on this Mac:

- One Bun project's `node_modules` takes 2.28 GB as `du` counts it, and about 0 GB of that is unshared.
- 218 of 250 large files sampled there have the same clone ID as their copy in `~/.bun/install/cache`.
- Of 52 `node_modules` folders, 10 were big enough to sample. In 8 of them less than 10% was unshared.
- About half of the part of Bun's cache sampled (5.3 GB) was unshared.

So removing one project's `node_modules` often frees very little until the other copies go too. Both the project and the cache are "safe" rows today, so the total counts shared blocks twice.

These are samples from one Mac. pnpm, Yarn, npm and Python environments still need checking.

### The rule

Every cleanable row carries one of three answers, and the interface never shows a bare folder size as a promise:

| Answer | Shown as | When |
|---|---|---|
| Measured | "2.1 GB" | Nothing else shares the files |
| Range | "Up to 2.3 GB, shares files with other copies" | Some files are shared with something else |
| Unknown | "Start OrbStack to see" | The tool can't be asked |

- The low end is what nothing else shares; the high end is the size on disk.
- Totals are a range too: "at least 12 GB, up to 29 GB". Ballast doesn't try to work out which combination of rows frees which shared files.
- Files with several names (hard links) count as shared. macOS reports them as unshared, so Ballast has to check the link count itself.
- The widget, menu bar and low-space alert use the low end.
- After cleaning, the result shows the measured change in free space, as it does now. If local snapshots still hold the files, it says so.

### How

- Sort every `.command` entry in `Catalog.swift` and `KnowledgeDeveloper.swift` into "clears the folder" or "clears part of it". Partial ones take their figure from the tool: the existing Homebrew dry run, `docker system df`. Without one, the answer is Unknown.
- Reuse `StorageSharing` (`Duplicates.swift`), which already reads private bytes and clone IDs.
- **Timed spike: done.** A native bulk reader takes about 4.5 s per 100,000 files, under the 10 s limit, so every cleanable folder is measured in the background.
  - On this Mac the old "safe to clean" figure was 49.97 GB. At least 31.34 GB of it comes back for certain.
  - Bun projects share almost everything: 0 of 2.26 GB and 0 of 3.84 GB unshared. Bun's own cache is about half unshared. The npm cache and Go modules share nothing; uv's cache shares about a fifth.
  - So step 4 uses the fallback under Risks: Projects leads with what really comes back, and cleans several idle projects together.

## The finding

One small type, built by one pure function from what the engines already return. No protocol for engines to adopt, and no engine rewrite.

```swift
struct Finding: Identifiable {
    let id: String            // stable, so "Not now" sticks
    let title: String         // "29 GB comes back safely"
    let why: String
    let reclaim: Reclaim?     // measured, range or unknown; nil when it isn't about space
    let safety: Safety?       // the existing verdict
    let action: FindingAction // review, open a screen, quit or start an app, open System Settings
}
```

Inputs: `ScanResult`, `HealthFinding`, `SystemCulprit`, `GrowthSummary`, low space.

**Ranking**

1. At risk: drive reports a failure, free space below the alert threshold.
2. Hurting now: critical memory pressure or a sustained heavy app. A brief spike never appears.
3. Space that's ready, by low end (by size on disk until measured).
4. Space that needs a step first: quit an app, start Docker, make a choice.
5. Everything that passed, folded into one line.

Home shows five at most, then "Show all". Each can be dismissed with "Not now", which hides it for 30 days or until it gets clearly worse. Class 1 can't be dismissed.

## Screens

### Home
- Free space, the storage bar, then the ranked findings. One main button on the screen.
- **Mac checks** is a detail page behind the "all passed" line: drive health, FileVault, SIP, Gatekeeper, firewall and the vulnerability check. The confirmation before anything goes to OSV is unchanged.
- First run and scan progress live here.

### Space
- One disk picker (replaces the sidebar's Disks section), then three views: **Map**, **Files**, **Grew**.
- Map is today's treemap and table. Files holds largest files, duplicates, installers and unused apps. Grew is today's growth report.
- The System Data breakdown opens from its band in the storage bar and from Map.

### Projects
- **Projects:** one row per repository with last change, build output, worktrees and what comes back. Opening one shows its build folders and worktrees together.
  - Group by the nearest folder with a `.git` inside, so a monorepo is one row. Projects without Git use the folder `Artifact.project` gives today.
  - The index stores folders only, so it can't see a linked worktree's `.git` file. Worktrees come from `git worktree list` when a project is opened.
- **Put to sleep:** moves every safe build folder of a project to the Trash. It shows the same range as everywhere else, so a project that shares its dependencies says so before you press it. Worktrees are never part of it, because Git removes them permanently; they keep their own button and checks.
- **Tools:** Homebrew (updates, uninstall, cleanup), Xcode and simulators, Android, containers, AI models, coding agents.

### Activity
- Today's System Monitor with a clear order: what's heavy now, live figures, history, processes, then sensors and fans.
- Feature freeze during the rebuild.

### Cleaning flow
1. **Cleanup page.** Suggestions and the Cleanup List become one page with checkboxes, so there is one list instead of two. It isn't in the sidebar; Home, the dock and `ballast://cleanup` open it.
   - Three groups: *Ready*, *Quit an app first*, *Your call*. Category filters and ⌘F stay.
   - From Home, everything Ready is ticked. From the dock, only your picks are.
   - Each row says what happens and how it comes back, and keeps Explore, "What is this?", Copy Command and its auto-clean rule.
   - The footer has the total, Trash or Delete, and Clean.
2. **Clean.** Progress with Stop.
3. **Result.** Space gained, what was left and why, Put Back, Empty Trash. Done closes it; History keeps it.

Errors are written for people, with the raw output behind "Details": "OrbStack isn't running, so nothing was pruned", not a socket path. A repeated note appears once.

Hand-picked items from any screen, and files dropped from Finder, collect in the dock at the bottom, which opens the Cleanup page.

## Where everything goes

Nothing is removed. Every current feature has a home.

| Today | New home |
|---|---|
| Overview: storage bar, free space, safe-to-clean | Home |
| Overview: largest folders, largest files, what grew | Space |
| Overview: free-space history | Space › Grew |
| Overview: locked folders, admin scan, Full Disk Access | Home finding; details in Settings › Permissions |
| Explorer: map, table, search, Quick Look | Space › Map |
| Export to CSV or JSON | Space |
| Suggestions: caches, app caches, media, untouched folders | Cleanup page |
| Suggestions: build files, auto-clean controls | Cleanup page and Projects |
| Suggestions: developer tools | Cleanup page and Projects › Tools |
| Suggestions: app data and personal files (look, don't clean) | Cleanup page under *Your call*, with Explore and Copy Command |
| Suggestions: duplicates, installers, unused apps | Space › Files |
| Cleanup List, Empty Trash | Dock, Cleanup page and Result |
| Cleanup History, Put Back | Result, Edit menu, History sheet |
| System Data, local snapshots, deleted files held open | Space, same sheet |
| Other drives, Forget | Space disk picker |
| Health and vulnerability check | Home › Mac checks |
| Homebrew | Projects › Tools |
| Git Worktrees, add a repository | Projects |
| System Monitor, fans, history, process actions | Activity |
| Auto-clean rules, exclusions, protection, alerts, privacy | Settings, unchanged |
| Menu bar, widget, Shortcuts | Unchanged layout, corrected figures |

**Links and Shortcuts keep working.** `Pane` is what saved Shortcuts and `ballast://` links use, so its names stay and map to new screens: overview → Home, explorer → Space, cleanup → Cleanup page, monitor → Activity, health → Mac checks, homebrew → Tools, worktrees → Projects.

## What stays from the November design

| Agreed on Nov 5 | In this plan |
|---|---|
| Native sidebar and toolbar | Kept |
| Safety shown by shape first, then color | Kept |
| Ballast dock | Kept, opens the Cleanup page |
| "Drop ballast" moment | Kept, plays on the storage bar after a clean |
| No idle animation, Reduce Motion respected | Kept |
| Cleanup List as a side column | **Dropped.** It follows you onto screens it has nothing to do with, and `RootView` carries workarounds for layout crashes it caused |
| 860 pt content width | **Dropped.** Wide windows show list and detail side by side; narrow ones show one at a time |
| Sea-chart colors | Kept until step 6 |

## Build order

Each step ships on its own, and the app stays complete after every one.

| # | Step | Done when |
|---|---|---|
| 1 | **True sizes.** The rule above, clearer clean results and errors | Homebrew matches its own preview; shared files are never promised as certain; a stopped Docker shows Unknown |
| 2 | **Home.** The finding type, ranking, Mac checks. Added beside today's screens and opened by default | Every ranking class has a test; every Home action lands somewhere that works |
| 3 | **Cleaning flow.** Replaces Suggestions and the Cleanup List column | Trash, delete, commands, uninstall and Put Back all work; the side column is gone |
| 4 | **Projects.** Repositories, sleep, Tools. Replaces Git Worktrees and Homebrew | A monorepo is one row; no worktree with changes can be removed |
| 5 | **Space and Activity.** Replaces Overview, Explorer, Health and System Monitor | The table above is fully covered; old links and Shortcuts still open the right place |
| 6 | **Visual pass** on finished structure, then update DESIGN.md, PRODUCT.md, features and screenshots | Light, dark, high contrast, narrow and ultrawide all reviewed |

Steps 1 and 2 are worth shipping even if the rest changes.

**Tests.** Engine tests stay as they are. Tests of drawing logic we keep (storage bar, drop, treemap) stay. Suggestions view tests and the per-screen snapshot suites are rewritten with their screens. New tests: shared and hard-linked files, partial commands, ranking, project grouping, link mapping.

**AppModel** (2,586 lines) isn't refactored for its own sake. New screens get small models of their own, as Homebrew already has, and code leaves `AppModel` when its old screen is deleted.

**Usage data.** Usage events don't cover Monitor or Health features, so nobody can say whether they're used. Step 2 adds "screen opened" and "finding acted on" with fixed values, still opt-in, listed in Settings › Privacy and `docs/privacy.md`.

## After the rebuild

In order, each as findings and actions on the four screens:

1. **"Keep 50 GB free."** When space drops below the goal, clean the safest items first. Builds on low-space alerts and auto-clean.
2. **"What filled my disk?"** Name the app behind the growth; warn before the disk is full.
3. **Command line and MCP server.** Done: status, list, folder, explain, preview, clean and undo, under the same safety checks. See `docs/how-it-works.md`.

Not planned: more sensors or fan controls, malware scanning, an AI chat box, a command palette.

## Risks

- **The headline number will drop.** Honest totals are smaller. The release notes should say why.
- **Reading clone data may be too slow.** The spike decides; the "up to" fallback is already defined.
- **Per-project numbers may be small.** If most dependencies are shared, sleeping one project frees little. Projects would then lead with worktrees, unshared build output and removing dependencies across several idle projects at once. Decide after the spike, before step 4.
- **Two navigations at once in steps 2 to 4.** Home sits beside old screens for a while. Keep those releases close together.
- **Home could nag.** The limit of five, "Not now" and the sustained-load rule are there for that.

## Progress

| Step | State |
|---|---|
| 1. True sizes | Done |
| 2. Home | Done |
| 3. Cleaning flow | Done |
| 4. Projects and Tools | Done |
| 5. Space and Activity | Done |
| 6. Visual pass and docs | Done, as a new look: ink, concrete greys, one orange, and the disk as a 3D block |
| 7. Flat pages | Done: Space and Activity became Disk, Big Files, Growth and Performance, each with its own sidebar row |
| 8. On-device Ask, Phone page | Done; Android not yet tried on a real phone |
