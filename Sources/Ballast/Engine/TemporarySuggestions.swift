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

    /// Cursor's agent sandbox redirected build cache folder name.
    static let cursorSandboxCacheName = "cursor-sandbox-cache"

    /// Cursor's bundle identifier on macOS.
    static let cursorBundleID = "com.todesktop.230313mzl4w4u92"

    /// Minimum size before offering Cursor's sandbox cache as a suggestion.
    static let cursorSandboxMinimum: Int64 = 10 << 20

    /// The current user's temporary directory (`FileManager.temporaryDirectory` / `$TMPDIR`), canonicalized.
    static var userTemporaryDirectory: String {
        Paths.canonical(FileManager.default.temporaryDirectory.path)
    }

    /// Canonical path to the current user's `cursor-sandbox-cache` directory.
    static func cursorSandboxCachePath(in temporaryDirectory: String = userTemporaryDirectory) -> String {
        let dir = Paths.canonical(temporaryDirectory)
        return (dir == "/" ? "" : dir) + "/" + cursorSandboxCacheName
    }

    /// Knowledge-base path pattern for the current user's `cursor-sandbox-cache`:
    /// home-relative when `$TMPDIR` lives under `$HOME`, absolute otherwise.
    static var cursorSandboxKnowledgePattern: String {
        let path = cursorSandboxCachePath()
        let home = Paths.canonical(NSHomeDirectory())
        if path.hasPrefix(home + "/") {
            return String(path.dropFirst(home.count + 1))
        }
        return path
    }

    /// Normalizes macOS's `/var`, `/tmp`, `/etc` root aliases to `/private/...`
    /// without following user symlinks, and strips trailing slashes.
    static func normalizeLeadingAlias(_ path: String) -> String {
        var trimmed = path
        while trimmed.count > 1, trimmed.hasSuffix("/") { trimmed.removeLast() }
        for alias in ["/var", "/tmp", "/etc"] where trimmed == alias || trimmed.hasPrefix(alias + "/") {
            return "/private" + trimmed
        }
        return trimmed
    }

    /// Whether `path` is the current user's `cursor-sandbox-cache` directory.
    static func isCursorSandboxCache(_ path: String, temporaryDirectory: String = userTemporaryDirectory) -> Bool {
        normalizeLeadingAlias(path) == cursorSandboxCachePath(in: temporaryDirectory)
    }

    /// Whether `path` is inside the current user's `cursor-sandbox-cache` directory.
    static func isInsideCursorSandboxCache(_ path: String, temporaryDirectory: String = userTemporaryDirectory) -> Bool {
        normalizeLeadingAlias(path).hasPrefix(cursorSandboxCachePath(in: temporaryDirectory) + "/")
    }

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

    static func results(
        _ db: IndexDB,
        root: String = userRoot,
        shared: String = sharedRoot,
        temporaryDirectory: String = userTemporaryDirectory,
        large: Int64 = largeItem,
        cursorMinimum: Int64 = cursorSandboxMinimum
    ) -> [ScanResult] {
        func lookup(_ display: String) -> DirRow? {
            let path = Paths.onVolume(display)
            guard let found = (try? db.locate(path))?.last, found.path == path, found.row.err == 0 else { return nil }
            return found.row
        }
        func children(_ display: String) -> [DirRow] {
            let path = Paths.onVolume(display)
            guard let parent = try? db.locate(path).last, parent.path == path else { return [] }
            return (try? db.children(of: parent.row.id)) ?? []
        }
        func result(_ name: String, _ path: String, _ row: DirRow, category: Category = .developer) -> ScanResult {
            ScanResult(target: Target(name: name, path: path, category: category, action: .remove),
                       bytes: row.total, newest: row.newest)
        }

        var found: [ScanResult] = []
        // Cursor's agent sandbox redirects build caches into $TMPDIR/cursor-sandbox-cache.
        // Look it up directly from the user's temporary directory (never a hardcoded
        // /var/folders/… path) and skip it in the generic temporary-item loops so it
        // is listed once, as this named suggestion.
        let cursorPath = cursorSandboxCachePath(in: temporaryDirectory)
        var claimedCursorPath: String?
        if let row = lookup(cursorPath), row.total >= cursorMinimum, isOwnedDirectory(cursorPath) {
            found.append(result("Cursor sandbox cache", cursorPath, row, category: .caches))
            claimedCursorPath = cursorPath
        }

        if root.hasPrefix("/private/var/folders/") {
            for area in ["T", "C", "X"] {
                for row in children(root + "/" + area) where row.total >= 10 << 20 && row.err == 0 {
                    let path = root + "/" + area + "/" + row.name
                    if path == claimedCursorPath { continue }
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
            if path == claimedCursorPath { continue }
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

    static func isOwnedDirectory(_ path: String) -> Bool {
        var info = stat()
        return lstat(path, &info) == 0 && info.st_uid == getuid() && (info.st_mode & S_IFMT == S_IFDIR)
    }
}
