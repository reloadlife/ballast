import Foundation
import os

/// Something on the Clean Up page.
struct PlanItem: Identifiable, Hashable, Sendable {
    let name: String
    /// Display path, e.g. "/Users/me/projects/app/node_modules".
    let path: String
    let bytes: Int64
    let action: CleanAction
    let isDirectory: Bool
    var safety: Safety
    /// Caution items are only cleaned once the user ticks them.
    var included: Bool
    /// What cleaning it gives back, if it's been worked out; see `reclaim`.
    var measured: Reclaim?

    var id: String { path }

    var reclaim: Reclaim {
        measured ?? Reclaim.of(path, bytes: bytes, action: action, store: UnsharedStore.none)
    }

    /// Takes the latest measurement. A tool's own figure stays.
    mutating func takeMeasurement(from store: UnsharedStore = .shared) {
        guard case .all = action.reach else { return }
        measured = Reclaim.of(path, bytes: bytes, action: action, store: store)
    }

    /// Will be cleaned when the user presses Clean.
    var isReady: Bool {
        switch safety.level {
        case .safe: true
        case .caution: included
        case .quitFirst, .blocked: false
        }
    }
}

extension PlanItem {
    /// A list item with its safety verdict. Shared by the app and the
    /// command-line status snapshot, so both judge items the same way.
    static func assess(
        name: String, path: String, bytes: Int64, action: CleanAction, isDirectory: Bool,
        apps: AppInventory, protected: [String],
        temporaryDirectory: String = TemporarySuggestions.userTemporaryDirectory,
        measured: Reclaim? = nil, engine: EngineChoice = .current(.cleaning)
    ) -> PlanItem {
        var safety: Safety
        switch action {
        case .remove:
            safety = SafetyCheck.assess(path, isDirectory: isDirectory, apps: apps, protected: protected,
                                        temporaryDirectory: temporaryDirectory, engine: engine)
        case .command:
            if let verdict = SafetyCheck.userProtection(path, protected: protected) {
                safety = verdict
            } else if case .command(let command) = action {
                if command.hasPrefix("xcrun simctl erase "),
                   let sim = apps.runningOwner(of: ["com.apple.iphonesimulator", "Simulator"]) {
                    safety = .quit(sim, "this simulator")
                } else {
                    safety = SafetyCheck.command(command)
                }
            } else {
                safety = .safe("Empties the folder. Anything belonging to an open app is kept.")
            }
        case .contents:
            // Emptying a folder can't spare a protected folder it's inside of.
            // Protected folders inside one being emptied are kept by the Cleaner.
            if protected.contains(where: { path == $0 || path.hasPrefix($0 + "/") }) {
                safety = .blocked("You protected this folder in Settings.")
            } else if let known = Knowledge.lookup(path: path),
                      let app = apps.runningOwner(of: known.ownerKeys(path: path)) {
                safety = .quit(app, known.entry.name)
            } else if let known = Knowledge.lookup(path: path), known.level == .caution {
                safety = .caution(known.reason)
            } else {
                safety = .safe("Empties the folder. Anything belonging to an open app is kept.")
            }
        case .vacuum(let owners, let requiresReview):
            if let verdict = SafetyCheck.userProtection(path, protected: protected) {
                safety = verdict
            } else if let app = apps.runningOwner(of: owners) {
                safety = .quit(app, "this database")
            } else if requiresReview {
                safety = .caution("Compacts unused space inside this SQLite database (VACUUM). Close any app using it first; VACUUM can rewrite implicit ROWIDs and needs up to 2× the file size in temporary free space.")
            } else {
                safety = .safe("Compacts unused space inside the SQLite database (VACUUM) without deleting any data.")
            }
        case .emptyTrash:
            // Like Finder's, it also empties the Trash on connected drives: say so.
            safety = .safe(Drives.trashes().isEmpty ? "Permanently deletes what's in the Trash."
                : "Permanently deletes what's in the Trash, including the Trash on connected drives.")
        case .uninstall(let bundleID, let data):
            safety = SafetyCheck.uninstall(path, bundleID: bundleID, data: data, apps: apps, protected: protected)
        }
        // Removing a path has been through both already.
        if engine == .rust, action != .remove {
            let rules = RustEngine.Rules.of(apps: apps, protected: protected, temporaryDirectory: temporaryDirectory)
            safety = RustEngine.reconcile(safety, rules.assess(path, action: action), about: path)
        }
        return PlanItem(name: name, path: path, bytes: bytes, action: action, isDirectory: isDirectory,
                        safety: safety, included: safety.level == .safe,
                        measured: measured ?? Reclaim.of(path, bytes: bytes, action: action))
    }

