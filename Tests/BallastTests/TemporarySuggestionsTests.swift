import Foundation
import Testing
@testable import Ballast

@Suite struct TemporarySuggestionsTests {
    @Test func recognizesOnlySpecificTemporaryKinds() {
        #expect(TemporarySuggestions.label(name: "go-build1234", area: "T") != nil)
        #expect(TemporarySuggestions.label(name: "go-build-my-source", area: "T") == nil)
        #expect(TemporarySuggestions.label(name: "bunx-501-next@latest", area: "T") != nil)
        #expect(TemporarySuggestions.label(name: "pixevel-deploy-example", area: "T") != nil)
        #expect(TemporarySuggestions.label(name: "Documents", area: "T") == nil)
        #expect(TemporarySuggestions.label(name: "instruments54zxBe.ktrace", area: "T") != nil)
        #expect(TemporarySuggestions.label(name: "instruments-notes", area: "T") == nil)
        #expect(TemporarySuggestions.label(name: "XcodeDistPipeline.~~~zp8GFI", area: "T") != nil)
        #expect(TemporarySuggestions.label(name: "com.todesktop.230313mzl4w4u92.ShipIt.LhNON9Du", area: "T") != nil)
        #expect(TemporarySuggestions.label(name: ".107c3d91e4f0d0ac-1.node-gyp", area: "T") != nil)
        #expect(TemporarySuggestions.label(name: "node-gyp", area: "T") == nil)
        #expect(TemporarySuggestions.label(name: "clang", area: "C") != nil)
        #expect(TemporarySuggestions.label(name: "com.apple.service", area: "C") == nil)
        #expect(TemporarySuggestions.label(name: "com.google.Chrome.code_sign_clone", area: "X") != nil)
        #expect(TemporarySuggestions.label(name: "go-build1234", area: "X") == nil)
    }

    @Test func indexedSuggestionsExcludeUnrecognizedAndSmallFolders() throws {
        let root = URL(fileURLWithPath: Paths.canonical(FileManager.default.temporaryDirectory.path)).appendingPathComponent("ballast-temp-index-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        for name in ["go-build123", "go-build456", "personal"] {
            let folder = root.appendingPathComponent("T/" + name)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try Data(count: name == "go-build456" ? 10 : 11 << 20).write(to: folder.appendingPathComponent("data"))
        }
        let db = try IndexDB(path: root.appendingPathComponent("index.sqlite").path, mode: .build)
        try Walker.walk(Paths.onVolume(root.path)) { node in
            try db.upsert(id: node.local + 1, parent: node.parent < 0 ? nil : node.parent + 1, name: node.name, node: node)
        }
        try db.createIndexes()
        let results = TemporarySuggestions.results(db, root: root.path)
        #expect(results.count == 1)
        #expect(results.first?.target.path == root.path + "/T/go-build123")
        #expect(results.first?.target.category == .developer)
    }

    @Test func largeUnrecognizedItemsAndSharedTmpFoldersAreOffered() throws {
        let root = URL(fileURLWithPath: Paths.canonical(FileManager.default.temporaryDirectory.path)).appendingPathComponent("ballast-temp-large-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        for (folder, bytes) in [("user/T/project-copy", 21 << 20), ("user/T/small-copy", 11 << 20), ("user/C/big-cache", 21 << 20),
                                ("tmp/release-build", 21 << 20), ("tmp/scratch", 1 << 20)] {
            let url = root.appendingPathComponent(folder)
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            try Data(count: bytes).write(to: url.appendingPathComponent("data"))
        }
        let db = try IndexDB(path: root.appendingPathComponent("index.sqlite").path, mode: .build)
        try Walker.walk(Paths.onVolume(root.path)) { node in
            try db.upsert(id: node.local + 1, parent: node.parent < 0 ? nil : node.parent + 1, name: node.name, node: node)
        }
        try db.createIndexes()
        // Pretend the user root sits under /private/var/folders, as it does.
        #expect(root.path.hasPrefix("/private/var/folders/"))
        let results = TemporarySuggestions.results(db, root: root.path + "/user", shared: root.path + "/tmp", large: 20 << 20)
        #expect(Set(results.map(\.target.path)) == [root.path + "/user/T/project-copy", root.path + "/tmp/release-build"])
        #expect(results.allSatisfy { $0.target.category == .developer && $0.target.action == .remove })
    }

