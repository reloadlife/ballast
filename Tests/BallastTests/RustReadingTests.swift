import Foundation
import Testing
@testable import Ballast

/// The same index read by both engines: every question has to get the same
/// answer, and the suggestion list the same rows.
@Suite struct RustReadingTests {
    private static let home = NSHomeDirectory()
    private static let now = Int64(Date.now.timeIntervalSince1970)

    /// An index made up from display paths, without the folders existing.
    private static func index(
        _ folders: [String: (own: Int64, newest: Int64)], at path: String, root: String = Paths.volumeRoot,
        errors: [String: Int32] = [:], files: [String: [WalkFile]] = [:]
    ) throws {
        final class Node {
            var own: Int64 = 0, total: Int64 = 0, newest: Int64 = 0
            var err: Int32 = 0
            var large: [WalkFile] = []
            var children: [String: Node] = [:]
        }
        let top = Node()
        func node(_ display: String) -> Node {
            let inside = display.hasPrefix(root + "/") ? String(display.dropFirst(root.count)) : display
            return inside.split(separator: "/").reduce(top) { parent, name in
                if let known = parent.children[String(name)] { return known }
                let made = Node()
                parent.children[String(name)] = made
                return made
            }
        }
        for (path, size) in folders { (node(path).own, node(path).newest) = size }
        for (path, err) in errors { node(path).err = err }
        for (path, list) in files { node(path).large = list }
        func add(_ node: Node) {
            node.children.values.forEach(add)
            node.total = node.own + node.children.values.reduce(0) { $0 + $1.total }
            node.newest = max(node.newest, node.children.values.map(\.newest).max() ?? 0)
        }
        add(top)
        let db = try IndexDB(path: path, mode: .build)
        var next: Int64 = 0
        func store(_ node: Node, _ name: String, parent: Int64?) throws {
            next += 1
            let id = next
            try db.upsert(id: id, parent: parent, name: name, node: WalkNode(
                local: 0, parent: 0, name: name, own: node.own, ownFiles: 1, total: node.total, files: 1, err: node.err,
                newest: node.newest, large: node.large), fresh: true)
            for (name, child) in node.children.sorted(by: { $0.key < $1.key }) { try store(child, name, parent: id) }
        }
        try store(top, root, parent: nil)
        try db.createIndexes()
        try db.setMeta("eventId", "77")
        try db.setMeta("scannedAt", "1790000000.25")
        try db.setMeta(ScanEngine.largeFilesKey, String(LargeFiles.threshold))
        db.close()
    }

    /// Both engines' readers on one index.
    private struct Pair {
        let folder: URL
        let swift, rust: IndexReader

        init(isStartup: Bool = true, _ build: (String) throws -> Void) async throws {
            folder = FileManager.default.temporaryDirectory.appending(path: "ballast-reading-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            let index = folder.appending(path: "index.sqlite").path
            try build(index)
            swift = IndexReader(index: index, isStartup: isStartup, engine: .swift)
            rust = IndexReader(index: index, isStartup: isStartup, engine: .rust)
            await swift.reopen()
            await rust.reopen()
        }

        func remove() { try? FileManager.default.removeItem(at: folder) }
    }

    /// Every field that shows or decides something.
    private static func describe(_ result: ScanResult) -> String {
        let target = result.target
        return "\(target.name) | \(target.category) | \(target.action.map { "\($0)" } ?? "review") | \(target.isDirectory) | "
            + "\(target.terminalCommand ?? "-") | \(result.bytes) | \(result.newest) | \(result.kind?.rawValue ?? "-") | "
            + "\(result.projectNewest) | \(result.reclaim) | without \(result.excluding.sorted())"
    }

    private func expectEqual(_ swift: [ScanResult], _ rust: [ScanResult]) {
        let rows = { (list: [ScanResult]) in Dictionary(list.map { ($0.target.path, Self.describe($0)) }, uniquingKeysWith: { $0 + " AND " + $1 }) }
        let (swift, rust) = (rows(swift), rows(rust))
        for path in Set(swift.keys).union(rust.keys).sorted() where swift[path] != rust[path] {
            Issue.record("\(path)\n  Swift: \(swift[path] ?? "not listed")\n  Rust:  \(rust[path] ?? "not listed")")
        }
    }