    /// Item for a suggestion, if it's something Ballast can clean.
    static func assess(
        _ result: ScanResult, apps: AppInventory, protected: [String],
        temporaryDirectory: String = TemporarySuggestions.userTemporaryDirectory
    ) -> PlanItem? {
        guard let action = result.target.action else { return nil }
        let isDirectory: Bool
        if case .vacuum = action {
            isDirectory = false
        } else {
            var st = stat()
            isDirectory = lstat(result.target.path, &st) == 0 ? (st.st_mode & S_IFMT == S_IFDIR) : true
        }
        return assess(name: result.target.name, path: result.target.path, bytes: result.bytes,
                      action: action, isDirectory: isDirectory, apps: apps, protected: protected,
                      temporaryDirectory: temporaryDirectory, measured: result.measured)
    }
}

struct CleanOutcome: Identifiable, Sendable {
    let item: PlanItem
    let error: String?
    /// Something worth knowing that isn't a failure ("skipped Chrome's cache").
    var note: String?
    /// What went to the Trash, and where, so it can be put back.
    var moves: [TrashMove] = []
    var id: String { item.id }
    var succeeded: Bool { error == nil }
}

/// Performs the list. The list's safety levels are the confirmation; the
/// checks here are the last line of defence.
enum Cleaner {
    /// Use the same location policy as review and execution. Outside-home
    /// items must remain discoverable when they are eligible for cleanup.
    static func canRemove(_ path: String) -> Bool {
        SafetyCheck.assess(path, isDirectory: true, apps: AppInventory(running: [], installed: []), protected: []).level != .blocked
    }

    /// Permanent deletes at least this big are moved aside at once and
    /// deleted in the background.
    static let stagingThreshold: Int64 = 256 << 20
    /// Same volume as the home folder, so moving into it is a rename.
    static let stagingRoot = Paths.supportDir + "/Deleting"
    /// A tool's cleanup command gets this long before it's stopped.
    static let commandTimeout: Duration = .seconds(600)

    static func clean(
        _ items: [PlanItem],
        permanently: Bool,
        apps: AppInventory,
        protected: [String] = Preferences.current.protectedFolders,
        kept: [String] = Catalog.keptWhenEmptying,
        locations: AppLocations = .standard,
        stagingThreshold: Int64 = Cleaner.stagingThreshold,
        stagingRoot: String = Cleaner.stagingRoot,
        temporaryDirectory: String = TemporarySuggestions.userTemporaryDirectory,
        cancel: CancelFlag,
        engine: EngineChoice = .current(.cleaning),
        progress: (Int, PlanItem) -> Void
    ) -> [CleanOutcome] {
        if engine == .rust {
            return RustEngine.clean(
                items, permanently: permanently, apps: apps, protected: protected, kept: kept, locations: locations,
                stagingThreshold: stagingThreshold, stagingRoot: stagingRoot, temporaryDirectory: temporaryDirectory,
                log: nil, cancel: cancel, progress: progress).outcomes
        }
        let run = Run(cancel: cancel, purge: Purge(root: stagingRoot), stagingThreshold: permanently ? stagingThreshold : .max)
        // What a crash or quit left behind last time.
        if permanently { run.purge.sweep() }
        var outcomes: [CleanOutcome] = []
        for (index, item) in items.enumerated() where item.isReady {
            if cancel.isSet { break }
            progress(index, item)
            var moves: [TrashMove] = []
            do {
                let note = try clean(item, permanently: permanently, apps: apps, protected: protected, kept: kept,
                                     locations: locations, temporaryDirectory: temporaryDirectory, run: run, moves: &moves)
                outcomes.append(CleanOutcome(item: item, error: nil, note: note, moves: moves))
            } catch {
                // Whatever did reach the Trash can still be put back.
                outcomes.append(CleanOutcome(item: item, error: error.localizedDescription, moves: moves))
            }
        }
        // Usually the background deletes finish in moments; the space they
        // free is then counted in this clean's result.
        let finished = run.purge.wait(seconds: 10)
        let failed = run.purge.failedItems
        return outcomes.map { outcome in
            guard run.purge.staged(outcome.item.id) else { return outcome }
            var outcome = outcome
            let extra = !finished ? "Still freeing space in the background"
                : failed.contains(outcome.item.id) ? "Some files couldn't be deleted; Ballast tries again next time it cleans" : nil
            if let extra { outcome.note = [outcome.note, extra].compactMap { $0 }.joined(separator: ". ") }
            return outcome
        }
    }

