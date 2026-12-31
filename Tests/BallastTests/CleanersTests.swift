import Foundation
import SQLite3
import Testing
@testable import Ballast

/// Tests for 0.9.0 cleaners: SQLite compaction, Telegram, Photos library caches,
/// Safe Chrome & Electron partitions, Coding Agents, and system/vendor blind spots.
@Suite struct CleanersTests {
    let home = NSHomeDirectory()
    let nobody = AppInventory(running: [], installed: [])

    private func buildIndex(at root: URL) throws -> IndexDB {
        let db = try IndexDB(path: root.appending(path: "index.sqlite").path, mode: .build)
        try Walker.walk(Paths.onVolume(root.path)) { node in
            try db.upsert(id: node.local + 1, parent: node.parent < 0 ? nil : node.parent + 1, name: node.name, node: node)
        }
        try db.createIndexes()
        return db
    }

    // MARK: SQLite compaction (VACUUM)

    @Test func sqliteCompactionDetectsAndReclaimsFreelistSpace() throws {
        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-vacuum-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let dbPath = root.appending(path: "history.sqlite").path
        var handle: OpaquePointer?
        #expect(sqlite3_open_v2(dbPath, &handle, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, nil) == SQLITE_OK)
        defer { if let handle { sqlite3_close(handle) } }
        #expect(sqlite3_exec(handle, "CREATE TABLE items(id INTEGER PRIMARY KEY, payload BLOB);", nil, nil, nil) == SQLITE_OK)
        #expect(sqlite3_exec(handle, "BEGIN;", nil, nil, nil) == SQLITE_OK)
        for i in 1...400 {
            let sql = "INSERT INTO items(id, payload) VALUES (\(i), zeroblob(4096));"
            #expect(sqlite3_exec(handle, sql, nil, nil, nil) == SQLITE_OK)
        }
        #expect(sqlite3_exec(handle, "COMMIT;", nil, nil, nil) == SQLITE_OK)
        // Delete 90% of rows to create a large freelist.
        #expect(sqlite3_exec(handle, "DELETE FROM items WHERE id > 40;", nil, nil, nil) == SQLITE_OK)
        sqlite3_close(handle)
        handle = nil

        let header = try #require(SQLiteCompaction.readHeader(at: dbPath))
        #expect(header.freelistCount > 200)
        #expect(header.reclaimableBytes > 800_000)

        let candidate = SQLiteCompaction.Candidate(name: "Test DB", path: dbPath, owners: ["com.example.codex"])
        let found = SQLiteCompaction.results(home: root.path, candidates: [candidate], minimumBytes: 100_000, minimumRatio: 0.15)
        #expect(found.count == 1)
        #expect(found[0].target.action == .vacuum(owners: ["com.example.codex"]))
        #expect(found[0].target.isDirectory == false)

        // Running owner must quit first.
        let running = RunningApp(name: "Codex", bundleID: "com.example.codex", pid: 99, bundlePath: "/Applications/Codex.app")
        let openItem = try #require(PlanItem.assess(found[0], apps: AppInventory(running: [running], installed: []), protected: []))
        #expect(openItem.safety.level == .quitFirst)

        // When closed, VACUUM succeeds and preserves remaining rows.
        let closedItem = try #require(PlanItem.assess(found[0], apps: nobody, protected: []))
        #expect(closedItem.safety.level == .safe)
        let beforeSize = SQLiteCompaction.allocatedBytes(at: dbPath)
        let outcomes = Cleaner.clean([closedItem], permanently: true, apps: nobody, protected: [], cancel: CancelFlag()) { _, _ in }
        #expect(outcomes.first?.succeeded == true)
        let afterSize = SQLiteCompaction.allocatedBytes(at: dbPath)
        #expect(afterSize < beforeSize / 2)

        // Verify surviving rows are intact.
        var verify: OpaquePointer?
        #expect(sqlite3_open_v2(dbPath, &verify, SQLITE_OPEN_READONLY, nil) == SQLITE_OK)
        defer { if let verify { sqlite3_close(verify) } }
        var stmt: OpaquePointer?
        #expect(sqlite3_prepare_v2(verify, "SELECT COUNT(*) FROM items;", -1, &stmt, nil) == SQLITE_OK)
        #expect(sqlite3_step(stmt) == SQLITE_ROW)
        #expect(sqlite3_column_int(stmt, 0) == 40)
        sqlite3_finalize(stmt)

        // Non-SQLite or encrypted files return nil safely.
        let junk = root.appending(path: "encrypted.sqlite")
        try Data(repeating: 0xAB, count: 4096).write(to: junk)
        #expect(SQLiteCompaction.readHeader(at: junk.path) == nil)
    }