    @Test func claudeCodeSessionsAreOfferedOneByOne() throws {
        let root = URL(fileURLWithPath: Paths.canonical(FileManager.default.temporaryDirectory.path)).appendingPathComponent("ballast-temp-claude-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        let base = "tmp/" + TemporarySuggestions.claudeFolder + "/-Users-me-projects-app/"
        for (folder, bytes) in [(base + "session-a/scratchpad", 101 << 20), (base + "session-b/tasks", 1 << 20)] {
            let url = root.appendingPathComponent(folder)
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            try Data(count: bytes).write(to: url.appendingPathComponent("data"))
        }
        let db = try IndexDB(path: root.appendingPathComponent("index.sqlite").path, mode: .build)
        try Walker.walk(Paths.onVolume(root.path)) { node in
            try db.upsert(id: node.local + 1, parent: node.parent < 0 ? nil : node.parent + 1, name: node.name, node: node)
        }
        try db.createIndexes()
        let results = TemporarySuggestions.results(db, root: root.path + "/user", shared: root.path + "/tmp", large: 50 << 20)
        #expect(results.map(\.target.path) == [root.path + "/" + base + "session-a"])
        #expect(results.first?.target.name == "Claude Code session files (app): session-a")
        #expect(TemporarySuggestions.isClaudeSession("/private/tmp/\(TemporarySuggestions.claudeFolder)/p/s"))
        #expect(!TemporarySuggestions.isClaudeSession("/private/tmp/\(TemporarySuggestions.claudeFolder)/p"))
    }

    @Test func sharedTmpOnlyOffersYourOwnItems() throws {
        let apps = AppInventory(running: [], installed: [])
        let mine = URL(fileURLWithPath: "/private/tmp/ballast-test-\(UUID())")
        try FileManager.default.createDirectory(at: mine, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: mine) }
        #expect(SafetyCheck.assess("/private/tmp", isDirectory: true, apps: apps, protected: []).level == .blocked)
        #expect(SafetyCheck.assess(mine.path, isDirectory: true, apps: apps, protected: []).level == .caution)
        #expect(SafetyCheck.assess("/private/tmp/ballast-missing-\(UUID())", isDirectory: true, apps: apps, protected: []).level == .blocked)
    }

    @Test func runtimeClonesAndSystemDataAreNotCleanable() {
        let apps = AppInventory(running: [], installed: [])
        for path in ["/var/db/powerlog", "/var/vm", "/private/var/db/powerlog", "/private/var/vm", "/private/var/folders/aa/user/X/com.google.Chrome.code_sign_clone"] {
            #expect(SafetyCheck.assess(path, isDirectory: true, apps: apps, protected: []).level == .blocked)
        }
    }