    struct Logged: Sendable {
        var outcomes: [CleanOutcome] = []
        /// What the log has about it; nil when nothing was cleaned.
        var record: CleanupRecord?
        /// Why it stopped early: something was cleaned that couldn't be logged.
        var problem: String?
    }

    /// Who asked for a cleanup.
    enum Origin: String, Sendable { case person, agent }

    /// Cleans, and logs it before anything else can fail, so whatever
    /// reached the Trash can always be put back, even if Ballast quits
    /// halfway through. `apps` is asked again for each item where one can
    /// open meanwhile.
    static func cleanLogged(
        _ items: [PlanItem], permanently: Bool, origin: Origin, log: TrashLog = .standard,
        protected: [String] = Preferences.current.protectedFolders, cancel: CancelFlag,
        engine: EngineChoice = .current(.cleaning), apps: () -> AppInventory, progress: (Int, PlanItem) -> Void
    ) -> Logged {
        if engine == .rust {
            return RustEngine.clean(
                items, permanently: permanently, apps: apps(), protected: protected, kept: Catalog.keptWhenEmptying,
                locations: .standard, stagingThreshold: stagingThreshold, stagingRoot: stagingRoot,
                temporaryDirectory: TemporarySuggestions.userTemporaryDirectory, log: (log, origin), cancel: cancel,
                progress: progress)
        }
        var done = Logged()
        for (index, item) in items.enumerated() {
            if cancel.isSet { break }
            progress(index, item)
            done.outcomes += clean([item], permanently: permanently, apps: apps(), protected: protected, cancel: cancel,
                                   engine: .swift) { _, _ in }
            guard var next = CleanupRecord(outcomes: done.outcomes, permanent: permanently) else { continue }
            next.agent = origin == .agent
            if let record = done.record { (next.id, next.date) = (record.id, record.date) }
            log.update(next)
            done.record = next
            // Nobody is watching an agent: it can't go on past a failure.
            if origin == .agent, !log.load().contains(where: { $0.id == next.id && $0.items.count == next.items.count }) {
                done.problem = "\(item.path) was moved to the Trash, but that couldn't be logged, so undo won't know about it. Stopped there; put it back in Finder if you need it."
                break
            }
        }
        return done
    }

    struct Failure: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    /// State shared by every item of one clean.
    private final class Run {
        let cancel: CancelFlag
        let purge: Purge
        let stagingThreshold: Int64
        private var images: [String: String]?

        init(cancel: CancelFlag, purge: Purge, stagingThreshold: Int64) {
            self.cancel = cancel
            self.purge = purge
            self.stagingThreshold = stagingThreshold
        }

        /// Mounted disk images, read at most once per clean; nil when
        /// hdiutil didn't answer, so a disk image is never assumed unmounted.
        var mountedImages: [String: String]? {
            if let images { return images }
            if checkedImages { return nil }
            checkedImages = true
            images = Installers.mountedImages()
            return images
        }
        private var checkedImages = false
    }

    /// Big permanent deletes: renamed into a hidden folder on the same
    /// volume (instant), then deleted at utility priority.
    final class Purge: Sendable {
        let root: String
        private let group = DispatchGroup()
        private let state = OSAllocatedUnfairLock(initialState: (staged: Set<String>(), failed: Set<String>()))
        private static let queue = DispatchQueue(label: "ballast.purge", qos: .utility)
        /// Staged names whose background delete hasn't finished, across runs.
        private static let inFlight = OSAllocatedUnfairLock(initialState: Set<String>())

        init(root: String) { self.root = root }

