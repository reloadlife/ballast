import Foundation
import Testing
@testable import Ballast

/// The two engines' verdicts on the same paths: level, reason and app. CI
/// also runs every other test with both engines asked
/// (`BALLAST_RUST=cleaning`), which covers each path in SafetyTests and
/// KnowledgeTests as they are; these add the ones worth naming, and every
/// place in the knowledge base.
@Suite struct RustVerdictTests {
    private static let home = NSHomeDirectory()

    private static func app(_ name: String, _ id: String) -> RunningApp {
        RunningApp(name: name, bundleID: id, pid: 9, bundlePath: "/Applications/\(name).app")
    }

    private static let busy = [
        app("Google Chrome", "com.google.Chrome"), app("Slack", "com.tinyspeck.slackmacgap"), app("Xcode", "com.apple.dt.Xcode"),
        app("Music", "com.apple.Music"), app("Visual Studio Code", "com.microsoft.VSCode"), app("Docker", "com.docker.docker"),
        app("Telegram", "ru.keepcoder.Telegram"), app("Ollama", "com.electron.ollama"), app("UTM", "com.utmapp.UTM"),
        app("Cursor", "com.todesktop.230313mzl4w4u92"), app("OrbStack", "dev.kdrag0n.MacVirt"), app("Photos", "com.apple.Photos"),
        app("Editor", "com.example.editor"), app("Simulator", "com.apple.iphonesimulator"),
    ]

    /// Nothing open; everything open; everything installed and closed.
    private static let inventories: [(String, AppInventory)] = [
        ("nothing open", AppInventory(running: [], installed: [])),
        ("all open", AppInventory(running: busy, installed: [])),
        ("all installed", AppInventory(running: [], installed: busy.map { InstalledApp(name: $0.name, bundleID: $0.bundleID) })),
    ]

    /// Tens of thousands of verdicts, on one thread behind everything else:
    /// tests with a time limit run beside these.
    private static let queue = DispatchQueue(label: "ballast.compare", qos: .utility)

    private func compare(_ paths: some Collection<String>, isDirectory: Bool = true, protected: [String] = []) async {
        let paths = Array(paths)
        let differences = await withCheckedContinuation { (done: CheckedContinuation<[String], Never>) in
            Self.queue.async { done.resume(returning: Self.differences(paths, isDirectory: isDirectory, protected: protected)) }
        }
        for difference in differences { Issue.record("\(difference)") }
    }

    private static func differences(_ paths: [String], isDirectory: Bool, protected: [String]) -> [String] {
        let temporary = TemporarySuggestions.userTemporaryDirectory
        return inventories.flatMap { when, apps in
            let rules = RustEngine.Rules.of(apps: apps, protected: protected, temporaryDirectory: temporary)
            return paths.compactMap { path in
                let swift = SafetyCheck.assess(path, isDirectory: isDirectory, apps: apps, protected: protected, engine: .swift)
                let rust = rules.assess(path, isDirectory: isDirectory)
                return RustEngine.difference(swift, rust).map { "\(path), \(when): \($0)" }
            }
        }
    }

