import Darwin
import Foundation
import SQLite3

/// Inspects and compacts bloated SQLite databases in place (`VACUUM`).
/// Reading reclaimable space parses only the 100-byte SQLite header, so it
/// never locks a live database or creates WAL files.
enum SQLiteCompaction {
    struct Header: Sendable, Equatable {
        let pageSize: Int64
        let pageCount: Int64
        let freelistCount: Int64

        var reclaimableBytes: Int64 { freelistCount * pageSize }
    }

    struct Candidate: Sendable, Equatable {
        let name: String
        let path: String
        let owners: [String]
        /// Unknown/discovered databases require explicit user review before VACUUM.
        var requiresReview: Bool = false
    }

    /// Minimum reclaimable freelist space before offering compaction.
    static let minimumReclaimable: Int64 = 50 << 20
    /// Minimum fraction of the database that must be dead pages (15%).
    static let minimumRatio: Double = 0.15
    /// Extra free-space cushion required before running VACUUM.
    static let freeSpaceCushion: Int64 = 64 << 20

    static let magic = Array("SQLite format 3\0".utf8)

    /// Known developer and agent SQLite databases that frequently accumulate
    /// large freelists after session cleanup or message pruning.
    static func knownDatabases(home: String = NSHomeDirectory()) -> [Candidate] {
        [
            Candidate(name: "Compact Codex history database", path: "\(home)/.codex/thread_history_1.sqlite",
                      owners: ["com.openai.codex", "Codex"]),
            Candidate(name: "Compact OpenCode database", path: "\(home)/.local/share/opencode/opencode.db",
                      owners: ["ai.opencode.desktop", "opencode"]),
            Candidate(name: "Compact T3 Code database", path: "\(home)/.t3/userdata/statev2.sqlite",
                      owners: ["com.t3code.app", "t3code", "T3 Code"]),
            Candidate(name: "Compact Cursor state database", path: "\(home)/Library/Application Support/Cursor/User/globalStorage/state.vscdb",
                      owners: ["com.todesktop.230313mzl4w4u92"]),
            Candidate(name: "Compact VS Code state database", path: "\(home)/Library/Application Support/Code/User/globalStorage/state.vscdb",
                      owners: ["com.microsoft.VSCode"]),
            Candidate(name: "Compact VS Code Insiders state database", path: "\(home)/Library/Application Support/Code - Insiders/User/globalStorage/state.vscdb",
                      owners: ["com.microsoft.VSCodeInsiders"]),
        ]
    }

    /// Parses the 100-byte SQLite header without opening a SQLite connection.
    /// Returns nil for non-SQLite, encrypted (SQLCipher), or unreadable files.
    static func readHeader(at path: String) -> Header? {
        var st = stat()
        guard lstat(path, &st) == 0, st.st_mode & S_IFMT == S_IFREG, st.st_size >= 100 else { return nil }
        let fd = open(path, O_RDONLY | O_CLOEXEC)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var bytes = [UInt8](repeating: 0, count: 100)
        guard pread(fd, &bytes, 100, 0) == 100 else { return nil }
        guard Array(bytes[0..<16]) == magic else { return nil }

        let rawPageSize = (UInt32(bytes[16]) << 8) | UInt32(bytes[17])
        let pageSize: Int64 = rawPageSize == 1 ? 65_536 : Int64(rawPageSize)
        guard pageSize >= 512, (pageSize & (pageSize - 1)) == 0 else { return nil }

        func uint32(_ offset: Int) -> Int64 {
            Int64((UInt32(bytes[offset]) << 24)
                  | (UInt32(bytes[offset + 1]) << 16)
                  | (UInt32(bytes[offset + 2]) << 8)
                  | UInt32(bytes[offset + 3]))
        }
        let pageCount = uint32(28)
        let freelistCount = uint32(36)
        // Guard against corrupt or obfuscated headers claiming more free pages than exist.
        let filePages = Int64(st.st_size) / pageSize
        let totalPages = pageCount > 0 ? pageCount : filePages
        guard freelistCount >= 0, freelistCount <= max(totalPages, filePages) else { return nil }
        return Header(pageSize: pageSize, pageCount: totalPages, freelistCount: freelistCount)
    }