        /// False when the item can't be moved aside (another volume, no
        /// permission); the caller then deletes it directly.
        func stage(_ url: URL, item: String) -> Bool {
            let fm = FileManager.default
            guard (try? fm.createDirectory(atPath: root, withIntermediateDirectories: true)) != nil else { return false }
            var source = stat(), destination = stat()
            guard lstat(url.path, &source) == 0, lstat(root, &destination) == 0, source.st_dev == destination.st_dev else { return false }
            let name = UUID().uuidString
            let target = root + "/" + name
            Self.inFlight.withLock { _ = $0.insert(name) }
            guard rename(url.path, target) == 0 else {
                Self.inFlight.withLock { _ = $0.remove(name) }
                return false
            }
            state.withLock { _ = $0.staged.insert(item) }
            group.enter()
            Self.queue.async { [self] in
                if (try? FileManager.default.removeItem(atPath: target)) == nil {
                    state.withLock { _ = $0.failed.insert(item) }
                }
                Self.inFlight.withLock { _ = $0.remove(name) }
                group.leave()
            }
            return true
        }

        /// Deletes what an earlier run didn't get to. Entries another clean
        /// running now (Auto Clean beside a manual clean) is deleting are its own.
        func sweep() {
            let busy = Self.inFlight.withLock { $0 }
            for name in (try? FileManager.default.contentsOfDirectory(atPath: root)) ?? [] where !busy.contains(name) {
                let path = root + "/" + name
                group.enter()
                Self.queue.async { [group] in
                    try? FileManager.default.removeItem(atPath: path)
                    group.leave()
                }
            }
        }

        func wait(seconds: Double) -> Bool { group.wait(timeout: .now() + seconds) == .success }
        func staged(_ item: String) -> Bool { state.withLock { $0.staged.contains(item) } }
        var failedItems: Set<String> { state.withLock { $0.failed } }
    }

    /// EPERM, EACCES, EROFS: macOS (SIP, privacy protection) or the file's
    /// permissions don't allow it. Not something trying again fixes.
    static func isPermissionDenied(_ error: any Error) -> Bool {
        let error = error as NSError
        if error.domain == NSCocoaErrorDomain, [NSFileWriteNoPermissionError, NSFileReadNoPermissionError, NSFileWriteVolumeReadOnlyError].contains(error.code) {
            return true
        }
        if error.domain == NSPOSIXErrorDomain, [EPERM, EACCES, EROFS].contains(Int32(error.code)) { return true }
        if let underlying = error.userInfo[NSUnderlyingErrorKey] as? NSError { return isPermissionDenied(underlying) }
        return false
    }

