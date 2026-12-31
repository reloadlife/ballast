import Darwin
import Foundation

struct Overview: Sendable {
    let root: DirRow
    let top: [DirRow]
    let home: DirRow?
    let homeChildren: [DirRow]
    /// Folders blocked by Unix permissions: an admin scan can read them.
    let lockedByPermissions: Int
    /// Folders blocked by macOS privacy protection: need Full Disk Access.
    let lockedByPrivacy: Int
    let scannedAt: Date?
}

/// A folder where space concentrates: big, with no subfolder holding more
/// than a quarter of it, so the space is really here and not further down.
struct Hotspot: Identifiable, Sendable {
    let row: DirRow
    /// Display path.
    let path: String
    var id: Int64 { row.id }
}

/// A folder found by Explorer search.
struct SearchHit: Identifiable, Sendable, Hashable {
    let row: DirRow
    /// Display path.
    let path: String
    var id: Int64 { row.id }
}

/// Folder lookups on a private read-only connection to an index, for
/// engines that run in a detached task (per-app caches, music and media):
/// sizes become one lookup each instead of a walk. Build one per run, off
/// the main thread, and drop it when done; calls are serialized, so it can
/// sit behind `@Sendable` closures.
final class IndexLookup: @unchecked Sendable {
    private let lock = NSLock()
    private let db: IndexDB
    /// The startup disk's index holds volume paths; another drive's holds
    /// real ones.
    private let isStartup: Bool

    /// Nil when there is no index (yet) or it can't be opened.
    init?(index: String = Paths.index, isStartup: Bool = true) {
        guard FileManager.default.fileExists(atPath: index), let db = try? IndexDB(path: index, mode: .read) else { return nil }
        self.db = db
        self.isStartup = isStartup
    }

    /// The indexed folder at a display path, when the index holds exactly
    /// it and could read all of it (a locked folder's total is partial).
    func folder(_ path: String) -> DirRow? {
        let indexed = isStartup ? Paths.onVolume(path) : path
        return lock.withLock {
            guard let found = (try? db.locate(indexed))?.last, found.path == indexed, found.row.err == 0 else { return nil }
            return found.row
        }
    }

    /// Bytes under a display path, or nil when the index can't say.
    func size(of path: String) -> Int64? {
        folder(path)?.total
    }

    /// Names of the subfolders the index lists in a folder; nil when the
    /// folder isn't indexed (or wasn't readable).
    func childNames(of path: String) -> [String]? {
        guard let row = folder(path) else { return nil }
        return lock.withLock { (try? db.children(of: row.id))?.map(\.name) }
    }
}