    // MARK: Telegram cleaner

    @Test func telegramCleanerFindsCachesMediaAndDatabases() throws {
        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-telegram-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let fm = FileManager.default

        let group = root.appending(path: TelegramCleaner.groupContainer)
        let tmp = root.appending(path: TelegramCleaner.containerTmp)
        let files: [(URL, Int)] = [
            (tmp.appending(path: "export.mov"), 120_000),
            (group.appending(path: "appstore/lottie-animations/a.json"), 120_000),
            (group.appending(path: "appstore/logs/log.txt"), 120_000),
            (group.appending(path: "appstore/accounts-metadata/auth"), 120_000),
            (group.appending(path: "appstore/account-1/postbox/media/vid.mp4"), 200_000),
            (group.appending(path: "appstore/account-1/postbox/db/db_sqlite"), 300_000),
            (group.appending(path: "beta/account-2/postbox/media/photo.jpg"), 150_000),
        ]
        for (url, size) in files {
            try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(count: size).write(to: url)
        }

        let db = try buildIndex(at: root)
        let results = TelegramCleaner.results(db, home: root.path, minimumBytes: 50_000)
        let paths = Set(results.map(\.target.path))

        #expect(paths.contains(tmp.path))
        #expect(paths.contains(group.appending(path: "appstore/lottie-animations").path))
        #expect(paths.contains(group.appending(path: "appstore/logs").path))
        #expect(paths.contains(group.appending(path: "appstore/account-1/postbox/media").path))
        #expect(paths.contains(group.appending(path: "appstore/account-1/postbox/db").path))
        #expect(paths.contains(group.appending(path: "beta/account-2/postbox/media").path))
        // Auth metadata is never offered.
        #expect(!paths.contains { $0.contains("accounts-metadata") })

        // Running Telegram forces quitFirst on caches, media and databases.
        let tg = RunningApp(name: "Telegram", bundleID: "ru.keepcoder.Telegram", pid: 42, bundlePath: "/Applications/Telegram.app")
        let running = AppInventory(running: [tg], installed: [])
        #expect(SafetyCheck.assess(home + "/Library/Containers/ru.keepcoder.Telegram/Data/tmp", isDirectory: true, apps: running, protected: []).level == .quitFirst)
        #expect(SafetyCheck.assess(home + "/Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/appstore/account-1/postbox/db", isDirectory: true, apps: running, protected: []).level == .quitFirst)
        #expect(SafetyCheck.assess(home + "/Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/appstore/account-1/postbox/media", isDirectory: true, apps: running, protected: []).level == .quitFirst)
    }

    // MARK: Photos gallery cache cleaner

    @Test func photosCleanerFindsCachesAndProtectsOriginals() throws {
        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-photos-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let fm = FileManager.default
        let lib = root.appending(path: "Pictures/Photos Library.photoslibrary")

        let files: [(URL, Int)] = [
            (lib.appending(path: "originals/0/IMG_0001.heic"), 300_000),
            (lib.appending(path: "database/Photos.sqlite"), 300_000),
            (lib.appending(path: "database/search/Spotlight/index.db"), 250_000),
            (lib.appending(path: "resources/derivatives/masters/thumb.jpg"), 200_000),
            (lib.appending(path: "resources/caches/compute/c.bin"), 150_000),
            (lib.appending(path: "private/com.apple.mediaanalysisd/caches/m.bin"), 120_000),
            (lib.appending(path: "scopes/cloudsharing/caches/s.bin"), 110_000),
        ]
        for (url, size) in files {
            try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(count: size).write(to: url)
        }

        let db = try buildIndex(at: root)
        let results = PhotosLibraryCleaner.results(db, home: root.path, minimumBytes: 50_000)
        let paths = Set(results.map(\.target.path))
        #expect(paths.contains(lib.appending(path: "database/search/Spotlight").path))
        #expect(paths.contains(lib.appending(path: "resources/derivatives").path))
        #expect(paths.contains(lib.appending(path: "resources/caches").path))
        #expect(paths.contains(lib.appending(path: "private/com.apple.mediaanalysisd/caches").path))
        #expect(paths.contains(lib.appending(path: "scopes/cloudsharing/caches").path))
        #expect(!paths.contains { $0.contains("/originals") || $0.hasSuffix("Photos.sqlite") })

        // Safety rules on real home-relative paths.
        #expect(SafetyCheck.assess(home + "/Pictures/Photos Library.photoslibrary/originals", isDirectory: true, apps: nobody, protected: []).level == .blocked)
        #expect(SafetyCheck.assess(home + "/Pictures/Photos Library.photoslibrary/database/Photos.sqlite", isDirectory: false, apps: nobody, protected: []).level == .blocked)
        #expect(SafetyCheck.assess(home + "/Pictures/Photos Library.photoslibrary/database/search/Spotlight", isDirectory: true, apps: nobody, protected: []).level == .caution)
        #expect(SafetyCheck.assess(home + "/Pictures/Photos Library.photoslibrary/resources/caches", isDirectory: true, apps: nobody, protected: []).level == .caution)
    }