    /// Returns an optional note for the result screen.
    private static func clean(
        _ item: PlanItem, permanently: Bool, apps: AppInventory, protected: [String], kept: [String],
        locations: AppLocations, temporaryDirectory: String, run: Run, moves: inout [TrashMove]
    ) throws -> String? {
        let fm = FileManager.default
        let home = NSHomeDirectory()

        func remove(_ url: URL, forever: Bool, big: Bool = false) throws {
            if forever {
                if big, run.purge.stage(url, item: item.id) { return }
                try fm.removeItem(at: url)
            } else {
                var trashed: NSURL?
                try fm.trashItem(at: url, resultingItemURL: &trashed)
                if let trashed = trashed as URL? { moves.append(TrashMove(from: url.path, to: trashed.path)) }
            }
        }

        switch item.action {
        case .remove:
            // Re-check: an app may have been opened since the item was added.
            let now = SafetyCheck.assess(item.path, isDirectory: item.isDirectory, apps: apps, protected: protected,
                                         temporaryDirectory: temporaryDirectory)
            if now.level == .blocked || now.level == .quitFirst {
                throw Failure(message: now.reason)
            }
            if now.level == .caution && item.safety.level != .caution {
                throw Failure(message: "This item now needs review. Remove it from the list and add it again.")
            }
            if item.path.lowercased().hasSuffix(".dmg") {
                guard let images = run.mountedImages else {
                    throw Failure(message: "Couldn't check whether this disk image is mounted. Try again in a moment.")
                }
                if Installers.isMounted(item.path, in: images) { throw Failure(message: "This disk image is mounted. Eject it first.") }
            }
            if item.isDirectory, let worktree = linkedWorktree(in: item.path) {
                throw Failure(message: "Holds Git worktrees (\(worktree)). Remove them in Projects, so each repository forgets them and uncommitted work is checked first.")
            }
            // Reviewed by hand (caution) is the only way an orphan goes.
            if item.isDirectory, item.safety.level != .caution, let orphan = orphanedCheckout(in: item.path) {
                throw Failure(message: "Holds a Git checkout (\(orphan)) whose repository is gone or on a drive that isn't connected, so uncommitted work can't be checked. Look inside first, then add it again to review it.")
            }
            try remove(URL(fileURLWithPath: item.path), forever: permanently, big: item.bytes >= run.stagingThreshold)
            return nil

        case .contents:
            // Empty the folder, but leave alone whatever belongs to an app
            // that's running right now: pulling a cache out from under a
            // running app is how apps break.
            let knownCache = Catalog.targets.contains { $0.path == item.path && $0.action == .contents }
            let parentSafety = SafetyCheck.assess(item.path, isDirectory: true, apps: apps, protected: [])
            let resolved = Paths.canonical(item.path)
            if (!knownCache || resolved != item.path) && (parentSafety.level == .blocked || parentSafety.level == .quitFirst) {
                throw Failure(message: parentSafety.reason)
            }
            if SafetyCheck.userProtection(item.path, protected: protected.filter { item.path == $0 || item.path.hasPrefix($0 + "/") }) != nil {
                throw Failure(message: "You protected this folder in Settings.")
            }
            let url = URL(fileURLWithPath: item.path)
            var skipped: [String] = []
            var keptCount = 0
            var removed = 0
            var denied = 0
            var failed: [String] = []
            for child in try fm.contentsOfDirectory(at: url, includingPropertiesForKeys: [.isDirectoryKey]) {
                if run.cancel.isSet { break }
                // Folders protected in Settings, or holding one, stay.
                if SafetyCheck.userProtection(child.path, protected: protected) != nil {
                    keptCount += 1
                    continue
                }
                // Listed on its own (pip's cache), or Ballast's own logs.
                if kept.contains(where: { $0 == child.path || $0.hasPrefix(child.path + "/") }) { continue }
                let isDirectory = (try? child.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) ?? true
                if let app = apps.runningOwner(of: [child.lastPathComponent] + vendorFolders(child, isDirectory: isDirectory)) {
                    if !skipped.contains(app.name) { skipped.append(app.name) }
                    continue
                }
                let childSafety = SafetyCheck.assess(child.path, isDirectory: isDirectory, apps: apps, protected: protected)
                if childSafety.level == .blocked || childSafety.level == .quitFirst { keptCount += 1; continue }
                do {
                    try remove(child, forever: permanently, big: item.bytes >= run.stagingThreshold)
                    removed += 1
                } catch where isPermissionDenied(error) {
                    denied += 1
                } catch {
                    failed.append(child.lastPathComponent)
                }
            }
            // A cancelled clean left the folder part-emptied: not a success.
            if run.cancel.isSet {
                throw Failure(message: "Stopped before this folder was emptied" + (removed > 0 ? " (\(removed) item\(removed == 1 ? "" : "s") removed)." : "."))
            }
            // Without Full Disk Access, ~/Library/Caches always has a few
            // entries macOS protects. That's not a failed clean; nothing
            // removed at all is.
            if removed == 0 && (denied > 0 || !failed.isEmpty) {
                if failed.isEmpty {
                    throw Failure(message: "macOS protects everything left in this folder" + (Access.hasFullDiskAccess ? "." : ". Giving Ballast Full Disk Access may allow more."))
                }
                throw Failure(message: "\(failed.count + denied) items couldn't be removed (\(failed.prefix(3).joined(separator: ", ")))")
            }
            var notes: [String] = []
            if !skipped.isEmpty { notes.append("Kept caches of open apps: \(skipped.joined(separator: ", "))") }
            if keptCount > 0 { notes.append("Kept \(keptCount) item\(keptCount == 1 ? "" : "s") protected by your settings or safety rules") }
            if denied > 0 { notes.append("Kept \(denied) item\(denied == 1 ? "" : "s") macOS protects") }
            if !failed.isEmpty {
                notes.append("Couldn't remove \(failed.count) item\(failed.count == 1 ? "" : "s"): \(failed.prefix(3).joined(separator: ", "))")
            }
            return notes.isEmpty ? nil : notes.joined(separator: ". ")

        case .emptyTrash:
            // Like Finder's Empty Trash: what went to the Trash from other
            // drives waits in each drive's own .Trashes folder.
            var failed = 0
            let trash = URL(fileURLWithPath: home + "/.Trash")
            let children: [URL]
            do {
                children = try fm.contentsOfDirectory(at: trash, includingPropertiesForKeys: nil)
            } catch where isPermissionDenied(error) {
                // Without Full Disk Access macOS hides the Trash's contents
                // from Ballast. Finder can still empty it.
                try emptyTrashInFinder(cancel: run.cancel)
                return "Emptied by Finder, since Ballast can't read the Trash without Full Disk Access."
            }
            for child in children {
                do { try fm.removeItem(at: child) } catch { failed += 1 }
            }
            for drive in Drives.trashes() {
                for child in (try? fm.contentsOfDirectory(at: URL(fileURLWithPath: drive), includingPropertiesForKeys: nil)) ?? [] {
                    do { try fm.removeItem(at: child) } catch { failed += 1 }
                }
            }
            if failed > 0 { throw Failure(message: "\(failed) items in the Trash couldn't be removed") }
            return nil

        case .command(let command):
            if let verdict = SafetyCheck.userProtection(item.path, protected: protected) {
                throw Failure(message: verdict.reason)
            }
            if command.hasPrefix("xcrun simctl erase "),
               let sim = apps.runningOwner(of: ["com.apple.iphonesimulator", "Simulator"]) {
                throw Failure(message: "\(sim.name) is open. Quit it first before erasing a simulator.")
            }
            if command.hasPrefix("docker "), !DockerCleaner.isLocalContext() {
                throw Failure(message: "Active Docker context points to a remote host. Switch to a local context (`docker context use default` or `orbstack`) before pruning.")
            }
            try runCommand(command, cancel: run.cancel)
            return nil

        case .vacuum(let owners, _):
            if let verdict = SafetyCheck.userProtection(item.path, protected: protected) {
                throw Failure(message: verdict.reason)
            }
            if let app = apps.runningOwner(of: owners) {
                throw Failure(message: "\(app.name) is open and uses this database. Quit it first before compacting.")
            }
            let reclaimed = try SQLiteCompaction.vacuum(at: item.path)
            return reclaimed > 0 ? "Compacted database and reclaimed \(reclaimed.bytes)" : "Database was already compact"

        case .uninstall(let bundleID, let data):
            // Re-check: still the same app, still closed, nothing protected.
            let now = SafetyCheck.uninstall(item.path, bundleID: bundleID, data: data, apps: apps,
                                            protected: protected, locations: locations)
            if now.level == .blocked || now.level == .quitFirst {
                throw Failure(message: now.reason)
            }
            // Only data the same rules still match; anything already gone
            // (a Caches item on the same list) is skipped.
            let others = AppScanner.bundles(in: locations.roots).filter { $0.path != item.path }
            let current = AppBundle.read(item.path).map {
                Set(AppData.folders(for: $0, others: others, locations: locations,
                                    readContainerMetadata: Access.hasFullDiskAccess))
            } ?? []
            // Always the Trash, whatever was chosen: an app's data deserves a way back.
            try remove(URL(fileURLWithPath: item.path), forever: false)
            var kept: [String] = []
            for path in data {
                var st = stat()
                guard lstat(path, &st) == 0 else { continue }
                guard current.contains(path) else {
                    kept.append((path as NSString).lastPathComponent)
                    continue
                }
                do { try remove(URL(fileURLWithPath: path), forever: false) } catch {
                    kept.append((path as NSString).lastPathComponent)
                }
            }
            return kept.isEmpty ? nil : "Kept \(kept.count) data item\(kept.count == 1 ? "" : "s") that couldn't be moved: \(kept.prefix(3).joined(separator: ", "))"
        }
    }