    @Test func questionsGetTheSameAnswers() async throws {
        let big: Int64 = 3 << 30
        let film = WalkFile(name: "film.mov", bytes: 60_000_000, size: 59_999_999, modified: 5, inode: .max - 3)
        let pair = try await Pair { index in
            try Self.index([
                Self.home + "/Movies": (big, 10), Self.home + "/Movies/50%_done": (2 << 30, 20), Self.home + "/a'b/ünï": (30 << 20, 30),
                "/Library/Caches/x": (big, 40), "/opt/spread/one": (big, 50), "/opt/spread/two": (big, 60), "/small": (5, 70),
            ], at: index, errors: ["/locked": EACCES, "/private/var/db/hidden": EPERM], files: [Self.home + "/Movies": [film]])
        }
        defer { pair.remove() }
        #expect(await pair.rust.eventID() == "77")
        #expect(await pair.rust.eventID() == (await pair.swift.eventID()))
        #expect(await "\(String(describing: pair.rust.overview()))" == "\(String(describing: pair.swift.overview()))")
        for permissionsOnly in [true, false] {
            #expect(await Set(pair.rust.lockedPaths(permissionsOnly: permissionsOnly))
                == Set(await pair.swift.lockedPaths(permissionsOnly: permissionsOnly)))
        }
        for text in ["mov", "%", "_d", "ÜN", " x ", "", "nothing"] {
            #expect(await Set(pair.rust.search(text)) == Set(await pair.swift.search(text)), "\(text)")
        }
        #expect(await pair.rust.growthSizes() == (await pair.swift.growthSizes()))
        #expect(await pair.rust.largeFiles().files == (await pair.swift.largeFiles().files))
        #expect(await pair.rust.largeFiles().isComplete)
        let spots = await (rust: pair.rust.hotspots(), swift: pair.swift.hotspots())
        #expect(Set(spots.rust.map(\.path)) == Set(spots.swift.map(\.path)))
        #expect(!spots.swift.isEmpty)
        for path in [Self.home + "/Movies", Self.home + "/Movies/none", "/small", "/none", "/"] {
            let indexed = Paths.onVolume(path)
            let id = await pair.swift.deepest(indexed)
            #expect(await pair.rust.deepest(indexed) == id, "\(path)")
            let size = await (rust: pair.rust.size(ofPath: path), swift: pair.swift.size(ofPath: path))
            #expect(size.rust?.bytes == size.swift?.bytes && size.rust?.newest == size.swift?.newest, "\(path)")
            guard let id else { continue }
            #expect(await pair.rust.path(of: id) == (await pair.swift.path(of: id)))
            let folder = await (rust: pair.rust.explore(id), swift: pair.swift.explore(id))
            #expect(folder.rust.trail == folder.swift.trail)
            #expect(Set(folder.rust.children) == Set(folder.swift.children))
            #expect(folder.rust.files == folder.swift.files)
        }
    }

    @Test func anotherDriveReadsTheSame() async throws {
        let pair = try await Pair(isStartup: false) { index in
            try Self.index(["/Volumes/Stick/photos": (4 << 20, 1), "/Volumes/Stick/a/b": (2 << 20, 2),
                            "/Volumes/Stick/tiny": (9, 3)],
                           at: index, root: "/Volumes/Stick", errors: ["/Volumes/Stick/.Trashes": EACCES])
        }
        defer { pair.remove() }
        #expect(await "\(String(describing: pair.rust.overview()))" == "\(String(describing: pair.swift.overview()))")
        // A stick is small: folders count from 1 MB there.
        let spots = await (rust: pair.rust.hotspots(atLeast: 1 << 20), swift: pair.swift.hotspots(atLeast: 1 << 20))
        #expect(Set(spots.rust.map(\.path)) == Set(spots.swift.map(\.path)))
        #expect(spots.swift.count == 2)
        #expect(await pair.rust.cleanup(staleMonths: 6).isEmpty)
    }

    /// Every place in the catalog, build folders of every kind that's on the
    /// disk here, and folders nobody has touched.
    @Test func theSuggestionListIsTheSame() async throws {
        let fm = FileManager.default
        let projects = URL(fileURLWithPath: Self.home).appending(path: "ballast-suggest-\(UUID().uuidString)")
        defer { try? fm.removeItem(at: projects) }
        for folder in ["js/node_modules/x/node_modules", "js/dist", "rust/target", "py/.venv", "ios/Carthage/Build", "plain/target"] {
            try fm.createDirectory(at: projects.appending(path: folder), withIntermediateDirectories: true)
        }
        for file in ["js/package.json", "rust/Cargo.toml", "py/.venv/pyvenv.cfg", "py/requirements.txt", "ios/Cartfile"] {
            try Data("x".utf8).write(to: projects.appending(path: file))
        }
        let base = projects.path, home = Self.home, now = Self.now
        let pair = try await Pair { index in
            var folders: [String: (own: Int64, newest: Int64)] = [:]
            for (i, target) in Catalog.targets.enumerated() { folders[target.path] = (Int64(i + 3) << 20, now - Int64(i)) }
            // Tools that clear one folder inside, and what emptying keeps.
            for (i, path) in (["/.npm/_cacache", "/go/pkg/mod", "/go/mod"].map { home + $0 } + Catalog.keptWhenEmptying).enumerated() {
                folders[path] = (Int64(i + 1) << 20, now)
            }
            for (i, path) in ["js/node_modules", "js/node_modules/x/node_modules", "js/dist", "rust/target", "py/.venv",
                              "ios/Carthage/Build", "plain/target"].enumerated() {
                folders[base + "/" + path] = (Int64(i + 2) << 20, now - 1_000)
            }
            let old = now - 3 * 365 * 86_400
            for (i, path) in ["/old/films", "/old/films/raw", "/Movies/2019", "/Library/Stale", "/Pictures/Old.photoslibrary",
                              "/.oldtool/data"].enumerated() {
                folders[home + path] = (Int64(600 + i) << 20, old)
            }
            for path in ["/opt/forgotten", "/Users/Shared/forgotten", "/System/forgotten", "/usr/local/lib/forgotten"] {
                folders[path] = (700 << 20, old)
            }
            folders[home + "/undated"] = (900 << 20, 0)
            folders[home + "/recent"] = (900 << 20, now)
            try Self.index(folders, at: index)
        }
        defer { pair.remove() }
        for months in [6, 24, 60] {
            let lists = await (swift: pair.swift.cleanup(staleMonths: months), rust: pair.rust.cleanup(staleMonths: months))
            #expect(lists.swift.count > Catalog.targets.count / 2)
            expectEqual(lists.swift, lists.rust)
        }
        expectEqual(await pair.swift.artifactSuggestions(), await pair.rust.artifactSuggestions())
        #expect(await pair.swift.allArtifacts().count >= 4)
    }
}