    // MARK: Safe Chrome & Electron Partitions

    @Test func safeChromeCacheCleanerSkipsUserProfileData() {
        let library = "/fake/Library"
        let folders: [String: Int64] = [
            "\(library)/Caches/Google/Chrome/Default/Cache/x": 500,
            "\(library)/Application Support/Google/GoogleUpdater/crx_cache/pkg": 400,
            "\(library)/Application Support/Google/Chrome/Default/Service Worker/CacheStorage/sw": 300,
            "\(library)/Application Support/Google/Chrome/Default/Shared Dictionary/cache/dict": 100,
            "\(library)/Application Support/Google/Chrome/component_crx_cache/comp": 200,
            // Protected user data that MUST NEVER be included:
            "\(library)/Application Support/Google/Chrome/Default/Cookies": 10,
            "\(library)/Application Support/Google/Chrome/Default/Login Data": 10,
            "\(library)/Application Support/Google/Chrome/Default/Bookmarks": 10,
            "\(library)/Application Support/Google/Chrome/Default/History": 100,
            "\(library)/Application Support/Google/Chrome/Default/IndexedDB/db": 500,
            "\(library)/Application Support/Google/Chrome/Default/Extensions/ext": 200,
        ]
        var all = Set<String>()
        for path in folders.keys {
            var current = path
            while current.count > 1 {
                all.insert(current)
                current = (current as NSString).deletingLastPathComponent
            }
        }
        let existing = all
        let fs = AppCacheFileSystem(
            exists: { existing.contains($0) },
            children: { parent in
                existing.filter { ($0 as NSString).deletingLastPathComponent == parent }.map { ($0 as NSString).lastPathComponent }
            },
            size: { path in folders.filter { $0.key == path || $0.key.hasPrefix(path + "/") }.values.reduce(0, +) },
            containerIdentifier: { _ in nil }
        )
        let chrome = AppBundle(path: "/Applications/Google Chrome.app", name: "Google Chrome", bundleID: "com.google.Chrome", groups: [])
        let found = AppCaches.folders(for: chrome, others: [chrome], library: library, fs: fs)
        let paths = Set(found.map(\.path))
        #expect(paths.contains("\(library)/Caches/Google/Chrome"))
        #expect(paths.contains("\(library)/Application Support/Google/GoogleUpdater/crx_cache"))
        #expect(paths.contains("\(library)/Application Support/Google/Chrome/Default/Service Worker/CacheStorage"))
        #expect(paths.contains("\(library)/Application Support/Google/Chrome/Default/Shared Dictionary/cache"))
        #expect(paths.contains("\(library)/Application Support/Google/Chrome/component_crx_cache"))
        for sensitive in ["Cookies", "Login Data", "Bookmarks", "History", "IndexedDB", "Extensions"] {
            #expect(!paths.contains { $0.contains(sensitive) }, "Chrome cleaner must not touch \(sensitive)")
        }
    }