    /// "Google", "JetBrains": a vendor folder's own folders name the apps
    /// ("Chrome", "IntelliJIdea2025.1"). A bundle-id name already says it all.
    private static func vendorFolders(_ child: URL, isDirectory: Bool) -> [String] {
        guard isDirectory, !child.lastPathComponent.contains(".") else { return [] }
        let names = (try? FileManager.default.contentsOfDirectory(atPath: child.path)) ?? []
        return Array(names.filter { !$0.hasPrefix(".") }.sorted().prefix(32))
    }

    /// A linked worktree marks itself with a `.git` *file*. A folder holding
    /// some (an agent's worktrees folder) must go through Git, or each
    /// repository keeps registrations for checkouts that no longer exist.
    /// Orphaned checkouts (their `gitdir:` is gone) are known to no
    /// repository, so they're left out here; see `orphanedCheckout`.
    static func linkedWorktree(in path: String) -> String? {
        guard !FileManager.default.fileExists(atPath: path + "/.git") else { return nil }
        return findMarker(in: path, live: true)
    }

    /// A checkout whose repository record is gone: Projects can't list
    /// it and Git can't check it for uncommitted work. Its repository may
    /// also sit on a drive that isn't connected.
    static func orphanedCheckout(in path: String) -> String? {
        if marker(path) == false { return (path as NSString).lastPathComponent }
        return findMarker(in: path, live: false)
    }

