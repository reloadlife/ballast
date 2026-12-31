import Foundation
import SQLite3

private let SQLITE_TRANSIENT = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

struct DirRow: Identifiable, Hashable, Sendable, Decodable {
    let id: Int64
    let parent: Int64?
    let name: String
    let own: Int64
    let ownFiles: Int64
    let total: Int64
    let files: Int64
    let err: Int32
    /// Unix seconds of the newest modification anywhere inside.
    let newest: Int64
}

/// A row plus the absolute on-volume path it was reached by.
struct Located {
    let row: DirRow
    let path: String
}

struct IndexError: LocalizedError {
    let message: String
    let code: Int32
    let extendedCode: Int32

    init(message: String, code: Int32 = 0, extendedCode: Int32 = 0) {
        self.message = message
        self.code = code
        self.extendedCode = extendedCode
    }

    init(handle: OpaquePointer?, fallback: String = "database error") {
        let primary = handle.map { sqlite3_errcode($0) } ?? 0
        let extended = handle.map { sqlite3_extended_errcode($0) } ?? primary
        let text = handle.flatMap { sqlite3_errmsg($0) }.map { String(cString: $0) } ?? fallback
        self.init(message: text, code: primary, extendedCode: extended)
    }

    var isIOError: Bool { code == SQLITE_IOERR || (extendedCode & 0xFF) == SQLITE_IOERR }
    var isCorruption: Bool { code == SQLITE_CORRUPT || code == SQLITE_NOTADB }

    var errorDescription: String? {
        if extendedCode != 0 && extendedCode != code {
            return "Index: \(message) (code \(extendedCode))"
        }
        return "Index: \(message)"
    }
}

/// The on-disk folder index. One row per directory, with totals that already
/// include every descendant, so any folder's size is a single lookup, plus
/// one row per large file (see `LargeFiles.threshold`).
final class IndexDB {
    enum Mode {
        /// Read-only: never takes a write lock, and closing it never
        /// checkpoints the write-ahead log.
        case read
        /// An index opened to update it: brings older layouts up to date.
        case write
        /// Fresh file for a full scan: no journal, indexes added at the end.
        case build
        /// Any other database kept beside the index (growth.sqlite): WAL,
        /// with whatever tables its owner creates and none of the index's.
        case store
    }

    /// The write-ahead log is cut back to this after a checkpoint, so one
    /// big update doesn't leave a file that size behind for good.
    static let walSizeLimit = 16 << 20

    private var handle: OpaquePointer?
    private var statements: [String: OpaquePointer] = [:]

    enum Value {
        case int(Int64)
        case text(String)
        case null
    }

    init(path: String, mode: Mode) throws {
        let flags = mode == .read ? SQLITE_OPEN_READONLY : (SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE)
        guard sqlite3_open_v2(path, &handle, flags, nil) == SQLITE_OK else {
            let error = IndexError(handle: handle, fallback: "couldn't open index")
            sqlite3_close(handle)
            handle = nil
            throw error
        }
        sqlite3_busy_timeout(handle, 10_000)
        switch mode {
        case .build:
            // The sorter behind CREATE INDEX would otherwise spill to temp files.
            try exec("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=MEMORY;")
            try exec("""
                CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE dirs(
                    id INTEGER PRIMARY KEY, parent INTEGER, name TEXT NOT NULL,
                    own INTEGER NOT NULL, own_files INTEGER NOT NULL,
                    total INTEGER NOT NULL, files INTEGER NOT NULL, err INTEGER NOT NULL,
                    newest INTEGER NOT NULL);
                """ + Self.filesTable)
        case .write:
            // Keep temp B-trees (recursive CTEs, sorts) in memory so cleaning
            // $TMPDIR or transient temp-file errors never trigger SQLITE_IOERR.
            try exec("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY; PRAGMA journal_size_limit=\(Self.walSizeLimit);")
            // Indexes from before large files were recorded get the table,
            // empty; see `ScanEngine.compatibleSchemas`.
            try exec(Self.filesTable.replacingOccurrences(of: "CREATE TABLE", with: "CREATE TABLE IF NOT EXISTS")
                     + Self.filesIndexes.replacingOccurrences(of: "CREATE INDEX", with: "CREATE INDEX IF NOT EXISTS"))
            // Indexes built before name lookups were indexed get it here, once.
            if try tableExists("dirs") { try exec(Self.nameIndex.replacingOccurrences(of: "CREATE INDEX", with: "CREATE INDEX IF NOT EXISTS")) }
        case .store:
            try exec("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY; PRAGMA journal_size_limit=\(Self.walSizeLimit);")
        case .read:
            // Belt and braces on top of the read-only open; keep sorts in memory.
            try exec("PRAGMA query_only=1; PRAGMA temp_store=MEMORY;")
        }
    }