    @Test func electronPartitionsAndNoindexCachesAreRecognized() {
        #expect(SafetyCheck.assess(home + "/Library/Application Support/Claude/Cache.noindex", isDirectory: true, apps: nobody, protected: []).level == .safe)
        #expect(SafetyCheck.assess(home + "/Library/Application Support/t3code-v2/Partitions/preview-1/Cache", isDirectory: true, apps: nobody, protected: []).level == .safe)
        #expect(SafetyCheck.assess(home + "/Library/Application Support/t3code-v2/Partitions/preview-1/Code Cache", isDirectory: true, apps: nobody, protected: []).level == .safe)
        #expect(SafetyCheck.assess(home + "/Library/Application Support/t3code-v2/IndexedDB", isDirectory: true, apps: nobody, protected: []).level == .blocked)
    }

    // MARK: Coding agents & AgentHarness VM backups

    @Test func agentStorageDiscoversAgentLeftoversAndProtectsActiveFiles() throws {
        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-agents-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let fm = FileManager.default

        let files: [(URL, Int)] = [
            (root.appending(path: "Library/Application Support/Claude/Cache.noindex/c"), 100_000),
            (root.appending(path: "Library/Application Support/Claude/vm_bundles/rootfs.img"), 100_000),
            (root.appending(path: ".claude/projects/-Users-me-projects-me-myapp/session.jsonl"), 150_000),
            (root.appending(path: ".t3/caches/worktree-checkouts/x"), 100_000),
            (root.appending(path: ".t3/recovery/steam-20261011/a"), 100_000),
            (root.appending(path: ".t3/userdata/state.sqlite"), 100_000),
            (root.appending(path: ".t3/userdata/statev2.sqlite"), 100_000),
            (root.appending(path: ".t3/userdata/providers/antigravity/acct/antigravity-acp/brain/12345678-abcd/.system_generated/tasks/t.log"), 150_000),
            (root.appending(path: ".codex/archived_sessions/rollout.jsonl"), 100_000),
            (root.appending(path: ".grok/downloads/grok-1.0"), 100_000),
            (root.appending(path: ".local/share/claude/versions/2.1.350"), 100_000),
            (root.appending(path: ".local/share/claude/versions/2.1.353"), 100_000),
            (root.appending(path: ".local/bin/agy.12345.old"), 100_000),
            (root.appending(path: "Library/Application Support/AgentHarness/cache/pack.tar"), 100_000),
            (root.appending(path: "Library/Application Support/AgentHarness/vm/disk.raw"), 100_000),
            (root.appending(path: "Library/Application Support/AgentHarness/vm/disk-before-update.raw"), 100_000),
            (root.appending(path: "Library/Application Support/AgentHarness/vm/base.raw.plugin-install"), 100_000),
        ]
        for (url, size) in files {
            try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(count: size).write(to: url)
        }

        let db = try buildIndex(at: root)
        let results = AgentStorage.results(db, home: root.path, minimumBytes: 50_000, sessionFloor: 50_000)
        let paths = Set(results.map(\.target.path))

        #expect(paths.contains(root.appending(path: "Library/Application Support/Claude/Cache.noindex").path))
        #expect(paths.contains(root.appending(path: "Library/Application Support/Claude/vm_bundles").path))
        #expect(paths.contains(root.appending(path: ".claude/projects/-Users-me-projects-me-myapp").path))
        #expect(paths.contains(root.appending(path: ".t3/caches").path))
        #expect(paths.contains(root.appending(path: ".t3/recovery/steam-20261011").path))
        #expect(paths.contains(root.appending(path: ".t3/userdata/state.sqlite").path))
        #expect(!paths.contains(root.appending(path: ".t3/userdata/statev2.sqlite").path))
        #expect(paths.contains(root.appending(path: ".t3/userdata/providers/antigravity/acct/antigravity-acp/brain/12345678-abcd/.system_generated").path))
        #expect(paths.contains(root.appending(path: ".codex/archived_sessions").path))
        #expect(paths.contains(root.appending(path: ".grok/downloads").path))
        // Older CLI version offered; newest CLI version kept!
        #expect(paths.contains(root.appending(path: ".local/share/claude/versions/2.1.350").path))
        #expect(!paths.contains(root.appending(path: ".local/share/claude/versions/2.1.353").path))
        #expect(paths.contains(root.appending(path: ".local/bin/agy.12345.old").path))
        // AgentHarness cache + rollback copies offered; active disk.raw untouched!
        #expect(paths.contains(root.appending(path: "Library/Application Support/AgentHarness/cache").path))
        #expect(paths.contains(root.appending(path: "Library/Application Support/AgentHarness/vm/disk-before-update.raw").path))
        #expect(paths.contains(root.appending(path: "Library/Application Support/AgentHarness/vm/base.raw.plugin-install").path))
        #expect(!paths.contains(root.appending(path: "Library/Application Support/AgentHarness/vm/disk.raw").path))

        // Safety checks for AgentHarness VM active vs backup.
        #expect(SafetyCheck.assess(home + "/Library/Application Support/AgentHarness/vm/disk.raw", isDirectory: false, apps: nobody, protected: []).level == .blocked)
        #expect(SafetyCheck.assess(home + "/Library/Application Support/AgentHarness/vm/disk-before-update.raw", isDirectory: false, apps: nobody, protected: []).level == .caution)
        #expect(SafetyCheck.assess(home + "/Library/Application Support/AgentHarness/vm/base.raw.plugin-install", isDirectory: false, apps: nobody, protected: []).level == .caution)
    }

