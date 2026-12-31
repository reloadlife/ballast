import Darwin
import Foundation
import Testing
@testable import Ballast

/// The Swift and the Rust engine on the same folders: every row they store
/// has to be equal.
@Suite struct RustScanTests {
    /// A folder indexed as if it were a volume, once by each engine.
    private struct Drive {
        let base: URL
        let root: URL

        init() throws {
            base = FileManager.default.temporaryDirectory.appending(path: "ballast-rust-\(UUID().uuidString)")
            root = base.appending(path: "Drive")
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        }

        func remove() {
            chmod(path("locked"), 0o755)
            try? FileManager.default.removeItem(at: base)
        }

        func path(_ relative: String) -> String { root.path + "/" + relative }

        func write(_ relative: String, bytes: Int) throws {
            let url = root.appending(path: relative)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(repeating: 7, count: bytes).write(to: url)
        }

        func link(_ existing: String, as new: String) throws {
            try FileManager.default.linkItem(atPath: path(existing), toPath: path(new))
        }

        func target(_ engine: EngineChoice, journaled: Bool = true) throws -> IndexTarget {
            var st = stat()
            lstat(root.path, &st)
            let uuid = try #require(try root.resourceValues(forKeys: [.volumeUUIDStringKey]).volumeUUIDString)
            let volume = MountedVolume(uuid: uuid, name: "Test", path: root.path, format: "APFS", isReadOnly: false,
                                       isJournaled: journaled, isRemovable: true, total: 5, free: 1, device: st.st_dev)
            return IndexTarget(index: base.path + "/\(engine)/index.sqlite", root: root.path, device: st.st_dev, volume: volume)
        }

        func scan(_ engine: EngineChoice) throws -> Int {
            try ScanEngine.fullScan(try target(engine), report: { _ in }, cancel: CancelFlag(), engine: engine)
        }

        func contents(_ engine: EngineChoice) throws -> Contents { try Contents(index: try target(engine).index) }
    }

    /// Everything an index holds, by path instead of row id.
    private struct Contents {
        struct Row: Equatable {
            let own, ownFiles, total, files, newest: Int64
            let err: Int32
            let large: [WalkFile]
        }

        var rows: [String: Row] = [:]
        var meta: [String: String] = [:]

        init(index: String) throws {
            let db = try IndexDB(path: index, mode: .read)
            func add(_ row: DirRow, _ path: String) throws {
                let large = try db.largeFiles(in: row.id).map(\.file).sorted { $0.name < $1.name }
                rows[path] = Row(own: row.own, ownFiles: row.ownFiles, total: row.total, files: row.files,
                                 newest: row.newest, err: row.err, large: large)
                for child in try db.children(of: row.id) { try add(child, path + "/" + child.name) }
            }
            try add(try #require(try db.root()), "")
            // When it ran, and what the log had reached by then, differ.
            for key in ["schema", "largeFiles", "excluded", "volume", "mountPath", "volumeName", "format", "journaled",
                        "removable", "totalBytes"] {
                meta[key] = try db.meta(key)
            }
        }
    }

    private func expectEqual(_ drive: Drive, _ when: Comment) throws {
        let swift = try drive.contents(.swift), rust = try drive.contents(.rust)
        #expect(rust.meta == swift.meta, when)
        #expect(Set(rust.rows.keys) == Set(swift.rows.keys), when)
        for (path, row) in swift.rows where rust.rows[path] != row {
            Issue.record("\(when): \(path) is \(row) in Swift, \(rust.rows[path].map { "\($0)" } ?? "missing") in Rust")
        }
    }