    deinit {
        close()
    }

    /// Finalizes every statement and closes the connection; later calls
    /// fail. A full scan closes its file before syncing and publishing it.
    func close() {
        for statement in statements.values { sqlite3_finalize(statement) }
        statements = [:]
        if let handle { sqlite3_close_v2(handle) }
        handle = nil
    }

    func tableExists(_ name: String) throws -> Bool {
        try !query("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?", [.text(name)]) { _ in true }.isEmpty
    }

    /// Large files, by the folder they're directly in. Everything below the
    /// threshold is only in its folder's size.
    private static let filesTable = """
        CREATE TABLE files(
            id INTEGER PRIMARY KEY, dir INTEGER NOT NULL, name TEXT NOT NULL,
            bytes INTEGER NOT NULL, size INTEGER NOT NULL, modified INTEGER NOT NULL, inode INTEGER NOT NULL);
        """
    private static let filesIndexes = """
        CREATE INDEX files_dir ON files(dir);
        CREATE INDEX files_bytes ON files(bytes);
        """

    /// Lookups by exact folder name (`rows(named:)`: .git, node_modules…).
    private static let nameIndex = "CREATE INDEX dirs_name ON dirs(name);"

    func createIndexes() throws {
        try exec("""
            CREATE INDEX dirs_parent ON dirs(parent, name);
            CREATE INDEX dirs_total ON dirs(total);
            CREATE INDEX dirs_err ON dirs(err) WHERE err != 0;
            """ + Self.nameIndex + Self.filesIndexes)
    }

    // MARK: Primitives

    func exec(_ sql: String) throws {
        var message: UnsafeMutablePointer<CChar>?
        guard sqlite3_exec(handle, sql, nil, nil, &message) == SQLITE_OK else {
            defer { sqlite3_free(message) }
            let primary = handle.map { sqlite3_errcode($0) } ?? 0
            let extended = handle.map { sqlite3_extended_errcode($0) } ?? primary
            throw IndexError(message: message.map { String(cString: $0) } ?? "exec failed", code: primary, extendedCode: extended)
        }
    }

    func transaction<T>(_ body: () throws -> T) throws -> T {
        try exec("BEGIN IMMEDIATE")
        do {
            let result = try body()
            try exec("COMMIT")
            return result
        } catch {
            try? exec("ROLLBACK")
            throw error
        }
    }

    private func statement(_ sql: String, _ values: [Value]) throws -> OpaquePointer {
        let statement: OpaquePointer
        if let cached = statements[sql] {
            sqlite3_reset(cached)
            sqlite3_clear_bindings(cached)
            statement = cached
        } else {
            var prepared: OpaquePointer?
            guard sqlite3_prepare_v2(handle, sql, -1, &prepared, nil) == SQLITE_OK, let prepared else {
                throw IndexError(handle: handle, fallback: "prepare failed")
            }
            statements[sql] = prepared
            statement = prepared
        }
        for (i, value) in values.enumerated() {
            let index = Int32(i + 1)
            switch value {
            case .int(let n): sqlite3_bind_int64(statement, index, n)
            case .text(let s): sqlite3_bind_text(statement, index, s, -1, SQLITE_TRANSIENT)
            case .null: sqlite3_bind_null(statement, index)
            }
        }
        return statement
    }

    func run(_ sql: String, _ values: [Value] = []) throws {
        let s = try statement(sql, values)
        defer { sqlite3_reset(s) }
        let rc = sqlite3_step(s)
        guard rc == SQLITE_DONE || rc == SQLITE_ROW else {
            throw IndexError(handle: handle, fallback: "step failed")
        }
    }

    func query<T>(_ sql: String, _ values: [Value] = [], _ map: (OpaquePointer) -> T) throws -> [T] {
        let s = try statement(sql, values)
        defer { sqlite3_reset(s) }
        var rows: [T] = []
        while true {
            switch sqlite3_step(s) {
            case SQLITE_ROW: rows.append(map(s))
            case SQLITE_DONE: return rows
            default: throw IndexError(handle: handle, fallback: "query failed")
            }
        }
    }

    // MARK: Rows

    private static let columns = "id, parent, name, own, own_files, total, files, err, newest"

    private static func row(_ s: OpaquePointer) -> DirRow {
        DirRow(
            id: sqlite3_column_int64(s, 0),
            parent: sqlite3_column_type(s, 1) == SQLITE_NULL ? nil : sqlite3_column_int64(s, 1),
            name: String(cString: sqlite3_column_text(s, 2)),
            own: sqlite3_column_int64(s, 3),
            ownFiles: sqlite3_column_int64(s, 4),
            total: sqlite3_column_int64(s, 5),
            files: sqlite3_column_int64(s, 6),
            err: Int32(sqlite3_column_int64(s, 7)),
            newest: sqlite3_column_int64(s, 8)
        )
    }