    // MARK: System & vendor blind spots

    @Test func systemAndVendorBlindSpotsAreKnown() {
        #expect(Knowledge.lookup(path: "/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime")?.entry.id == "simulator.mobileasset-runtimes")
        #expect(Knowledge.lookup(path: "/System/Library/AssetsV2/com_apple_MobileAsset_MetalToolchain")?.entry.id == "xcode.metal-toolchain")
        #expect(SafetyCheck.assess("/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime", isDirectory: true, apps: nobody, protected: []).level == .blocked)

        let spotlight = SafetyCheck.assess(home + "/Library/Metadata/CoreSpotlight/DocumentProcessing", isDirectory: true, apps: nobody, protected: [])
        #expect(spotlight.level == .blocked)
        #expect(spotlight.reason.contains("mdutil"))

        #expect(SafetyCheck.assess("/Library/Application Support/Logi/LGHUB/cache", isDirectory: true, apps: nobody, protected: []).level == .caution)
        #expect(SafetyCheck.assess("/Library/Application Support/Logi/LogiOptionsPlus/cache", isDirectory: true, apps: nobody, protected: []).level == .caution)
        #expect(Catalog.targets.contains { $0.path == home + "/Library/Caches/go-build" })
        #expect(Catalog.targets.contains { $0.path == home + "/Library/Caches/Google/Chrome" })
    }

    // MARK: Shell quoting, modern ArtifactKinds & toolchains

    @Test func shellQuotingEscapesApostrophesSafely() {
        let path = "/Users/me/Mamad's Drive/Photos' cache"
        #expect(Catalog.shellQuote(path) == "'/Users/me/Mamad'\\''s Drive/Photos'\\'' cache'")
        #expect(CleanAction.remove.shell(for: path) == "rm -rf '/Users/me/Mamad'\\''s Drive/Photos'\\'' cache'")
        #expect(WhatIsThisPanel.firstBacktickCommand(in: "Run `sudo mdutil -E /` to rebuild.") == "sudo mdutil -E /")
        #expect(WhatIsThisPanel.firstBacktickCommand(in: "No command here.") == nil)
    }

    @Test func modernProjectArtifactsAreDetected() throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "ballast-modern-artifacts-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let fm = FileManager.default

        let cases: [(dir: String, marker: String, expected: ArtifactKind)] = [
            ("flutter/build", "flutter/pubspec.yaml", .flutterBuild),
            ("cmake/cmake-build-debug", "cmake/CMakeLists.txt", .cmakeBuild),
            ("cg/.codegraph", "cg/.codegraph/codegraph.db", .codegraph),
            ("viteapp/.vite", "viteapp/package.json", .vite),
            ("rr/.react-router", "rr/package.json", .reactRouter),
            ("on/.open-next", "on/package.json", .openNext),
            ("py/.hypothesis", "py/pyproject.toml", .hypothesis),
        ]
        for c in cases {
            try fm.createDirectory(at: root.appending(path: c.dir), withIntermediateDirectories: true)
            let markerURL = root.appending(path: c.marker)
            try fm.createDirectory(at: markerURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data().write(to: markerURL)
            #expect(ArtifactKind.detect(root.appending(path: c.dir)) == c.expected, "\(c.dir)")
        }
    }

