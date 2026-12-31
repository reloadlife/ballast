import Foundation
import Testing
@testable import Ballast

/// The Rust engine reads the knowledge base from a file made from the Swift
/// tables. After changing a Knowledge*.swift file, write it again with
/// `BALLAST_WRITE_KNOWLEDGE=1 swift test --filter KnowledgeTableTests`.
@Suite struct KnowledgeTableTests {
    /// Its keys are the ones `Raw` in rust/…/knowledge/mod.rs reads. What's
    /// false or empty is left out.
    private struct Entry: Codable, Equatable {
        let id, name, path: String
        var owners: [String]?
        let kind, verdict: String
        var inside, action, command: String?
        let regenerates: String
        var guidance: String?
        var fullDiskAccess, neverTouch, olderVersionsSafe, insideLibrary: Bool?

        init(_ entry: KnowledgeEntry) throws {
            id = entry.id
            name = entry.name
            // Different for every account.
            path = entry.id == "cursor.sandbox-cache" ? "$TMPDIR/" + TemporarySuggestions.cursorSandboxCacheName : entry.pathPattern
            owners = entry.owners.isEmpty ? nil : entry.owners
            kind = entry.kind.rawValue
            verdict = entry.verdict.engineName
            inside = entry.insideVerdict?.engineName
            regenerates = entry.regenerates
            guidance = entry.guidance
            fullDiskAccess = entry.needsFullDiskAccess ? true : nil
            neverTouch = entry.neverTouch ? true : nil
            olderVersionsSafe = entry.olderVersionsSafe ? true : nil
            insideLibrary = entry.allowInsideLibraryBundle ? true : nil
            switch entry.action {
            case nil: break
            case .remove: action = "remove"
            case .contents: action = "contents"
            case .emptyTrash: action = "emptyTrash"
            case .command(let line): (action, command) = ("command", line)
            case .vacuum, .uninstall:
                throw RustEngine.Failed(message: "\(entry.id): macos.json has no way to say \(String(describing: entry.action))")
            }
        }
    }

    private static let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appending(path: "../../rust/crates/ballast-core/src/knowledge/macos.json").standardizedFileURL

    @Test func theRustTableIsTheSwiftOne() throws {
        let entries = try Knowledge.entries.map(Entry.init)
        if ProcessInfo.processInfo.environment["BALLAST_WRITE_KNOWLEDGE"] != nil {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
            let lines = try entries.map { String(decoding: try encoder.encode($0), as: UTF8.self) }
            try Data("[\n\(lines.joined(separator: ",\n"))\n]\n".utf8).write(to: Self.file)
        }
        let saved = try JSONDecoder().decode([Entry].self, from: Data(contentsOf: Self.file))
        // Order counts: of two patterns that fit equally well, the first wins.
        #expect(saved.map(\.id) == entries.map(\.id))
        for (swift, rust) in zip(entries, saved) where swift != rust {
            Issue.record("\(swift.id) differs from macos.json: \(swift) and \(rust)")
        }
    }
}
