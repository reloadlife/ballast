import Darwin
import Foundation

/// Per-user temporary storage lives outside home. Offer individual known
/// developer leftovers for review, never the shared temporary roots.
enum TemporarySuggestions {
    static var userRoot: String {
        Paths.canonical(FileManager.default.temporaryDirectory.deletingLastPathComponent().path)
    }

    /// The shared /tmp. Scripts, CLIs and agents unpack, build and deploy here.
    static let sharedRoot = "/private/tmp"

    /// Anything this big in a temporary folder is worth a look, known or not.
    static let largeItem: Int64 = 500 << 20

    static func label(name: String, area: String) -> String? {
        switch area {
        case "T":
            if name.hasPrefix("go-build"), !name.dropFirst(8).isEmpty,
               name.dropFirst(8).allSatisfy(\.isNumber) { return "Go temporary build" }
            if name.hasPrefix("bunx-") { return "Bun temporary package" }
            if name == "node-compile-cache" { return "Node compilation cache" }
            if name.contains("-deploy-") { return "Temporary deployment working copy" }
            if name.hasPrefix("instruments"), name.hasSuffix(".ktrace") { return "Instruments recording" }
            if name.hasPrefix("XcodeDistPipeline.") { return "Xcode export staging" }
            if name.contains(".ShipIt.") { return "App update staging" }
            if name.hasPrefix("."), name.hasSuffix(".node-gyp") { return "node-gyp download" }
        case "C":
            if name == "clang" || name == "org.llvm.clang" { return "Clang compilation cache" }
        case "X":
            if name.hasSuffix(".code_sign_clone") { return "App runtime clones (managed by the app)" }
        default: break
        }
        return nil
    }

    static func results(_ db: IndexDB, root: String = userRoot, shared: String = sharedRoot, large: Int64 = largeItem) -> [ScanResult] {
        func children(_ display: String) -> [DirRow] {
            let path = Paths.onVolume(display)
            guard let parent = try? db.locate(path).last, parent.path == path else { return [] }
            return (try? db.children(of: parent.row.id)) ?? []
        }
        func result(_ name: String, _ path: String, _ row: DirRow) -> ScanResult {
            ScanResult(target: Target(name: name, path: path, category: .developer, action: .remove),
                       bytes: row.total, newest: row.newest)
        }

        var found: [ScanResult] = []
        if root.hasPrefix("/private/var/folders/") {
            for area in ["T", "C", "X"] {
                for row in children(root + "/" + area) where row.total >= 10 << 20 && row.err == 0 {
                    let path = root + "/" + area + "/" + row.name
                    if let label = label(name: row.name, area: area) {
                        found.append(result("\(label): \(row.name)", path, row))
                    } else if area == "T", row.total >= large, isOwnedByUser(path) {
                        found.append(result("Large temporary item: \(row.name)", path, row))
                    }
                }
            }
        }
        // Only folders you created: /tmp is shared with every account and
        // system service, and the root itself is never offered.
        for row in children(shared) where row.err == 0 {
            let path = shared + "/" + row.name
            // Claude Code keeps one folder per session (scratchpad, task
            // output) under claude-<uid>/<project>/<session>. Offer each
            // session, so a running one isn't swept up with finished ones.
            if row.name == claudeFolder {
                guard isOwnedByUser(path) else { continue }
                for project in children(path) where project.err == 0 {
                    let label = project.name.split(separator: "-").last.map(String.init) ?? project.name
                    for session in children(path + "/" + project.name) where session.total >= claudeSession && session.err == 0 {
                        found.append(result("Claude Code session files (\(label)): \(session.name)",
                                            path + "/" + project.name + "/" + session.name, session))
                    }
                }
                continue
            }
            if row.total >= large, isOwnedByUser(path) { found.append(result("Temporary folder: \(row.name)", path, row)) }
        }
        return found
    }

    /// Claude Code's per-user folder in /tmp.
    static var claudeFolder: String { "claude-\(getuid())" }

    /// A Claude Code session folder this big is worth a look.
    static let claudeSession: Int64 = 100 << 20

    /// Whether a path is inside one Claude Code session's folder.
    static func isClaudeSession(_ path: String, shared: String = sharedRoot) -> Bool {
        let prefix = shared + "/" + claudeFolder + "/"
        return path.hasPrefix(prefix) && path.dropFirst(prefix.count).split(separator: "/").count >= 2
    }

    static func isOwnedByUser(_ path: String) -> Bool {
        var info = stat()
        return lstat(path, &info) == 0 && info.st_uid == getuid()
    }
}