    /// Extensions considered when discovering large SQLite databases across
    /// the disk index for VACUUM opportunities.
    static let databaseExtensions: Set<String> = ["sqlite", "sqlite3", "db", "vscdb"]

    /// Subpaths under home whose SQLite databases are managed by macOS or
    /// Ballast itself and must never be compacted directly.
    private static let excludedPrefixes: [String] = [
        "Library/Mail/", "Library/Messages/", "Library/Metadata/", "Library/Biome/",
        "Library/Keychains/", "Library/Safari/", "Library/Photos/", "Library/Calendars/",
        "Library/Accounts/", "Library/Daemon Containers/", "Library/Application Support/Ballast/",
        "Library/Application Support/CloudDocs/", "Library/Application Support/FileProvider/",
        "Library/Application Support/MobileSync/", "Library/Group Containers/group.com.apple.",
        "Library/Containers/com.apple.",
    ]

    /// Infers probable owning app keys from a database's path so Ballast asks
    /// to quit the app before compacting.
    static func inferredOwners(for path: String, home: String = NSHomeDirectory()) -> [String] {
        if let known = Knowledge.lookup(path: path, home: home) {
            let keys = known.ownerKeys(path: path)
            if !keys.isEmpty { return keys }
        }
        guard path.hasPrefix(home + "/") else { return [] }
        let parts = path.dropFirst(home.count + 1).split(separator: "/").map(String.init)
        if parts.count >= 3, parts[0] == "Library",
           ["Application Support", "Containers", "Group Containers"].contains(parts[1]) {
            return [parts[2]]
        }
        if let first = parts.first, first.hasPrefix("."), first.count > 2 {
            return [String(first.dropFirst())]
        }
        return []
    }

    /// Whether a discovered database file path is eligible for automatic
    /// freelist inspection (excludes macOS system databases and library bundles).
    static func isEligibleDiscoveredDatabase(_ path: String, home: String = NSHomeDirectory()) -> Bool {
        guard path.hasPrefix(home + "/") else { return false }
        let ext = (path as NSString).pathExtension.lowercased()
        guard databaseExtensions.contains(ext) else { return false }
        guard !SafetyCheck.isPartOfLibraryBundle(path) else { return false }
        let rel = String(path.dropFirst(home.count + 1))
        if excludedPrefixes.contains(where: { rel.hasPrefix($0) }) { return false }
        // Never touch databases inside version-control internals or Trash.
        if rel.hasPrefix(".Trash/") || rel.contains("/.git/") { return false }
        return true
    }