/// Read side of an index, used by the UI. Scans write through their own
/// connection, so reads never wait on a running scan. One reader per
/// index: the startup disk's, and one for each other volume with one.
actor IndexReader {
    /// The SQLite file.
    let index: String
    /// The startup disk's index: paths there are volume paths
    /// ("/System/Volumes/Data/Users/…"); other volumes' are real paths.
    let isStartup: Bool
    private var db: IndexDB?
    private let engine: EngineChoice
    /// Set instead of `db` when the Rust engine does the reading.
    private var rust: RustEngine.Reader?

    init(index: String = Paths.index, isStartup: Bool = true, engine: EngineChoice = .current(.reading)) {
        self.index = index
        self.isStartup = isStartup
        self.engine = engine
    }

    /// What the Rust engine answers. A question it fails is logged and has
    /// no answer, as when a query fails here.
    private func asking<T>(_ rust: RustEngine.Reader, _ question: (RustEngine.Reader) throws -> T) -> T? {
        do {
            return try question(rust)
        } catch {
            ScanEngine.log.error("Reading the index: \(error.localizedDescription, privacy: .public)")
            return nil
        }
    }

    private func onVolume(_ display: String) -> String {
        isStartup ? Paths.onVolume(display) : display
    }
    /// Build folders found in the current index; recomputed after reopen().
    private var artifactCache: [Artifact]?

    private func scannedArtifacts(_ db: IndexDB) -> [Artifact] {
        if let artifactCache { return artifactCache }
        let found = ArtifactScanner.scan(db)
        artifactCache = found
        return found
    }

    /// Every folder of at least `floor`, read once per reopen(): hotspots,
    /// suggestions and growth each want a cut of the same list.
    private var bigCache: (floor: Int64, folders: [(row: DirRow, path: String)])?

    private func cachedBigFolders(_ db: IndexDB, atLeast floor: Int64) -> [(row: DirRow, path: String)] {
        if let bigCache, bigCache.floor <= floor {
            // Totals only grow toward the root, so a cut keeps every ancestor.
            return bigCache.floor == floor ? bigCache.folders : bigCache.folders.filter { $0.row.total >= floor }
        }
        let folders = Self.bigFolders(in: db, atLeast: floor)
        bigCache = (floor, folders)
        return folders
    }

    /// The floor the shared list is read at: the smallest of its users
    /// (suggestions' 10 MB; growth records from 20 MB, hotspots from 1 GB).
    static let bigFolderFloor: Int64 = 10 << 20

    func reopen() {
        artifactCache = nil
        bigCache = nil
        db = nil
        rust = nil
        guard FileManager.default.fileExists(atPath: index) else { return }
        switch engine {
        case .swift: db = try? IndexDB(path: index, mode: .read)
        case .rust: rust = try? RustEngine.Reader(index: index, isStartup: isStartup)
        }
    }

    /// The change-log position the index was last brought up to. It moves
    /// whenever anyone updates the index: the app, the `--auto-clean`
    /// agent, `Ballast --index`.
    func eventID() -> String? {
        if let rust { return asking(rust) { try $0.meta("eventId") } ?? nil }
        return db.flatMap { try? $0.meta("eventId") }
    }

    /// The same, read straight from the file, for work running off the actor.
    static func eventID(index: String) -> String? {
        guard FileManager.default.fileExists(atPath: index), let db = try? IndexDB(path: index, mode: .read) else { return nil }
        return try? db.meta("eventId")
    }

    func overview() -> Overview? {
        if let rust { return asking(rust) { try $0.overview() } ?? nil }
        return db.flatMap { Self.overview($0, home: isStartup) }
    }

    /// Static so command-line runs can read the index without the actor.
    /// `home` looks up the home folder, which only the startup disk has.
    static func overview(_ db: IndexDB, home findHome: Bool = true) -> Overview? {
        guard let root = try? db.root() else { return nil }
        let homePath = Paths.onVolume(NSHomeDirectory())
        let home = findHome ? (try? db.locate(homePath))?.last.flatMap { $0.path == homePath ? $0.row : nil } : nil
        // A drive's .Trashes only lets each user into their own folder; it
        // can't be read by design, so it isn't news worth a note.
        let locked = ((try? db.unreadable()) ?? []).filter { findHome || !($0.name == ".Trashes" && $0.parent == root.id) }
        return Overview(
            root: root,
            top: (try? db.children(of: root.id)) ?? [],
            home: home,
            homeChildren: home.flatMap { try? db.children(of: $0.id) } ?? [],
            lockedByPermissions: locked.count { $0.err == EACCES },
            lockedByPrivacy: locked.count { $0.err != EACCES },
            scannedAt: (try? db.meta("scannedAt")).flatMap { $0.flatMap(Double.init) }.map(Date.init(timeIntervalSince1970:))
        )
    }

    /// Root-first breadcrumb plus the folder's children, biggest first, and
    /// the large files directly in it (nil until a full scan has listed them).
    func explore(_ id: Int64) -> (trail: [DirRow], children: [DirRow], files: [LargeFile]?) {
        if let rust {
            guard let found = asking(rust, { try $0.folder(id) }) else { return ([], [], nil) }
            return (found.trail, found.children, found.files.map { files in
                Self.files(files.map { ($0.id, $0.dir, $0.file) }, in: found.trail)
            })
        }
        guard let db else { return ([], [], nil) }
        let trail = (try? db.chain(to: id)) ?? []
        var files: [LargeFile]?
        if Self.hasLargeFiles(db), let rows = try? db.largeFiles(in: id) {
            files = Self.files(rows, in: trail)
        }
        return (trail, (try? db.children(of: id)) ?? [], files)
    }

    private static func files(_ rows: [(id: Int64, dir: Int64, file: WalkFile)], in trail: [DirRow]) -> [LargeFile] {
        let folder = Paths.display(trail.map(\.name).joined(separator: "/"))
        return rows.map { LargeFile(row: $0, path: (folder == "/" ? "" : folder) + "/" + $0.file.name) }
    }

    /// Deepest indexed folder on `path` (a volume path).
    func deepest(_ path: String) -> Int64? {
        if let rust { return (asking(rust) { try $0.locate(path) } ?? nil)?.row.id }
        return (try? db?.locate(path))??.last?.row.id
    }

    func path(of id: Int64) -> String? {
        if let rust {
            guard let trail = asking(rust, { try $0.folder(id) })?.trail else { return nil }
            return trail.map(\.name).joined(separator: "/")
        }
        return try? db?.path(of: id)
    }

    /// Size of an exactly indexed folder, for items dragged onto the list.
    func size(ofPath path: String) -> (bytes: Int64, newest: Int64)? {
        let volumePath = onVolume(path)
        if let rust {
            guard let found = asking(rust, { try $0.locate(volumePath) }) ?? nil, found.isExact else { return nil }
            return (found.row.total, found.row.newest)
        }
        guard let found = (try? db?.locate(volumePath))??.last, found.path == volumePath else { return nil }
        return (found.row.total, found.row.newest)
    }

    /// Volume paths of unreadable folders; `permissionsOnly` limits the list
    /// to ones root can open.
    func lockedPaths(permissionsOnly: Bool) -> [String] {
        if let rust { return (asking(rust) { try $0.locked(permissionsOnly: permissionsOnly) } ?? []).map(onVolume) }
        guard let db, let rows = try? db.unreadable() else { return [] }
        return rows
            .filter { !permissionsOnly || $0.err == EACCES }
            .compactMap { try? db.path(of: $0.id) }
    }

    // MARK: Large files

    /// Whether a full scan has listed every large file in this index.
    static func hasLargeFiles(_ db: IndexDB) -> Bool {
        (try? db.meta(ScanEngine.largeFilesKey)) == String(LargeFiles.threshold)
    }

    /// Every large file in the index, largest first.
    func largeFiles() -> LargeFileList {
        if let rust {
            guard let files = asking(rust, { try $0.largeFiles() }) ?? nil else { return .empty }
            return LargeFileList(files: files, isComplete: true)
        }
        return db.map(Self.largeFiles) ?? .empty
    }

    static func largeFiles(_ db: IndexDB) -> LargeFileList {
        guard hasLargeFiles(db), let rows = try? db.largeFiles() else { return .empty }
        var paths: [Int64: String] = [:]
        func path(_ id: Int64) -> String? {
            if let known = paths[id] { return known }
            guard let row = try? db.row(id) else { return nil }
            let full = row.parent.map { path($0).map { $0 + "/" + row.name } } ?? row.name
            paths[id] = full
            return full
        }
        let files = rows.compactMap { row in
            path(row.dir).map { LargeFile(row: row, path: Paths.display($0 + "/" + row.file.name)) }
        }
        return LargeFileList(files: files, isComplete: true)
    }

    // MARK: Search

    /// Folders anywhere on the disk whose name contains `text`, biggest first.
    func search(_ text: String, limit: Int = 200) -> [SearchHit] {
        if let rust {
            return (asking(rust) { try $0.search(text, limit: limit) } ?? []).map { SearchHit(row: $0.row, path: $0.path) }
        }
        guard let db, let rows = try? db.search(text, limit: limit) else { return [] }
        // Hits share ancestors, so each folder's path is looked up once.
        var paths: [Int64: String] = [:]
        func path(_ id: Int64) -> String? {
            if let known = paths[id] { return known }
            guard let row = try? db.row(id) else { return nil }
            let full = row.parent.map { path($0).map { $0 + "/" + row.name } } ?? row.name
            paths[id] = full
            return full
        }
        return rows.compactMap { row in path(row.id).map { SearchHit(row: row, path: Paths.display($0)) } }
    }

    // MARK: Growth

    /// Sizes worth keeping for "what grew": display path → bytes for every
    /// folder of at least the store's floor.
    func growthSizes() -> [String: Int64] {
        if let rust {
            return Self.growthSizes((asking(rust) { try $0.bigFolders(atLeast: GrowthStore.floor) } ?? []).map { ($0.row, $0.path) })
        }
        guard let db else { return [:] }
        return Self.growthSizes(bigFolders(db, atLeast: GrowthStore.floor))
    }

    static func growthSizes(_ db: IndexDB) -> [String: Int64] {
        growthSizes(bigFolders(in: db, atLeast: GrowthStore.floor))
    }

    private static func growthSizes(_ big: [(row: DirRow, path: String)]) -> [String: Int64] {
        Dictionary(big.map { ($0.path, $0.row.total) }, uniquingKeysWith: max)
    }

    /// Big folders from the list shared since the last reopen(). The startup
    /// disk reads it once at the suggestions' floor and cuts it for the rest.
    private func bigFolders(_ db: IndexDB, atLeast floor: Int64) -> [(row: DirRow, path: String)] {
        let base = isStartup ? min(floor, Self.bigFolderFloor) : floor
        let folders = cachedBigFolders(db, atLeast: base)
        return floor > base ? folders.filter { $0.row.total >= floor } : folders
    }

    // MARK: Suggestions

    /// Known locations, project build output, and big folders nobody has
    /// touched in `staleMonths` (six unless changed in Settings).
    func cleanup(staleMonths: Int) -> [ScanResult] {
        if let rust {
            guard isStartup else { return [] }
            return (asking(rust) { try $0.suggestions(staleMonths: staleMonths, liveTools: true) } ?? []).map { result in
                var result = result
                result.takeMeasurement()
                return result
            }
        }
        guard isStartup, let db else { return [] }
        return Self.cleanup(db, staleMonths: staleMonths, artifacts: scannedArtifacts(db),
                            big: bigFolders(db, atLeast: Self.bigFolderFloor), includeLiveTools: true)
    }

    /// `artifacts` comes from ArtifactScanner, which the actor caches.
    static func cleanup(_ db: IndexDB, staleMonths: Int, artifacts found: [Artifact],
                        includeLiveTools: Bool = false) -> [ScanResult] {
        cleanup(db, staleMonths: staleMonths, artifacts: found,
                big: bigFolders(in: db, atLeast: bigFolderFloor), includeLiveTools: includeLiveTools)
    }

    /// `big` is every folder of at least `bigFolderFloor`, with its display path.
    static func cleanup(_ db: IndexDB, staleMonths: Int, artifacts found: [Artifact],
                        big: [(row: DirRow, path: String)], includeLiveTools: Bool = false) -> [ScanResult] {
        func size(_ display: String) -> DirRow? {
            let path = Paths.onVolume(display)
            guard let found = (try? db.locate(path))?.last, found.path == path else { return nil }
            return found.row
        }
        let temporary = TemporarySuggestions.results(db)
        let telegram = TelegramCleaner.results(db)
        let photos = PhotosLibraryCleaner.results(db)
        let agents = AgentStorage.results(db)
        let databases = SQLiteCompaction.results(db: db)
        let archives = XcodeArchives.results(db)
        let aiModels = AIModelsCleaner.results(db, ollamaModels: includeLiveTools ? nil : [])
        let android = AndroidCleaner.results(db)
        let simulators = SimulatorCleaner.results(db)
        let lfs = DockerCleaner.gitLFSResults(db)
        let docker = includeLiveTools ? DockerCleaner.results(usage: DockerCleaner.liveUsage(timeout: .seconds(3))) : []
        let recordings = ScreenRecordings.results()
        var seenDynamic = Set<String>()
        let dynamic = (temporary + telegram + photos + agents + databases + archives + aiModels + android + simulators + lfs + docker + recordings).filter {
            seenDynamic.insert($0.target.path).inserted
        }
        let dynamicPaths = seenDynamic
        // When individual older Xcode archives are parsed, replace the blunt
        // whole-folder Archives target so the newest build's dSYMs stay protected.
        let replacedParents: Set<String> = {
            var set = Set<String>()
            if !archives.isEmpty { set.insert("\(Catalog.home)/Library/Developer/Xcode/Archives") }
            return set
        }()
        let known: [ScanResult] = Catalog.targets.compactMap { target in
            guard !dynamicPaths.contains(target.path), !replacedParents.contains(target.path) else { return nil }
            // Some tools clear one folder inside: that one's size, then.
            var cleared = target.path
            if case .all(let inside?) = target.action?.reach { cleared += "/" + inside }
            guard let row = size(cleared) else { return nil }
            // What emptying keeps (pip's cache in ~/Library/Caches) is
            // listed on its own, not in this entry's size.
            var bytes = row.total
            var excluding: [String] = []
            if target.action == .contents {
                bytes -= Catalog.kept(inside: target.path).compactMap { size($0)?.total }.reduce(0, +)
            } else {
                // Subtract child items surfaced separately (e.g. Telegram media/DBs,
                // Claude VM/caches, individual AI models, Hugging Face models,
                // Docker unused images, Android images) so totals never double-count.
                let nested = dynamic.filter { $0.target.path.hasPrefix(target.path + "/") }
                let outermost = nested.filter { item in
                    !nested.contains { other in other.target.path != item.target.path && item.target.path.hasPrefix(other.target.path + "/") }
                }
                bytes = max(bytes - outermost.reduce(0) { $0 + $1.bytes }, 0)
                excluding = outermost.map(\.target.path)
            }
            guard bytes > 0 else { return nil }
            var result = ScanResult(target: target, bytes: bytes, newest: row.newest, excluding: excluding)
            // Homebrew's own preview, once it has run, says what goes.
            if target.name == "Homebrew", let preview = Homebrew.loadExtras(prefix: target.path)?.fullCleanup {
                guard preview.bytes >= 1 << 20 else { return nil }
                result.measured = Reclaim(atLeast: nil, upTo: preview.bytes)
            }
            return result
        }
        let artifacts = results(for: found).filter { artifact in
            !temporary.contains { artifact.target.path == $0.target.path || artifact.target.path.hasPrefix($0.target.path + "/") }
        }
        let worktrees = AgentWorktrees.results(db)
        let claimed = Set(known.map(\.target.path) + dynamic.map(\.target.path) + artifacts.map(\.target.path)
                          + worktrees.map(\.target.path))
        return (known + dynamic + worktrees + artifacts + stale(big, months: staleMonths, excluding: claimed)).map { result in
            var result = result
            result.takeMeasurement()
            return result
        }
    }

    func hotspots(limit: Int = 10, atLeast floor: Int64 = 1 << 30) -> [Hotspot] {
        if let rust {
            return (asking(rust) { try $0.hotspots(limit: limit, atLeast: floor) } ?? []).map { Hotspot(row: $0.row, path: $0.path) }
        }
        guard let db else { return [] }
        let big = bigFolders(db, atLeast: floor)
        let largestChild = Dictionary(
            big.compactMap { entry in entry.row.parent.map { ($0, entry.row.total) } },
            uniquingKeysWith: max
        )
        return big
            .filter { $0.row.parent != nil }
            .filter { Double(largestChild[$0.row.id] ?? 0) < Double($0.row.total) * 0.25 }
            .sorted { $0.row.total > $1.row.total }
            .prefix(limit)
            .map { Hotspot(row: $0.row, path: $0.path) }
    }

    /// Every folder of at least `bytes`, with its display path. Totals only
    /// grow toward the root, so each row's ancestors are in the set too.
    private static func bigFolders(in db: IndexDB, atLeast bytes: Int64) -> [(row: DirRow, path: String)] {
        guard let rows = try? db.rows(atLeast: bytes) else { return [] }
        let byID = Dictionary(rows.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var paths: [Int64: String] = [:]
        func path(_ id: Int64) -> String? {
            if let known = paths[id] { return known }
            guard let row = byID[id] else { return nil }
            let full = row.parent.map { path($0).map { $0 + "/" + row.name } } ?? row.name
            paths[id] = full
            return full
        }
        return rows.compactMap { row in path(row.id).map { (row, Paths.display($0)) } }
    }

    /// Suggestions for build folders: "app/node_modules" for projects in
    /// ~/projects, "~/…" elsewhere at home, "Drive/…" on other drives.
    static func results(for artifacts: [Artifact]) -> [ScanResult] {
        let projects = Catalog.home + "/projects/"
        return artifacts.filter { $0.bytes >= 1 << 20 }.map { artifact in
            let name = artifact.path.hasPrefix(projects) ? String(artifact.path.dropFirst(projects.count))
                : artifact.path.hasPrefix("/Volumes/") ? String(artifact.path.dropFirst("/Volumes/".count))
                : artifact.path.replacingOccurrences(of: Catalog.home, with: "~")
            return ScanResult(
                target: Target(name: name, path: artifact.path, category: .artifacts, action: .remove),
                bytes: artifact.bytes, newest: artifact.projectNewest,
                kind: artifact.kind, projectNewest: artifact.projectNewest
            )
        }
    }

    /// Build folders on this volume as suggestions, for other drives.
    func artifactSuggestions() -> [ScanResult] {
        Self.results(for: allArtifacts())
    }

    /// Every confirmed build folder, any size: what auto-clean rules act on.
    func allArtifacts() -> [Artifact] {
        if let rust { return asking(rust) { try $0.artifacts() } ?? [] }
        guard let db else { return [] }
        return scannedArtifacts(db)
    }

    private static func stale(_ big: [(row: DirRow, path: String)], months: Int, excluding claimed: Set<String>) -> [ScanResult] {
        let cutoff = Int64(Date.now.addingTimeInterval(-Double(months) * 30.44 * 86_400).timeIntervalSince1970)
        let library = Catalog.home + "/Library/"
        let candidates = big.filter { entry in
            entry.row.total >= 500 << 20
                && entry.row.newest > 0 && entry.row.newest < cutoff
                && Cleaner.canRemove(entry.path)
                && !entry.path.hasPrefix(library)
                && !SafetyCheck.isPartOfLibraryBundle(entry.path)
                && !claimed.contains { entry.path == $0 || entry.path.hasPrefix($0 + "/") || $0.hasPrefix(entry.path + "/") }
        }
        return outermost(candidates).sorted { $0.row.total > $1.row.total }.prefix(50).map { entry in
            ScanResult(
                target: Target(
                    name: entry.path.replacingOccurrences(of: Catalog.home, with: "~"),
                    path: entry.path, category: .stale, action: .remove
                ),
                bytes: entry.row.total,
                newest: entry.row.newest
            )
        }
    }

    /// Drops entries nested inside another entry: node_modules inside
    /// node_modules is already counted by the outer one.
    private static func outermost(_ entries: [(row: DirRow, path: String)]) -> [(row: DirRow, path: String)] {
        var kept: [(row: DirRow, path: String)] = []
        var keptPaths = Set<String>()
        for entry in entries.sorted(by: { $0.path < $1.path }) {
            var ancestor = (entry.path as NSString).deletingLastPathComponent
            var nested = false
            while ancestor.count > 1 {
                if keptPaths.contains(ancestor) { nested = true; break }
                ancestor = (ancestor as NSString).deletingLastPathComponent
            }
            if !nested {
                kept.append(entry)
                keptPaths.insert(entry.path)
            }
        }
        return kept
    }
}
