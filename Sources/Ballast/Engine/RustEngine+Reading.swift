import CBallast
import Foundation

extension RustEngine {
    /// An index read by the Rust engine, on a connection of its own. Answers
    /// come one at a time.
    final class Reader: @unchecked Sendable {
        private let handle: OpaquePointer

        init(index: String, isStartup: Bool) throws {
            var handle: OpaquePointer?
            try call { ballast_reader_open(index, isStartup, &handle, $0) }
            guard let handle else { throw Failed(message: "The Rust engine didn't open the index.") }
            self.handle = handle
        }

        deinit { ballast_reader_close(handle) }

        /// See `Question` in rust/crates/ballast-ffi/src/read.rs.
        private struct Question: Encodable {
            let ask: String
            var key, path, text: String?
            var id, floor: Int64?
            var limit, staleMonths: Int?
            var permissionsOnly, liveTools: Bool?
            var facts: Rules.Facts?
        }

        private func ask<Answer: Decodable>(_ question: Question) throws -> Answer {
            let question = try json(question)
            return try RustEngine.ask { ballast_reader_ask(handle, question, $0, $1) }
        }

        // MARK: Questions

        func meta(_ key: String) throws -> String? {
            struct Answer: Decodable { let value: String? }
            return try (ask(Question(ask: "meta", key: key)) as Answer).value
        }

        func overview() throws -> Overview? {
            struct Answer: Decodable {
                let root: DirRow
                let top: [DirRow]
                let home: DirRow?
                let homeChildren: [DirRow]
                let lockedByPermissions, lockedByPrivacy: Int
                let scannedAt: Double?
            }
            return try (ask(Question(ask: "overview")) as Answer?).map {
                Overview(root: $0.root, top: $0.top, home: $0.home, homeChildren: $0.homeChildren,
                         lockedByPermissions: $0.lockedByPermissions, lockedByPrivacy: $0.lockedByPrivacy,
                         scannedAt: $0.scannedAt.map(Date.init(timeIntervalSince1970:)))
            }
        }

        struct FileRow: Decodable { let id, dir: Int64; let file: WalkFile }
        struct FolderAnswer: Decodable { let trail, children: [DirRow]; let files: [FileRow]? }

        func folder(_ id: Int64) throws -> FolderAnswer {
            try ask(Question(ask: "folder", id: id))
        }

        struct Location: Decodable { let row: DirRow; let isExact: Bool }

        /// The deepest folder known on an index path.
        func locate(_ path: String) throws -> Location? {
            try ask(Question(ask: "locate", path: path))
        }

        /// Display paths.
        func locked(permissionsOnly: Bool) throws -> [String] {
            try ask(Question(ask: "locked", permissionsOnly: permissionsOnly))
        }

        /// Nil until a full scan has listed them.
        func largeFiles() throws -> [LargeFile]? {
            struct Answer: Decodable { let path: String; let row: FileRow }
            return try (ask(Question(ask: "largeFiles")) as [Answer]?)?.map {
                LargeFile(row: ($0.row.id, $0.row.dir, $0.row.file), path: $0.path)
            }
        }

        struct Folder: Decodable { let path: String; let row: DirRow }

        func search(_ text: String, limit: Int) throws -> [Folder] {
            try ask(Question(ask: "search", text: text, limit: limit))
        }

        func bigFolders(atLeast floor: Int64) throws -> [Folder] {
            try ask(Question(ask: "bigFolders", floor: floor))
        }

        func hotspots(limit: Int, atLeast floor: Int64) throws -> [Folder] {
            try ask(Question(ask: "hotspots", floor: floor, limit: limit))
        }

        func artifacts() throws -> [Artifact] {
            struct Answer: Decodable { let path: String; let kind: ArtifactKind; let bytes, projectNewest: Int64 }
            return try (ask(Question(ask: "artifacts")) as [Answer]).map {
                Artifact(path: $0.path, kind: $0.kind, bytes: $0.bytes, projectNewest: $0.projectNewest)
            }
        }

        /// Everything worth listing. As in Swift, without what's open or
        /// protected: the list's verdicts come later.
        func suggestions(staleMonths: Int, liveTools: Bool) throws -> [ScanResult] {
            let facts = Rules.Facts(apps: AppInventory(running: [], installed: []), protected: [],
                                    temporaryDirectory: TemporarySuggestions.userTemporaryDirectory)
            let found: [FoundJSON] = try ask(
                Question(ask: "suggestions", staleMonths: staleMonths, liveTools: liveTools, facts: facts))
            return try found.map { try $0.result() }
        }
    }

    private struct FoundJSON: Decodable {
        struct Range: Decodable { let atLeast, upTo: Int64? }

        let name, path, category: String
        let action: ActionJSON?
        let isDirectory: Bool
        let terminalCommand: String?
        let bytes, newest, projectNewest: Int64
        let kind: ArtifactKind?
        let measured: Range?
        let excluding: [String]

        func result() throws -> ScanResult {
            guard let category = Category.allCases.first(where: { "\($0)" == category }) else {
                throw Failed(message: "The Rust engine lists \(path) under \(category), which this version doesn't know.")
            }
            let action = try action.map { json in
                guard let action = json.action else { throw Failed(message: "The Rust engine would \(json.type) \(path).") }
                return action
            }
            let target = Target(name: name, path: path, category: category, action: action, isDirectory: isDirectory,
                                terminalCommand: terminalCommand)
            return ScanResult(target: target, bytes: bytes, newest: newest, kind: kind, projectNewest: projectNewest,
                              measured: measured.map { Reclaim(atLeast: $0.atLeast, upTo: $0.upTo) }, excluding: excluding)
        }
    }
}