    /// Scan known databases (plus any large indexed SQLite files outside
    /// protected macOS areas) for reclaimable freelist space.
    static func results(
        db: IndexDB? = nil,
        home: String = NSHomeDirectory(),
        candidates: [Candidate]? = nil,
        minimumBytes: Int64 = minimumReclaimable,
        minimumRatio: Double = minimumRatio
    ) -> [ScanResult] {
        var list = candidates ?? knownDatabases(home: home)
        var seen = Set(list.map(\.path))

        // Discover any additional large SQLite files in the disk index.
        if candidates == nil, let db, IndexReader.hasLargeFiles(db), let rows = try? db.largeFiles() {
            var dirPaths: [Int64: String] = [:]
            func dirPath(_ id: Int64) -> String? {
                if let cached = dirPaths[id] { return cached }
                guard let full = try? db.path(of: id) else { return nil }
                let display = Paths.display(full)
                dirPaths[id] = display
                return display
            }
            for row in rows where row.file.bytes >= minimumBytes {
                let ext = (row.file.name as NSString).pathExtension.lowercased()
                guard databaseExtensions.contains(ext), let folder = dirPath(row.dir) else { continue }
                let fullPath = folder + "/" + row.file.name
                guard !seen.contains(fullPath), isEligibleDiscoveredDatabase(fullPath, home: home) else { continue }
                seen.insert(fullPath)
                let parentName = (folder as NSString).lastPathComponent
                list.append(Candidate(
                    name: "Compact \(row.file.name) (\(parentName))",
                    path: fullPath,
                    owners: inferredOwners(for: fullPath, home: home),
                    requiresReview: true
                ))
            }
        }

        return list.compactMap { candidate in
            guard let header = readHeader(at: candidate.path) else { return nil }
            var st = stat()
            guard lstat(candidate.path, &st) == 0 else { return nil }
            let fileBytes = Int64(st.st_blocks) * 512
            let reclaimable = min(header.reclaimableBytes, fileBytes)
            guard reclaimable >= minimumBytes, fileBytes > 0,
                  Double(reclaimable) / Double(fileBytes) >= minimumRatio else { return nil }
            return ScanResult(
                target: Target(name: candidate.name, path: candidate.path,
                               category: candidate.requiresReview ? .developer : .caches,
                               action: .vacuum(owners: candidate.owners, requiresReview: candidate.requiresReview),
                               isDirectory: false),
                bytes: reclaimable,
                newest: Int64(st.st_mtimespec.tv_sec)
            )
        }
    }

    /// Total allocated size of a database and its WAL/SHM sidecars.
    static func allocatedBytes(at path: String) -> Int64 {
        ["", "-wal", "-shm"].reduce(0) { sum, suffix in
            var st = stat()
            guard lstat(path + suffix, &st) == 0 else { return sum }
            return sum + Int64(st.st_blocks) * 512
        }
    }

    /// Compacts a SQLite database in place using `VACUUM` after checkpointing
    /// any WAL. Returns the bytes reclaimed on disk.
    static func vacuum(at path: String) throws -> Int64 {
        guard readHeader(at: path) != nil else {
            throw Cleaner.Failure(message: "This file isn't a standard unencrypted SQLite database.")
        }
        let before = allocatedBytes(at: path)
        // Per SQLite VACUUM docs, VACUUM can require up to 2x the original
        // database size in temporary free space on disk.
        let needed = before * 2 + freeSpaceCushion
        if let avail = try? URL(fileURLWithPath: path).resourceValues(forKeys: [.volumeAvailableCapacityKey]).volumeAvailableCapacity,
           Int64(avail) < needed {
            throw Cleaner.Failure(message: "Not enough free disk space to compact this database safely (needs about \(needed.bytes) free temporarily).")
        }

        var handle: OpaquePointer?
        guard sqlite3_open_v2(path, &handle, SQLITE_OPEN_READWRITE, nil) == SQLITE_OK else {
            let msg = handle.map { String(cString: sqlite3_errmsg($0)) } ?? "Couldn't open database."
            if let handle { sqlite3_close(handle) }
            throw Cleaner.Failure(message: "Couldn't open database: \(msg)")
        }
        defer { sqlite3_close_v2(handle) }
        sqlite3_busy_timeout(handle, 5_000)

        var errMsg: UnsafeMutablePointer<CChar>?
        if sqlite3_exec(handle, "PRAGMA wal_checkpoint(TRUNCATE);", nil, nil, &errMsg) != SQLITE_OK {
            if let errMsg { sqlite3_free(errMsg) }
        }
        errMsg = nil
        guard sqlite3_exec(handle, "VACUUM;", nil, nil, &errMsg) == SQLITE_OK else {
            let msg = errMsg.map { String(cString: $0) } ?? String(cString: sqlite3_errmsg(handle))
            if let errMsg { sqlite3_free(errMsg) }
            throw Cleaner.Failure(message: "Couldn't compact database: \(msg)")
        }
        let after = allocatedBytes(at: path)
        return max(before - after, 0)
    }
}