    /// Writes a folder and its large files. `fresh` skips clearing the
    /// folder's old file rows: a full scan's new index has none, and no
    /// index on them yet to find them by.
    func upsert(id: Int64, parent: Int64?, name: String, node: WalkNode, fresh: Bool = false) throws {
        try run(
            "INSERT OR REPLACE INTO dirs(\(Self.columns)) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            [.int(id), parent.map(Value.int) ?? .null, .text(name), .int(node.own),
             .int(node.ownFiles), .int(node.total), .int(node.files), .int(Int64(node.err)), .int(node.newest)]
        )
        if fresh {
            try insertFiles(node.large, in: id)
        } else {
            try replaceFiles(in: id, with: node.large)
        }
    }

    func row(_ id: Int64) throws -> DirRow? {
        try query("SELECT \(Self.columns) FROM dirs WHERE id = ?", [.int(id)], Self.row).first
    }

    func root() throws -> DirRow? {
        try query("SELECT \(Self.columns) FROM dirs WHERE parent IS NULL LIMIT 1", [], Self.row).first
    }

    func child(of parent: Int64, named name: String) throws -> DirRow? {
        try query("SELECT \(Self.columns) FROM dirs WHERE parent = ? AND name = ?", [.int(parent), .text(name)], Self.row).first
    }

    func children(of id: Int64) throws -> [DirRow] {
        try query("SELECT \(Self.columns) FROM dirs WHERE parent = ? ORDER BY total DESC", [.int(id)], Self.row)
    }

    /// Every directory at least `bytes` big. Totals only grow toward the root,
    /// so the result always contains each row's full ancestor chain.
    func rows(atLeast bytes: Int64) throws -> [DirRow] {
        try query("SELECT \(Self.columns) FROM dirs WHERE total >= ?", [.int(bytes)], Self.row)
    }

    /// Every folder with one of these exact names.
    func rows(named names: [String]) throws -> [DirRow] {
        guard !names.isEmpty else { return [] }
        let placeholders = Array(repeating: "?", count: names.count).joined(separator: ", ")
        return try query("SELECT \(Self.columns) FROM dirs WHERE name IN (\(placeholders))",
                         names.sorted().map(Value.text), Self.row)
    }

    /// Folders whose name contains `text`, biggest first. `+total` keeps
    /// SQLite off the size index: walking it in size order is fast when
    /// matches are common but reads the whole table in random order when
    /// they're rare (250 ms on 470k rows), where a plain scan and sort
    /// stays near 40 ms either way. A name index can't help a `%…%` match.
    func search(_ text: String, limit: Int) throws -> [DirRow] {
        guard let pattern = SearchQuery.pattern(for: text) else { return [] }
        return try query(
            "SELECT \(Self.columns) FROM dirs WHERE parent IS NOT NULL AND name LIKE ? ESCAPE '\\' ORDER BY +total DESC LIMIT ?",
            [.text(pattern), .int(Int64(limit))], Self.row)
    }

    func unreadable() throws -> [DirRow] {
        try query("SELECT \(Self.columns) FROM dirs WHERE err != 0", [], Self.row)
    }

    func maxID() throws -> Int64 {
        try query("SELECT COALESCE(MAX(id), 0) FROM dirs") { sqlite3_column_int64($0, 0) }.first ?? 0
    }

    func setSizes(_ id: Int64, own: Int64, ownFiles: Int64, total: Int64, files: Int64, newest: Int64) throws {
        try run(
            "UPDATE dirs SET own = ?, own_files = ?, total = ?, files = ?, newest = ?, err = 0 WHERE id = ?",
            [.int(own), .int(ownFiles), .int(total), .int(files), .int(newest), .int(id)]
        )
    }

    func setName(_ id: Int64, _ name: String) throws {
        try run("UPDATE dirs SET name = ? WHERE id = ?", [.text(name), .int(id)])
    }

    func setError(_ id: Int64, _ err: Int32) throws {
        try run("UPDATE dirs SET err = ? WHERE id = ?", [.int(Int64(err)), .int(id)])
    }

    func deleteDescendants(of id: Int64) throws {
        // The files first: they're found through the folders.
        for table in ["files WHERE dir", "dirs WHERE id"] {
            try run("""
                WITH RECURSIVE sub(id) AS (
                    SELECT id FROM dirs WHERE parent = ?
                    UNION ALL SELECT d.id FROM dirs d JOIN sub ON d.parent = sub.id)
                DELETE FROM \(table) IN (SELECT id FROM sub)
                """, [.int(id)])
        }
    }

    func deleteSubtree(_ id: Int64) throws {
        try deleteDescendants(of: id)
        try run("DELETE FROM files WHERE dir = ?", [.int(id)])
        try run("DELETE FROM dirs WHERE id = ?", [.int(id)])
    }

    // MARK: Large files

    private func insertFiles(_ files: [WalkFile], in dir: Int64) throws {
        for file in files {
            try run("INSERT INTO files(dir, name, bytes, size, modified, inode) VALUES (?, ?, ?, ?, ?, ?)",
                    [.int(dir), .text(file.name), .int(file.bytes), .int(file.size), .int(file.modified),
                     .int(Int64(bitPattern: file.inode))])
        }
    }

    /// Replaces the large files listed directly in `dir`.
    func replaceFiles(in dir: Int64, with files: [WalkFile]) throws {
        try run("DELETE FROM files WHERE dir = ?", [.int(dir)])
        try insertFiles(files, in: dir)
    }

    private static let fileColumns = "id, dir, name, bytes, size, modified, inode"

    private static func file(_ s: OpaquePointer) -> (id: Int64, dir: Int64, file: WalkFile) {
        (sqlite3_column_int64(s, 0), sqlite3_column_int64(s, 1),
         WalkFile(name: String(cString: sqlite3_column_text(s, 2)), bytes: sqlite3_column_int64(s, 3),
                  size: sqlite3_column_int64(s, 4), modified: sqlite3_column_int64(s, 5),
                  inode: UInt64(bitPattern: sqlite3_column_int64(s, 6))))
    }

    /// Large files, largest first. Throws on an index without the table.
    func largeFiles(limit: Int = .max) throws -> [(id: Int64, dir: Int64, file: WalkFile)] {
        try query("SELECT \(Self.fileColumns) FROM files ORDER BY bytes DESC LIMIT ?", [.int(Int64(limit))], Self.file)
    }

    /// The large files directly in one folder.
    func largeFiles(in dir: Int64) throws -> [(id: Int64, dir: Int64, file: WalkFile)] {
        try query("SELECT \(Self.fileColumns) FROM files WHERE dir = ? ORDER BY bytes DESC", [.int(dir)], Self.file)
    }

    /// Adds a size change to `start` and every folder above it, and raises
    /// their newest-modification time to at least `newest`.
    /// One statement for the whole chain rather than two per ancestor.
    func propagate(from start: Int64?, bytes: Int64, files: Int64, newest: Int64) throws {
        guard let start else { return }
        try run("""
            WITH RECURSIVE up(id) AS (
                SELECT ? UNION ALL SELECT d.parent FROM dirs d JOIN up ON d.id = up.id WHERE d.parent IS NOT NULL)
            UPDATE dirs SET total = total + ?, files = files + ?, newest = MAX(newest, ?)
            WHERE id IN (SELECT id FROM up)
            """, [.int(start), .int(bytes), .int(files), .int(newest)])
    }

    /// Root-first list of rows from the root down to `id`.
    func chain(to id: Int64) throws -> [DirRow] {
        var chain: [DirRow] = []
        var current: Int64? = id
        while let id = current, let row = try row(id) {
            chain.append(row)
            current = row.parent
        }
        return chain.reversed()
    }

    /// Follows `path` down from the root as far as the index knows it.
    /// The last element is the deepest indexed folder on that path.
    func locate(_ path: String) throws -> [Located] {
        guard let root = try root() else { return [] }
        var result = [Located(row: root, path: root.name)]
        guard path.hasPrefix(root.name) else { return result }
        for component in path.dropFirst(root.name.count).split(separator: "/") {
            let last = result[result.count - 1]
            guard let child = try child(of: last.row.id, named: String(component)) else { break }
            result.append(Located(row: child, path: last.path + "/" + component))
        }
        return result
    }

    func path(of id: Int64) throws -> String {
        try chain(to: id).map(\.name).joined(separator: "/")
    }

    // MARK: Meta

    func meta(_ key: String) throws -> String? {
        try query("SELECT value FROM meta WHERE key = ?", [.text(key)]) { String(cString: sqlite3_column_text($0, 0)) }.first
    }

    func setMeta(_ key: String, _ value: String) throws {
        try run("INSERT OR REPLACE INTO meta(key, value) VALUES (?, ?)", [.text(key), .text(value)])
    }
}

/// Turns what someone typed into a `LIKE` pattern: a case-insensitive
/// "contains" match where `%` and `_` in folder names are literal.
enum SearchQuery {
    static let escape: Character = "\\"

    /// nil for an empty or all-whitespace query.
    static func pattern(for text: String) -> String? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        var escaped = ""
        for character in trimmed {
            if character == escape || character == "%" || character == "_" { escaped.append(escape) }
            escaped.append(character)
        }
        return "%" + escaped + "%"
    }
}