    /// nil: no `.git` file here. Otherwise whether its `gitdir:` exists.
    private static func marker(_ folder: String) -> Bool? {
        var st = stat()
        guard lstat(folder + "/.git", &st) == 0, st.st_mode & S_IFMT == S_IFREG else { return nil }
        guard let text = try? String(contentsOfFile: folder + "/.git", encoding: .utf8),
              let line = text.split(separator: "\n").first, line.hasPrefix("gitdir:") else { return true }
        let target = line.dropFirst(7).trimmingCharacters(in: .whitespaces)
        return FileManager.default.fileExists(atPath: target.hasPrefix("/") ? target : folder + "/" + target)
    }

    private static func findMarker(in path: String, live: Bool) -> String? {
        let fm = FileManager.default
        for child in ((try? fm.contentsOfDirectory(atPath: path)) ?? []).prefix(500) where !child.hasPrefix(".") {
            let folder = path + "/" + child
            if marker(folder) == live { return child }
            for grandchild in ((try? fm.contentsOfDirectory(atPath: folder)) ?? []).prefix(50) where !grandchild.hasPrefix(".") {
                if marker(folder + "/" + grandchild) == live { return child + "/" + grandchild }
            }
        }
        return nil
    }

    /// Without Full Disk Access, asks Finder (over Apple Events) to empty
    /// the Trash, the way its own menu command does.
    private static func emptyTrashInFinder(cancel: CancelFlag) throws {
        let result: CommandResult
        do {
            result = try CommandRunner.runSync("/usr/bin/osascript", ["-e", "with timeout of 600 seconds",
                                                                      "-e", "tell application \"Finder\" to empty trash",
                                                                      "-e", "end timeout"],
                                               timeout: .seconds(660), environment: CommandEnvironment.diagnostics, cancel: cancel)
        } catch {
            throw Failure(message: "Finder didn't empty the Trash: \(error.localizedDescription)")
        }
        guard result.succeeded else {
            let detail = result.tail()
            if detail.contains("-1743") || detail.localizedCaseInsensitiveContains("not authorized") || detail.contains("-10004") {
                throw Failure(message: "macOS didn't let Ballast empty the Trash. Give Ballast Full Disk Access in System Settings › Privacy & Security, or allow it to control Finder under Automation, or empty the Trash from Finder.")
            }
            throw Failure(message: "Finder couldn't empty the Trash" + (detail.isEmpty ? "." : ": \(detail)"))
        }
    }

    /// Runs a cleanup command with the user's login PATH (read once, not by
    /// starting an interactive shell each time) and Homebrew kept from
    /// updating. Stopped after `commandTimeout`, or when the clean is cancelled.
    private static func runCommand(_ command: String, cancel: CancelFlag) throws {
        let path = CommandEnvironment.path()
        if let problem = missingTool(command, path: path) { throw Failure(message: problem) }
        let result: CommandResult
        do {
            result = try CommandRunner.runSync("/bin/zsh", ["-c", command], timeout: commandTimeout,
                                               environment: CommandEnvironment.tools(path: path), cancel: cancel)
        } catch let error as CommandError {
            switch error.reason {
            case .timedOut: throw Failure(message: "`\(command)` didn't finish within 10 minutes and was stopped.")
            case .cancelled: throw Failure(message: "Stopped before `\(command)` finished.")
            case .launch(let detail): throw Failure(message: "`\(command)` couldn't start: \(detail)")
            }
        }
        guard result.succeeded else {
            throw Failure(message: failure(command, status: result.status, output: result.output + "\n" + result.errors))
        }
    }