    /// Each pattern with its wildcards filled in: the place itself, what's
    /// inside it, and what it's in.
    @Test func everyKnownPlace() async {
        let paths = Knowledge.entries.flatMap { entry -> [String] in
            let filled = entry.pathPattern.split(separator: "/").map { part in
                String(part).replacingOccurrences(of: #"\[[^\]]*\]"#, with: "1", options: .regularExpression)
                    .replacingOccurrences(of: "*", with: "com.example.editor").replacingOccurrences(of: "?", with: "x")
            }.joined(separator: "/")
            let path = entry.pathPattern.hasPrefix("/") ? "/" + filled : Self.home + "/" + filled
            return [path, path + "/inside", path + "/inside/Cache/deeper", (path as NSString).deletingLastPathComponent, path + "2"]
        }
        await compare(Set(paths))
    }

    @Test func everyCatalogEntry() async {
        await compare(Catalog.targets.map(\.path))
        await compare(Catalog.keptWhenEmptying)
        for (when, apps) in Self.inventories {
            for target in Catalog.targets {
                guard let action = target.action else { continue }
                func item(_ engine: EngineChoice) -> Safety {
                    PlanItem.assess(name: target.name, path: target.path, bytes: 1, action: action, isDirectory: true, apps: apps,
                                    protected: [], engine: engine).safety
                }
                let rules = RustEngine.Rules.of(apps: apps, protected: [],
                                                temporaryDirectory: TemporarySuggestions.userTemporaryDirectory)
                if let difference = RustEngine.difference(item(.swift), rules.assess(target.path, action: action)) {
                    Issue.record("\(target.name) (\(action)), \(when): \(difference)")
                }
            }
        }
    }

    @Test func theHomeFolder() async {
        let relative = [
            "", "Documents", "Library", "Desktop", "projects", ".config", ".Trash", ".Trash/old", ".ssh", ".ssh/id_ed25519",
            ".aws/credentials", ".password-store/x", "projects/app/.git", "projects/app/.git/objects", "projects/app/.svn",
            "projects/app/node_modules", "projects/app/src", "projects/../Documents", "projects/./app", "projects//app",
            "projects/app/", "Documents/thesis", "Movies/x", "Music/x", "Pictures/x", "Desktop/x", "Downloads/x",
            "Downloads/Setup.dmg", "Downloads/Tool.PKG", "Downloads/Xcode.xip", "Applications/Foo.app", "VMs/Linux.utm",
            "VMs/disk.qcow2", "VMs/Windows.vmwarevm/disk.vmdk", ".tool/data", ".tool/cache", ".tool/logs/a", ".cache/anything",
            ".npm/_npx", ".vscode/extensions", ".m2/settings.xml",
            "Library/Preferences/com.apple.finder.plist", "Library/Keychains/x", "Library/Mail/V10", "Library/Caches",
            "Library/Caches/com.example.other", "Library/Caches/Google/Chrome", "Library/Caches/com.google.Chrome.helper",
            "Library/Logs/Other", "Library/HTTPStorages/com.example.editor", "Library/WebKit/com.example.editor",
            "Library/Application Support/Google", "Library/Application Support/Google/Chrome",
            "Library/Application Support/com.apple.wallpaper", "Library/Application Support/Dock/x",
            "Library/Application Support/SomethingNobodyKnows", "Library/Application Support/Unknown/logs",
            "Library/Application Support/Editor/data", "Library/Containers/com.example.editor/Data",
            "Library/Containers/com.apple.mail/Data", "Library/Group Containers/HUAQ24HBR6.dev.orbstack/data",
            "Library/Group Containers/group.com.apple.notes/data", "Library/Group Containers/group.com.example.editor/x",
            "Library/Saved Application State/com.example.editor.savedState",
            "Library/Saved Application State/com.example.editor.savedState/cache",
            "Library/Developer/Xcode/UserData/CodeSnippets", "Library/Developer/Xcode/DerivedData/App-abc",
            "Library/Developer/Other/cache", "Library/Android/sdk/platforms", "Library/Other/thing", "Library/Other/thing/tmp",
            "library/caches/com.google.chrome",
            "Pictures/A.photoslibrary", "Pictures/A.photoslibrary/originals", "projects/x.photoslibrary/resources/caches",
            "Movies/Trip.fcpbundle/Render Files", "Music/Song.BAND", "Music/Song.logicx/x",
        ].map { Self.home + ($0.isEmpty ? "" : "/" + $0) }
        await compare(relative)
        await compare(relative, isDirectory: false)
    }

    @Test func outsideTheHomeFolder() async {
        let paths = [
            "/", "/Users", "/Users/Shared", "/Users/Shared/x", "/Users/someone/x", "/Volumes", "/Volumes/None/x", "/private",
            "/private/tmp", "/tmp", "/tmp/ballast-none", "/var/tmp/ballast-none", "/private/var/folders", "/private/var/folders/zz",
            "/private/var/db/x", "/private/etc/hosts", "/etc/hosts", "/System/Library", "/bin/sh", "/usr/bin/perl", "/usr/lib",
            "/usr/local", "/usr/local/bin/x", "/usr/local/mine", "/opt", "/opt/homebrew/Cellar", "/opt/mine", "/opt/mine/.git",
            "/Applications", "/Applications/Safari.app", "/Library", "/Library/Caches", "/Library/Caches/com.apple.x",
            "/Library/Caches/com.example.editor", "/Library/Caches/com.example.other", "/Library/Logs/x",
            "/Library/Application Support/GarageBand", "/Library/Application Support/Other", "/Library/Audio/Plug-Ins",
            "/Library/Developer/CoreSimulator/Volumes/iOS_22A", "/.fseventsd", "/cores/core.1", "/data", "relative", "", "/a/../b",
            "/Users/Shared/Family.photoslibrary", "/Users/Shared/Family.photoslibrary/originals",
            "/System/Volumes/Data/Users/Shared/x", "/System/Volumes/Data" + Self.home + "/Documents",
            TemporarySuggestions.userRoot, TemporarySuggestions.userTemporaryDirectory,
            TemporarySuggestions.userTemporaryDirectory + "/none", TemporarySuggestions.userRoot + "/C/clang",
            TemporarySuggestions.cursorSandboxCachePath(), TemporarySuggestions.cursorSandboxCachePath() + "/go",
        ]
        await compare(paths)
        await compare(paths, isDirectory: false)
    }

    @Test func protectedFolders() async {
        let protected = ["projects/keep", "Library/Developer", "projects/app/data", "Library/Caches/com.example.editor", ""]
            .map { $0.isEmpty ? "" : Self.home + "/" + $0 }
        await compare(["projects", "projects/keep", "projects/keep/a/b", "projects/keep2", "projects/app", "projects/app/data",
                 "projects/app/other", "Library/Developer/Xcode/DerivedData", "Library/Caches/com.example.editor",
                 "Library/Caches"].map { Self.home + "/" + $0 }, protected: protected)
    }

    /// What's really on the disk counts: marker files, links, owners.
    @Test func foldersThatExist() async throws {
        let fm = FileManager.default
        for base in [Self.home, "/private/tmp"] {
            let root = URL(fileURLWithPath: base).appending(path: "ballast-rust-\(UUID().uuidString)")
            defer { try? fm.removeItem(at: root) }
            let folders = [
                "repo/.git", "js/node_modules/x", "js/dist", "js/build", "rust/target/debug", "py/.venv/bin", "py/__pycache__",
                "swift/.build/debug", "ios/Pods/x", "ios/DerivedData/Build", "java/target", "java/build", "plain/target",
                "old/Trip.imovielibrary", "web/.next/cache", "web/coverage", "php/vendor", "go/vendor", "Bundle.app/Contents",
            ]
            for folder in folders {
                try fm.createDirectory(at: root.appending(path: folder), withIntermediateDirectories: true)
            }
            let files = [
                "js/package.json", "rust/Cargo.toml", "rust/target/CACHEDIR.TAG", "py/.venv/pyvenv.cfg", "py/a.py",
                "swift/Package.swift", "ios/Podfile", "ios/Podfile.lock", "ios/App.xcodeproj", "java/pom.xml", "java/build.gradle",
                "web/package.json", "web/next.config.js", "web/coverage/lcov.info", "php/composer.json", "go/go.mod", "loose.txt",
            ]
            for file in files { try Data("x".utf8).write(to: root.appending(path: file)) }
            for (link, destination) in [("system", "/System/Library"), ("away", root.path + "/repo"), ("broken", "/none/x")] {
                try fm.createSymbolicLink(atPath: root.path + "/" + link, withDestinationPath: destination)
            }
            let names = folders + files + ["repo", "js", "rust", "py", "swift", "ios", "java", "web", "php", "go", "old", "plain",
                                           "Bundle.app", "system", "away", "away/x", "broken"]
            let paths = [root.path] + names.map { root.path + "/" + $0 }
            await compare(paths)
            await compare(paths, isDirectory: false)
            await compare(paths.filter { !$0.hasSuffix("away/x") }, protected: [root.path + "/repo"])
            // A link into a protected folder, to something that isn't there:
            // only the Rust rules follow it.
            let rules = RustEngine.Rules.of(apps: AppInventory(running: [], installed: []), protected: [root.path + "/repo"],
                                            temporaryDirectory: TemporarySuggestions.userTemporaryDirectory)
            #expect(rules.assess(root.path + "/away/x", isDirectory: true).level == .blocked)
        }
    }

    /// Where the Rust rules are stricter on purpose: an IDE's Local History,
    /// a tool's logs, and the inside of an app.
    @Test func onlyTheRustRulesKnow() throws {
        let root = URL(fileURLWithPath: Self.home).appending(path: "ballast-rust-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root.appending(path: "JetBrains/PyCharm2026.1/LocalHistory"), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: root.appending(path: "Foo.app/Contents/Resources"), withIntermediateDirectories: true)
        let rules = RustEngine.Rules.of(apps: AppInventory(running: [], installed: []), protected: [],
                                        temporaryDirectory: TemporarySuggestions.userTemporaryDirectory)
        for (path, level) in [
            (root.path + "/Foo.app/Contents/Resources", Safety.Level.blocked), (root.path + "/Foo.app", .caution),
            (root.path + "/JetBrains/PyCharm2026.1/LocalHistory", .blocked), (root.path + "/JetBrains/PyCharm2026.1", .caution),
            (root.path + "/JetBrains", .caution), (Self.home + "/.sometool/logs", .caution),
        ] {
            #expect(rules.assess(path, isDirectory: true).level == level, "\(path)")
            // Both asked, which is what cleaning does.
            #expect(SafetyCheck.assess(path, isDirectory: true, apps: AppInventory(running: [], installed: []), protected: [],
                                       engine: .rust).level == level, "\(path)")
        }
    }

    @Test func theStricterVerdictStands() {
        let (safe, caution, blocked) = (Safety.safe("a"), Safety.caution("b"), Safety.blocked("c"))
        let quit = Safety.quit(Self.app("App", "x.y"), "this")
        for (a, b, expected) in [(safe, caution, caution), (caution, quit, quit), (quit, blocked, blocked), (safe, safe, safe)] {
            #expect(a.stricter(b) == expected)
            #expect(b.stricter(a) == expected)
        }
    }

    @Test func noAnswerBlocks() {
        #expect(Safety.Level(engineName: "fine by me") == .blocked)
    }
}