    @Test func temporaryFilesNeedExplicitReview() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("ballast-temp-review-\(UUID())")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        #expect(SafetyCheck.assess(TemporarySuggestions.userRoot + "/T", isDirectory: true,
                                   apps: AppInventory(running: [], installed: []), protected: []).level == .blocked)
        let item = PlanItem.assess(name: "Temporary files", path: root.path, bytes: 100, action: .remove,
                                  isDirectory: true, apps: AppInventory(running: [], installed: []), protected: [])
        #expect(item.safety.level == .caution)
        #expect(!item.isReady)
        #expect(item.safety.reason.contains("Stop the related"))
    }

    @Test func cursorSandboxCacheIsSuggestedOnceFromTemporaryDirectory() throws {
        let root = URL(fileURLWithPath: Paths.canonical(FileManager.default.temporaryDirectory.path))
            .appendingPathComponent("ballast-cursor-sandbox-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        let tempDir = root.appendingPathComponent("user/T")
        let cache = tempDir.appendingPathComponent("cursor-sandbox-cache/abc123/go-build")
        let sibling = tempDir.appendingPathComponent("other-large-temp")
        try FileManager.default.createDirectory(at: cache, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: sibling, withIntermediateDirectories: true)
        // Make cursor-sandbox-cache larger than `large` too, to verify it is listed only once.
        try Data(count: 25 << 20).write(to: cache.appendingPathComponent("cache.bin"))
        try Data(count: 25 << 20).write(to: sibling.appendingPathComponent("other.bin"))

        let db = try IndexDB(path: root.appendingPathComponent("index.sqlite").path, mode: .build)
        try Walker.walk(Paths.onVolume(root.path)) { node in
            try db.upsert(id: node.local + 1, parent: node.parent < 0 ? nil : node.parent + 1, name: node.name, node: node)
        }
        try db.createIndexes()

        let results = TemporarySuggestions.results(
            db, root: root.path + "/user", shared: root.path + "/tmp",
            temporaryDirectory: tempDir.path, large: 20 << 20, cursorMinimum: 10 << 20
        )
        let cursorMatches = results.filter { $0.target.path == tempDir.path + "/cursor-sandbox-cache" }
        #expect(cursorMatches.count == 1)
        #expect(cursorMatches.first?.target.name == "Cursor sandbox cache")
        #expect(cursorMatches.first?.target.category == .caches)
        #expect(cursorMatches.first?.target.action == .remove)
        #expect((cursorMatches.first?.bytes ?? 0) >= 25 << 20)
        // Sibling large temporary item still shows up normally.
        #expect(results.contains { $0.target.path == sibling.path && $0.target.name == "Large temporary item: other-large-temp" })
    }

    @Test func cursorSandboxCacheWorksOutsideVarFolders() throws {
        let root = URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("ballast-custom-tmpdir-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        let cache = root.appendingPathComponent("cursor-sandbox-cache/hash/go-mod")
        try FileManager.default.createDirectory(at: cache, withIntermediateDirectories: true)
        try Data(count: 12 << 20).write(to: cache.appendingPathComponent("mod.bin"))

        let db = try IndexDB(path: root.appendingPathComponent("index.sqlite").path, mode: .build)
        try Walker.walk(Paths.onVolume(root.path)) { node in
            try db.upsert(id: node.local + 1, parent: node.parent < 0 ? nil : node.parent + 1, name: node.name, node: node)
        }
        try db.createIndexes()

        // Pass a non-/var/folders temporaryDirectory: discovery must not depend on hardcoded /var/folders paths.
        let results = TemporarySuggestions.results(
            db, root: root.path, shared: root.path + "/shared",
            temporaryDirectory: root.path, large: 500 << 20, cursorMinimum: 10 << 20
        )
        #expect(results.map(\.target.path) == [root.path + "/cursor-sandbox-cache"])
        #expect(results.first?.target.name == "Cursor sandbox cache")
        #expect(results.first?.target.category == .caches)
    }

    @Test func cursorSandboxCacheWaitsForCursorToQuitThenCleansViaTrashWithPutBack() throws {
        let root = URL(fileURLWithPath: Paths.canonical(FileManager.default.temporaryDirectory.path))
            .appendingPathComponent("ballast-cursor-safety-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        let tempDir = root.appendingPathComponent("T")
        let cache = tempDir.appendingPathComponent("cursor-sandbox-cache")
        let payload = cache.appendingPathComponent("hash1/go-build/artifact.o")
        let sibling = tempDir.appendingPathComponent("keep-me.txt")
        try FileManager.default.createDirectory(at: payload.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("build-cache".utf8).write(to: payload)
        try Data("sibling".utf8).write(to: sibling)

        let helper = RunningApp(name: "Cursor Helper", bundleID: "com.todesktop.230313mzl4w4u92.helper", pid: 41,
                                bundlePath: "/Applications/Cursor.app/Contents/Frameworks/Cursor Helper.app")
        let cursor = RunningApp(name: "Cursor", bundleID: "com.todesktop.230313mzl4w4u92", pid: 42,
                                bundlePath: "/Applications/Cursor.app")
        let chrome = RunningApp(name: "Google Chrome", bundleID: "com.google.Chrome", pid: 43,
                                bundlePath: "/Applications/Google Chrome.app")

        // While Cursor is running: Quit the app first, preferring the main Cursor app over helpers.
        let runningCursor = AppInventory(running: [helper, cursor], installed: [])
        let whileOpen = PlanItem.assess(
            name: "Cursor sandbox cache", path: cache.path, bytes: 100, action: .remove,
            isDirectory: true, apps: runningCursor, protected: [], temporaryDirectory: tempDir.path
        )
        #expect(whileOpen.safety.level == .quitFirst)
        #expect(whileOpen.safety.app?.bundleID == "com.todesktop.230313mzl4w4u92")
        #expect(whileOpen.safety.app?.pid == cursor.pid)
        #expect(!whileOpen.isReady)

        // Cleaner must refuse deletion if Cursor is open at deletion time.
        let forced = PlanItem(name: "Cursor sandbox cache", path: cache.path, bytes: 100, action: .remove,
                              isDirectory: true, safety: .safe("stale"), included: true)
        let refused = Cleaner.clean([forced], permanently: false, apps: runningCursor, protected: [],
                                    temporaryDirectory: tempDir.path, cancel: CancelFlag()) { _, _ in }
        #expect(refused.first?.succeeded == false)
        #expect(FileManager.default.fileExists(atPath: cache.path))

        // Unrelated running apps do not block it; once Cursor quits it turns safe.
        let afterQuit = PlanItem.assess(
            name: "Cursor sandbox cache", path: cache.path, bytes: 100, action: .remove,
            isDirectory: true, apps: AppInventory(running: [chrome], installed: []),
            protected: [], temporaryDirectory: tempDir.path
        )
        #expect(afterQuit.safety.level == .safe)
        #expect(afterQuit.isReady)
        #expect(afterQuit.safety.reason.contains("sandbox"))
        #expect(PlanGroup.kind(of: afterQuit) == .caches)

        // Un-canonicalized /var/folders/... path also resolves to safe when Cursor is closed.
        if cache.path.hasPrefix("/private/var/") {
            let uncanonical = String(cache.path.dropFirst("/private".count))
            let aliasSafety = SafetyCheck.assess(
                uncanonical, isDirectory: true, apps: AppInventory(running: [], installed: []),
                protected: [], temporaryDirectory: tempDir.path
            )
            #expect(aliasSafety.level == .safe)
        }

        // Trash cleanup moves only cursor-sandbox-cache, leaves sibling files intact, and Put Back restores it.
        let outcomes = Cleaner.clean([afterQuit], permanently: false, apps: AppInventory(running: [], installed: []),
                                     protected: [], temporaryDirectory: tempDir.path, cancel: CancelFlag()) { _, _ in }
        #expect(outcomes.first?.succeeded == true)
        #expect(outcomes.first?.moves.count == 1)
        #expect(!FileManager.default.fileExists(atPath: cache.path))
        #expect(FileManager.default.fileExists(atPath: sibling.path))

        var record = try #require(CleanupRecord(outcomes: outcomes, permanent: false))
        defer {
            for move in record.pending { try? FileManager.default.removeItem(atPath: move.to) }
        }
        let restored = PutBack.run(&record)
        #expect(restored.restored.count == 1)
        #expect(restored.problems.isEmpty)
        #expect(FileManager.default.fileExists(atPath: payload.path))
    }

    @Test func cursorSandboxCacheRespectsBoundariesAndKnowledge() throws {
        let root = URL(fileURLWithPath: Paths.canonical(FileManager.default.temporaryDirectory.path))
            .appendingPathComponent("ballast-cursor-bounds-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        let tempDir = root.appendingPathComponent("T")
        let cache = tempDir.appendingPathComponent("cursor-sandbox-cache")
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)

        let nobody = AppInventory(running: [], installed: [])
        // A symlink at cursor-sandbox-cache pointing to a system folder stays blocked.
        try FileManager.default.createSymbolicLink(atPath: cache.path, withDestinationPath: "/System/Library")
        #expect(SafetyCheck.assess(cache.path, isDirectory: true, apps: nobody, protected: [],
                                   temporaryDirectory: tempDir.path).level == .blocked)
        try FileManager.default.removeItem(at: cache)

        // Recreate as real directory and verify user protection, parent, other users' dirs, and Cursor app data.
        try FileManager.default.createDirectory(at: cache, withIntermediateDirectories: true)
        #expect(SafetyCheck.assess(cache.path, isDirectory: true, apps: nobody, protected: [cache.path],
                                   temporaryDirectory: tempDir.path).level == .blocked)
        #expect(SafetyCheck.assess(TemporarySuggestions.userTemporaryDirectory, isDirectory: true,
                                   apps: nobody, protected: []).level == .blocked)
        #expect(SafetyCheck.assess("/private/var/folders/other/user/T/cursor-sandbox-cache", isDirectory: true,
                                   apps: nobody, protected: []).level == .blocked)
        #expect(SafetyCheck.assess(NSHomeDirectory() + "/Library/Application Support/Cursor", isDirectory: true,
                                   apps: nobody, protected: []).level == .blocked)

        // Knowledge base recognizes the current user's $TMPDIR/cursor-sandbox-cache (both canonical and /var alias).
        let livePath = TemporarySuggestions.cursorSandboxCachePath()
        let entry = try #require(Knowledge.explain(path: livePath))
        #expect(entry.id == "cursor.sandbox-cache")
        #expect(entry.owners == ["com.todesktop.230313mzl4w4u92"])
        #expect(entry.verdict == .quitFirst)
        if livePath.hasPrefix("/private/var/") {
            let alias = String(livePath.dropFirst("/private".count))
            #expect(Knowledge.explain(path: alias)?.id == "cursor.sandbox-cache")
        }
    }
}