    private func populate(_ drive: Drive) throws {
        for project in 0..<40 {
            for file in 0..<12 { try drive.write("projects/p\(project)/src/f\(file).swift", bytes: 900 * (file + 1)) }
            try drive.write("projects/p\(project)/node_modules/a/b/c/index.js", bytes: 40_000)
        }
        try drive.write("videos/film.mov", bytes: 60_000_000)
        try drive.write("names/über/日本語/e\u{301}.txt", bytes: 5_000)
        try drive.write("names/a'b\"c\\d/x.txt", bytes: 5_000)
        try drive.write("locked/secret.txt", bytes: 5_000)
        chmod(drive.path("locked"), 0)
        try FileManager.default.createDirectory(atPath: drive.path("empty/inside"), withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(atPath: drive.path("link"), withDestinationPath: "/usr")
        // Two names in one folder: both engines count the file there once.
        try drive.link("videos/film.mov", as: "videos/same.mov")
        // A date in the future is ignored.
        var future = [timeval(tv_sec: Int(Date.now.timeIntervalSince1970) + 90 * 86_400, tv_usec: 0),
                      timeval(tv_sec: Int(Date.now.timeIntervalSince1970) + 90 * 86_400, tv_usec: 0)]
        utimes(drive.path("projects/p0/src/f0.swift"), &future)
    }

    @Test func theAppAndTheLibraryShareOneSQLite() {
        #expect(RustEngine.sharesSQLite)
    }

    @Test func fullScansStoreTheSame() throws {
        let drive = try Drive()
        defer { drive.remove() }
        try populate(drive)
        #expect(try drive.scan(.rust) == (try drive.scan(.swift)))
        try expectEqual(drive, "full scan")
        #expect(try drive.contents(.rust).rows["/videos"]?.large.count == 1)
        #expect(try drive.contents(.rust).rows["/locked"]?.err == EACCES)
    }

    /// Swift counts a hard-linked file in whichever folder it reaches first,
    /// Rust in the first by path: only what holds both has to agree.
    @Test func hardLinksAcrossFoldersCountOnce() throws {
        let drive = try Drive()
        defer { drive.remove() }
        try drive.write("a/one", bytes: 200_000)
        try drive.write("b/two", bytes: 100_000)
        try drive.link("a/one", as: "b/one")
        try drive.link("b/two", as: "a/two")
        for engine in [EngineChoice.swift, .rust] { _ = try drive.scan(engine) }
        #expect(try drive.contents(.rust).rows[""] == (try drive.contents(.swift).rows[""]))
    }

    @Test func rescansStoreTheSame() throws {
        let drive = try Drive()
        defer { drive.remove() }
        try populate(drive)
        for engine in [EngineChoice.swift, .rust] { _ = try drive.scan(engine) }
        try change(drive)
        let folders = ["projects/p1", "projects/p2", "projects/p2/src", "new/deep", "videos", "locked", "gone"].map(drive.path)
        for engine in [EngineChoice.swift, .rust] {
            try ScanEngine.rescan(folders, target: try drive.target(engine), title: "Measuring", report: { _ in },
                                  cancel: CancelFlag(), engine: engine)
        }
        try expectEqual(drive, "rescan")
    }

    private func change(_ drive: Drive) throws {
        try FileManager.default.removeItem(atPath: drive.path("projects/p1"))
        try drive.write("projects/p2/src/more.swift", bytes: 70_000)
        try drive.write("new/deep/er/file", bytes: 30_000)
        try FileManager.default.removeItem(atPath: drive.path("videos/film.mov"))
        chmod(drive.path("locked"), 0o755)
    }

    /// Both read the system's own change log, one after the other. With other
    /// tests busy on the same disk macOS sometimes drops events in between,
    /// which only one of them then sees: start over with a new folder.
    @Test func updatesStoreTheSame() async throws {
        for _ in 0..<8 where try await compareUpdates() { return }
        Issue.record("The change log never held long enough to compare the engines")
    }

    /// False when the log lost track of the changes.
    private func compareUpdates() async throws -> Bool {
        let drive = try Drive()
        defer { drive.remove() }
        try populate(drive)
        let engines = [EngineChoice.swift, .rust]
        for engine in engines { _ = try drive.scan(engine) }
        try change(drive)
        let deadline = Date.now.addingTimeInterval(20)
        while true {
            for engine in engines {
                do {
                    try ScanEngine.update(try drive.target(engine), report: { _ in }, cancel: CancelFlag(), engine: engine)
                } catch ScanEngine.Failure.needsFullScan(let reason) {
                    #expect(reason == .historyLost)
                    return false
                }
            }
            // The log has them a moment after they're made.
            let arrived = try engines.allSatisfy {
                let rows = try drive.contents($0).rows
                return rows["/projects/p1"] == nil && rows["/new/deep/er"] != nil && rows["/locked"]?.err == 0
                    && rows["/projects/p2/src"]?.ownFiles == 13 && rows["/videos"]?.ownFiles == 1
            }
            if arrived || Date.now > deadline { break }
            try await Task.sleep(for: .milliseconds(500))
        }
        try expectEqual(drive, "update")
        return true
    }

    @Test func failuresAreTheSame() throws {
        let drive = try Drive()
        defer { drive.remove() }
        // Swift looks at the flag every thousand files or so.
        for file in 0..<1_100 { try drive.write("many/\(file)", bytes: 1) }
        for engine in [EngineChoice.swift, .rust] {
            #expect(throws: ScanEngine.Failure.needsFullScan(.noIndex)) {
                try ScanEngine.update(try drive.target(engine), report: { _ in }, cancel: CancelFlag(), engine: engine)
            }
            _ = try drive.scan(engine)
            #expect(throws: ScanEngine.Failure.needsFullScan(.notJournaled)) {
                try ScanEngine.update(try drive.target(engine, journaled: false), report: { _ in }, cancel: CancelFlag(),
                                      engine: engine)
            }
            let target = try drive.target(engine)
            let lock = try ScanEngine.IndexLock.acquire(index: target.index, wait: false, cancel: CancelFlag(), report: { _ in })
            #expect(throws: ScanEngine.Failure.busy) {
                try ScanEngine.fullScan(target, report: { _ in }, cancel: CancelFlag(), waitForLock: false, engine: engine)
            }
            lock.release()
            let cancelled = CancelFlag()
            cancelled.set()
            #expect(throws: CancellationError.self) {
                try ScanEngine.fullScan(target, report: { _ in }, cancel: cancelled, engine: engine)
            }
        }
    }

    @Test func progressReachesSwift() throws {
        let drive = try Drive()
        defer { drive.remove() }
        try drive.write("a", bytes: 1)
        let titles = Titles()
        try ScanEngine.fullScan(try drive.target(.rust), report: { titles.add($0.title) }, cancel: CancelFlag(), engine: .rust)
        #expect(titles.all.contains("Scanning Test") && titles.all.contains("Saving index"))
    }

    private final class Titles: @unchecked Sendable {
        private let lock = NSLock()
        private var titles: [String] = []
        func add(_ title: String) { lock.withLock { titles.append(title) } }
        var all: [String] { lock.withLock { titles } }
    }
}