    // MARK: Docker df, local context check, and Git LFS

    @Test func dockerCleanerParsesDFChecksLocalContextAndSkipsVolumes() {
        let sample = """
        {"Active":"1","Reclaimable":"4.2GB (75%)","Size":"5.6GB","TotalCount":"6","Type":"Images"}
        {"Active":"0","Reclaimable":"1.8GB","Size":"1.8GB","TotalCount":"2","Type":"Local Volumes"}
        {"Active":"0","Reclaimable":"3.5GB","Size":"3.5GB","TotalCount":"42","Type":"Build Cache"}
        """
        let usage = DockerCleaner.parseSystemDF(sample)
        #expect(usage.count == 3)
        let results = DockerCleaner.results(usage: usage, minimumBytes: 100_000_000)
        #expect(results.count == 2)
        #expect(results.contains { $0.target.action == .command(Catalog.dockerBuilderPrune) && $0.bytes == 3_500_000_000 })
        #expect(results.contains { $0.target.action == .command(Catalog.dockerImagePrune) && $0.bytes == 4_200_000_000 })
        // Volumes are never pruned.
        #expect(!results.contains { $0.target.name.localizedCaseInsensitiveContains("volume") })

        // Local context guard.
        #expect(DockerCleaner.isLocalEndpoint("unix:///Users/me/.orbstack/run/docker.sock"))
        #expect(DockerCleaner.isLocalEndpoint(""))
        #expect(!DockerCleaner.isLocalEndpoint("ssh://prod@10.0.0.5"))
        #expect(!DockerCleaner.isLocalEndpoint("tcp://10.0.0.5:2376"))

        // Safety verdicts for Docker & Git LFS commands.
        #expect(SafetyCheck.command(Catalog.dockerBuilderPrune).level == .safe)
        #expect(SafetyCheck.command(Catalog.dockerImagePrune).level == .caution)
        #expect(SafetyCheck.command("git -C '/repo' lfs prune --verify-remote").level == .caution)
    }