    /// /usr/bin shims that open an "install developer tools" dialog when
    /// the Command Line Tools aren't installed, instead of running.
    private static let developerShims: Set<String> = ["xcrun", "pip3", "python3", "git", "swift", "clang", "make"]
    private static let builtins: Set<String> = ["true", "false", ":", "echo", "printf", "test", "["]

    /// Extracts the first shell token, unquoting `'...'` or `"..."` paths so
    /// quoted executables (such as Android `sdkmanager` under paths with spaces)
    /// are resolved accurately before launch.
    static func firstCommandToken(_ command: String) -> String? {
        let trimmed = command.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let first = trimmed.first else { return nil }
        if first == "'" || first == "\"" {
            let quote = first
            var result = ""
            var i = trimmed.index(after: trimmed.startIndex)
            while i < trimmed.endIndex {
                let ch = trimmed[i]
                if ch == quote {
                    // Handle shell '\'' escape inside single quotes.
                    if quote == "'" {
                        let next = trimmed.index(after: i)
                        if trimmed[next...].hasPrefix("\\''") {
                            result.append("'")
                            i = trimmed.index(next, offsetBy: 3)
                            continue
                        }
                    }
                    break
                }
                result.append(ch)
                i = trimmed.index(after: i)
            }
            return result.isEmpty ? nil : result
        }
        return trimmed.split(whereSeparator: \.isWhitespace).first.map(String.init)
    }

    /// Why `command` can't run here, checked before starting it.
    static func missingTool(_ command: String, path: String) -> String? {
        guard let tool = firstCommandToken(command), !builtins.contains(tool) else { return nil }
        guard let located = CommandEnvironment.locate(tool, path: path) else { return failure(command, status: 127, output: "") }
        if located.hasPrefix("/usr/bin/"), developerShims.contains(tool), !hasDeveloperTools() {
            return "`\(tool)` needs Xcode or the Command Line Tools, which aren't installed, so `\(command)` couldn't run."
        }
        return nil
    }

    private static func hasDeveloperTools() -> Bool {
        guard let result = try? CommandRunner.runSync("/usr/bin/xcode-select", ["-p"], timeout: .seconds(5),
                                                      environment: CommandEnvironment.diagnostics),
              result.succeeded else { return false }
        let folder = result.output.trimmingCharacters(in: .whitespacesAndNewlines)
        return !folder.isEmpty && FileManager.default.fileExists(atPath: folder)
    }

    /// Plain words for a failed cleanup command.
    static func failure(_ command: String, status: Int32, output: String) -> String {
        let tool = firstCommandToken(command) ?? command
        // The shell's "command not found".
        if status == 127 { return "`\(tool)` isn't installed, or isn't on your PATH, so `\(command)` couldn't run." }
        if tool == "docker" {
            let lower = output.lowercased()
            if ["cannot connect to the docker daemon", "docker daemon running", "failed to connect to the docker api"].contains(where: lower.contains) {
                return "Docker isn't running, so nothing was cleaned. Open Docker Desktop or OrbStack, then try again."
            }
        }
        // Shells and tools can print terminal escape sequences and plugin
        // chatter; keep only plain lines for the error message.
        let lines = output
            .split(separator: "\n")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !$0.contains("\u{1B}") && !$0.contains("\u{07}") && !$0.contains("zoxide") }
        return "`\(command)` failed: \(lines.last ?? "exit status \(status)")"
    }

    /// Bytes on disk for a file or folder, for items dropped in from Finder.
    static func measure(_ path: String) -> (bytes: Int64, isDirectory: Bool) {
        var st = stat()
        guard lstat(path, &st) == 0 else { return (0, false) }
        guard st.st_mode & S_IFMT == S_IFDIR else { return (Int64(st.st_blocks) * 512, false) }
        var total: Int64 = 0
        try? Walker.walk(path) { node in if node.local == 0 { total = node.total } }
        return (total, true)
    }
}