    @Test func gitLFSScannerUsesVerifyRemote() throws {
        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-lfs-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let obj = root.appending(path: "myrepo/.git/lfs/objects/ab/cd/blob")
        try FileManager.default.createDirectory(at: obj.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(count: 120_000).write(to: obj)
        let db = try buildIndex(at: root)
        let results = DockerCleaner.gitLFSResults(db, minimumBytes: 50_000)
        #expect(results.count == 1)
        #expect(results[0].target.name == "Git LFS cache (myrepo)")
        if case .command(let cmd)? = results[0].target.action {
            #expect(cmd.contains("lfs prune --verify-remote"))
        } else {
            Issue.record("Expected git lfs prune command")
        }
    }

    // MARK: Open deleted files (lsof)

    @Test func openDeletedFilesParsesDeduplicatesAndGroupsByPID() {
        let lsofOutput = """
        p101
        cChrome Helper
        f14
        D0x1000004
        i999111
        s400000000
        k0
        n/tmp/deleted-blob
        f15
        D0x1000004
        i999111
        s400000000
        k0
        n/tmp/deleted-blob
        f16
        D0x1000004
        i999222
        s100000000
        k1
        n/tmp/still-linked
        p202
        clogd
        f4
        D0x1000004
        i888111
        s200000000
        k0
        n/private/var/log/rotated.log
        """
        let processes = OpenDeletedFiles.parse(lsofOutput, minimumBytes: 50_000_000)
        #expect(processes.count == 2)
        // PID 101 deduplicated (400 MB once, not 800 MB; linked k=1 skipped).
        #expect(processes[0].pid == 101)
        #expect(processes[0].bytes == 400_000_000)
        #expect(processes[0].fileCount == 1)
        #expect(processes[1].pid == 202)
        #expect(processes[1].bytes == 200_000_000)
    }

    // MARK: Xcode Archives Manager

    @Test func xcodeArchivesKeepsNewestPerBundleIDAndSurfacesOlder() throws {
        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-archives-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let fm = FileManager.default

        func makeArchive(_ rel: String, name: String, bundleID: String, version: String, build: String, date: Date) throws {
            let dir = root.appending(path: "Library/Developer/Xcode/Archives/\(rel)")
            try fm.createDirectory(at: dir, withIntermediateDirectories: true)
            let plist: [String: Any] = [
                "Name": name,
                "CreationDate": date,
                "ApplicationProperties": [
                    "CFBundleIdentifier": bundleID,
                    "CFBundleShortVersionString": version,
                    "CFBundleVersion": build,
                ],
            ]
            let data = try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
            try data.write(to: dir.appending(path: "Info.plist"))
            try Data(count: 150_000).write(to: dir.appending(path: "dSYMs.bin"))
        }

        let now = Date.now
        try makeArchive("2026-12-01/App-old.xcarchive", name: "Ballast", bundleID: "dev.mamad.Ballast",
                        version: "0.7.0", build: "70", date: now.addingTimeInterval(-86_400 * 20))
        try makeArchive("2026-12-20/App-new.xcarchive", name: "Ballast", bundleID: "dev.mamad.Ballast",
                        version: "0.8.0", build: "80", date: now)

        let db = try buildIndex(at: root)
        let results = XcodeArchives.results(db, home: root.path, minimumBytes: 50_000)
        #expect(results.count == 1)
        #expect(results[0].target.name == "Xcode archive: Ballast 0.7.0 (70)")
        #expect(results[0].target.path.hasSuffix("App-old.xcarchive"))
    }

    // MARK: Local AI Models, Android SDK, Simulators & Screen Recordings

    @Test func aiModelsCleanerParsesOllamaAndFindsHubModels() throws {
        let ollamaOut = """
        NAME                ID              SIZE      MODIFIED
        llama3.1:8b         42182419e950    4.7 GB    2 weeks ago
        qwen2.5:14b         7cdf5a0187d5    9.0 GB    3 days ago
        """
        let parsed = AIModelsCleaner.parseOllamaList(ollamaOut)
        #expect(parsed.count == 2)
        #expect(parsed[0].name == "qwen2.5:14b")
        #expect(AIModelsCleaner.readableHuggingFaceName("models--meta-llama--Llama-3.1-8B") == "meta-llama/Llama-3.1-8B")

        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-models-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let fm = FileManager.default
        for rel in [
            ".cache/huggingface/hub/models--meta-llama--Llama-3.1-8B/weights.safetensors",
            ".lmstudio/models/lmstudio-community/Qwen2.5/model.gguf",
            ".cache/mlx/mlx-qwen/weights.npz",
        ] {
            let url = root.appending(path: rel)
            try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(count: 150_000).write(to: url)
        }
        let db = try buildIndex(at: root)
        let results = AIModelsCleaner.results(db, home: root.path, ollamaModels: parsed, minimumBytes: 50_000)
        let names = Set(results.map(\.target.name))
        #expect(names.contains("Ollama model: qwen2.5:14b"))
        #expect(names.contains("Ollama model: llama3.1:8b"))
        #expect(names.contains("Hugging Face model: meta-llama/Llama-3.1-8B"))
        #expect(names.contains("LM Studio model: lmstudio-community/Qwen2.5"))
        #expect(names.contains("MLX model: mlx-qwen"))
    }

    @Test func androidCleanerFindsUnreferencedImagesAndOlderNDKs() throws {
        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-android-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let fm = FileManager.default

        let avdDir = root.appending(path: ".android/avd/Pixel.avd")
        try fm.createDirectory(at: avdDir, withIntermediateDirectories: true)
        try Data("path=\(avdDir.path)\n".utf8).write(to: root.appending(path: ".android/avd/Pixel.ini"))
        try Data("image.sysdir.1=system-images/android-35/google_apis/arm64-v8a/\n".utf8).write(to: avdDir.appending(path: "config.ini"))

        for rel in [
            "Library/Android/sdk/system-images/android-35/google_apis/arm64-v8a/system.img",
            "Library/Android/sdk/system-images/android-33/google_apis/arm64-v8a/system.img",
            "Library/Android/sdk/ndk/26.1.10909125/ndk.bin",
            "Library/Android/sdk/ndk/27.0.12077973/ndk.bin",
        ] {
            let url = root.appending(path: rel)
            try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(count: 150_000).write(to: url)
        }

        let db = try buildIndex(at: root)
        let results = AndroidCleaner.results(db, home: root.path, sdkManagerPath: "/fake/sdkmanager", minimumBytes: 50_000)
        let paths = Set(results.map(\.target.path))
        // Unreferenced android-33 and older NDK 26 are offered; referenced android-35 and newest NDK 27 stay!
        #expect(paths.contains(root.appending(path: "Library/Android/sdk/system-images/android-33/google_apis/arm64-v8a").path))
        #expect(!paths.contains(root.appending(path: "Library/Android/sdk/system-images/android-35/google_apis/arm64-v8a").path))
        #expect(paths.contains(root.appending(path: "Library/Android/sdk/ndk/26.1.10909125").path))
        #expect(!paths.contains(root.appending(path: "Library/Android/sdk/ndk/27.0.12077973").path))
    }

    @Test func simulatorCleanerReadsDevicePlistAndOffersErase() throws {
        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-sim-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let udid = UUID().uuidString
        let devDir = root.appending(path: "Library/Developer/CoreSimulator/Devices/\(udid)")
        try FileManager.default.createDirectory(at: devDir, withIntermediateDirectories: true)
        let plist: [String: Any] = [
            "UDID": udid,
            "name": "iPhone 16 Pro",
            "runtime": "com.apple.CoreSimulator.SimRuntime.iOS-18-2",
        ]
        try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
            .write(to: devDir.appending(path: "device.plist"))
        try Data(count: 150_000).write(to: devDir.appending(path: "data.bin"))

        let db = try buildIndex(at: root)
        let results = SimulatorCleaner.results(db, home: root.path, minimumBytes: 50_000)
        #expect(results.count == 1)
        #expect(results[0].target.name == "Erase simulator: iPhone 16 Pro (iOS 18.2)")
        #expect(results[0].target.action == .command("xcrun simctl erase \(udid)"))
    }

    @Test func screenRecordingsAndUnknownSQLiteRequireReview() throws {
        let root = URL(fileURLWithPath: home).appending(path: "ballast-test-rec-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let mov = root.appending(path: "Screen Recording 2026-12-01 at 10.00.00.mov")
        let other = root.appending(path: "holiday.mov")
        try Data(count: 120_000).write(to: mov)
        try Data(count: 120_000).write(to: other)

        let recs = ScreenRecordings.results(home: root.path, folders: [root.path], minimumBytes: 50_000)
        #expect(recs.count == 1)
        #expect(recs[0].target.path == mov.path)

        // Unknown SQLite DBs require review (caution), while protected system DBs are excluded.
        #expect(!SQLiteCompaction.isEligibleDiscoveredDatabase(home + "/Library/Mail/V10/MailData/Envelope Index", home: home))
        #expect(!SQLiteCompaction.isEligibleDiscoveredDatabase(home + "/Pictures/Photos Library.photoslibrary/database/Photos.sqlite", home: home))
        #expect(SQLiteCompaction.isEligibleDiscoveredDatabase(home + "/.someapp/cache.sqlite", home: home))

        let reviewItem = PlanItem.assess(name: "Compact custom.db", path: home + "/.someapp/custom.db", bytes: 100_000_000,
                                         action: .vacuum(owners: [], requiresReview: true), isDirectory: false, apps: nobody, protected: [])
        #expect(reviewItem.safety.level == .caution)
    }

    @Test func cleanerGroupsCollapseRelatedRowsAndKeepSingletons() {
        let rows = [
            ScanResult(target: Target(name: "Telegram downloaded media", path: "/a/media", category: .appData, action: .contents), bytes: 4_000_000_000),
            ScanResult(target: Target(name: "Telegram chat database", path: "/a/db", category: .appData, action: .remove), bytes: 5_000_000_000),
            ScanResult(target: Target(name: "Other folder", path: "/b/other", category: .appData, action: nil), bytes: 1_000_000_000),
        ]
        let lines = CleanupLines.make(rows.map { CleanupCandidate(result: $0, section: .appData) }) { _ in .caution }[.yourCall] ?? []
        #expect(lines.count == 2)
        if case .group(let title, _, _, let members)? = lines.first?.content {
            #expect(title == "Telegram")
            #expect(members.count == 2)
            #expect(lines[0].bytes == 9_000_000_000)
        } else {
            Issue.record("Expected Telegram group first")
        }
    }
}
