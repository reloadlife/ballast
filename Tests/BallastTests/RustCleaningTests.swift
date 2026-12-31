import Foundation
import Testing
@testable import Ballast

/// The same cleanup done by both engines, each on a copy of its own: the
/// same items succeed, for the same reasons, and the same things are left.
@Suite struct RustCleaningTests {
    private let nobody = AppInventory(running: [], installed: [])

    /// A folder at home, since that's what the rules are about.
    private struct Place {
        let root: URL

        init() throws {
            root = URL(fileURLWithPath: NSHomeDirectory()).appending(path: "ballast-clean-\(UUID().uuidString)")
            for file in [
                "app/node_modules/a.js", "app/package.json", "app/src/main.js", "repo/.git/HEAD", "repo/file", "keep/a", "outer/keep/a",
                "cache/junk/a", "cache/loose", "cache/pip/http/a", "cache/keep/a", "cache/repo/.git/HEAD", "cache/com.example.editor/a",
                "cache/Google/Chrome/a", "loose.txt", "big/a", "checkout/file",
            ] {
                let url = root.appending(path: file)
                try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try Data("x".utf8).write(to: url)
            }
            // A worktree of a repository that's gone.
            try Data("gitdir: /none/repo/.git/worktrees/x".utf8).write(to: root.appending(path: "checkout/.git"))
        }

        func remove() { try? FileManager.default.removeItem(at: root) }
        func path(_ relative: String) -> String { root.path + "/" + relative }

        /// Everything there, by relative path.
        var contents: [String] {
            let found = FileManager.default.enumerator(atPath: root.path)?.allObjects as? [String] ?? []
            return found.filter { !$0.hasPrefix("staging") }.sorted()
        }
    }

    /// Runs `items` in a new place and says what happened, without the
    /// place's own name so two runs compare.
    private func run(
        _ engine: EngineChoice, permanently: Bool, apps: AppInventory, _ items: (Place) -> [PlanItem]
    ) throws -> (outcomes: [String], left: [String]) {
        let place = try Place()
        defer { place.remove() }
        var seen: [Int] = []
        let outcomes = Cleaner.clean(
            items(place), permanently: permanently, apps: apps, protected: [place.path("keep"), place.path("outer/keep"), place.path("cache/keep")],
            kept: [place.path("cache/pip")], stagingThreshold: 1_000, stagingRoot: place.path("staging"), cancel: CancelFlag(),
            engine: engine
        ) { index, _ in seen.append(index) }
        #expect(seen.count == outcomes.count)
        // What went to the Trash is really there, and goes.
        for move in outcomes.flatMap(\.moves) {
            #expect(FileManager.default.fileExists(atPath: move.to))
            try? FileManager.default.removeItem(atPath: move.to)
        }
        let described = outcomes.map { outcome in
            "\(outcome.item.name): \(outcome.error ?? "done") (\(outcome.note ?? "")) moved \(outcome.moves.map(\.from).sorted())"
                .replacingOccurrences(of: place.root.path, with: "")
        }
        return (described, place.contents)
    }

    private func item(_ place: Place, _ path: String, _ action: CleanAction = .remove, bytes: Int64 = 1, safety: Safety = .safe("ok"),
                      included: Bool = true) -> PlanItem {
        PlanItem(name: path, path: place.path(path), bytes: bytes, action: action, isDirectory: path != "loose.txt", safety: safety,
                 included: included)
    }

    @Test(arguments: [true, false]) func theSameThingsGo(permanently: Bool) throws {
        let chrome = RunningApp(name: "Google Chrome", bundleID: "com.google.Chrome", pid: 1, bundlePath: "/Applications/Google Chrome.app")
        let editor = RunningApp(name: "Editor", bundleID: "com.example.editor", pid: 2, bundlePath: "/Applications/Editor.app")
        for apps in [nobody, AppInventory(running: [chrome, editor], installed: [])] {
            let items = { (place: Place) in [
                self.item(place, "app/node_modules"),
                self.item(place, "repo"),  // needs a look, and was added as safe
                self.item(place, "repo/file", safety: .caution("look"), included: false),
                self.item(place, "keep"), self.item(place, "keep/a"), self.item(place, "outer"),
                self.item(place, "loose.txt"), self.item(place, "big", bytes: 5_000),
                self.item(place, "checkout"),
                self.item(place, "app", .command("true")), self.item(place, "keep", .command("true")),
            ] }
            let swift = try run(.swift, permanently: permanently, apps: apps, items)
            let rust = try run(.rust, permanently: permanently, apps: apps, items)
            #expect(rust.left == swift.left)
            for (swift, rust) in zip(swift.outcomes, rust.outcomes) { #expect(rust == swift) }
            #expect(rust.outcomes.count == swift.outcomes.count)
            #expect(rust.left.contains("keep/a") && rust.left.contains("outer/keep/a") && rust.left.contains("repo/.git/HEAD"))
            #expect(!rust.left.contains("app/node_modules") && !rust.left.contains("big"))
        }
    }

    /// The Rust engine leaves what needs a look, here a repository, where
    /// the Swift one takes it along. Nothing else differs.
    @Test(arguments: [true, false]) func emptyingAFolder(permanently: Bool) throws {
        let chrome = RunningApp(name: "Google Chrome", bundleID: "com.google.Chrome", pid: 1, bundlePath: "/Applications/Google Chrome.app")
        for apps in [nobody, AppInventory(running: [chrome], installed: [])] {
            let items = { (place: Place) in [self.item(place, "cache", .contents)] }
            let swift = try run(.swift, permanently: permanently, apps: apps, items)
            let rust = try run(.rust, permanently: permanently, apps: apps, items)
            #expect(rust.left.filter { !$0.hasPrefix("cache/repo") } == swift.left)
            #expect(rust.left.contains("cache/repo/.git/HEAD"))
            #expect(rust.outcomes.first?.contains("to look at first") == true)
            #expect(rust.left.contains("cache/keep/a") && rust.left.contains("cache/pip/http/a") && !rust.left.contains("cache/junk"))
            #expect(rust.left.contains("cache/Google/Chrome/a") == !apps.running.isEmpty)
        }
    }

    /// Logged by the engine itself, read by the app, and put back.
    @Test func aLoggedCleanupComesBack() throws {
        for engine in [EngineChoice.swift, .rust] {
            let place = try Place()
            defer { place.remove() }
            let log = TrashLog(url: place.root.appending(path: "trash-log.json"))
            let done = Cleaner.cleanLogged([item(place, "big"), item(place, "keep")], permanently: false, origin: .agent, log: log,
                                           protected: [place.path("keep")], cancel: CancelFlag(), engine: engine, apps: { nobody }) { _, _ in }
            #expect(done.outcomes.map(\.succeeded) == [true, false])
            #expect(done.problem == nil)
            let record = try #require(done.record)
            #expect(record.agent && record.items.map(\.path) == [place.path("big")])
            #expect(!place.contents.contains("big"))
            let back = try #require(PutBack.run(record.id, in: log, engine: engine))
            #expect(back.restored.map(\.from) == [place.path("big")])
            #expect(back.problems.isEmpty)
            #expect(place.contents.contains("big/a"))
            #expect(log.load().first?.wasPutBack == true)
            #expect(PutBack.run(UUID(), in: log, engine: engine) == nil)
        }
    }

    /// What the Rust engine notes about a file in the Trash survives a log
    /// this one writes.
    @Test func theMarkSurvives() throws {
        let place = try Place()
        defer { place.remove() }
        let log = TrashLog(url: place.root.appending(path: "trash-log.json"))
        let text = #"[{"id":"1B4E28BA-2FA1-41D2-883F-0016D3CCA427","date":1,"items":[{"path":"/a","moves":[{"from":"/a","to":"/t/a","mark":18446744073709551615}]}]}]"#
        try Data(text.utf8).write(to: log.url)
        log.update(try #require(log.load().first))
        #expect(log.load().first?.items.first?.moves.first?.mark == .max)
    }

    /// Reviewed and ticked, a repository may go.
    @Test func whatWasReviewedGoes() throws {
        let items = { (place: Place) in [self.item(place, "repo", safety: .caution("look")), self.item(place, "checkout", safety: .caution("look"))] }
        let swift = try run(.swift, permanently: true, apps: nobody, items), rust = try run(.rust, permanently: true, apps: nobody, items)
        #expect(rust == swift)
        #expect(!rust.left.contains("repo") && !rust.left.contains("checkout"))
    }

    @Test func anAppInsideKeepsItsFolder() throws {
        let place = try Place()
        defer { place.remove() }
        let app = RunningApp(name: "Files", bundleID: "x.files", pid: 3, bundlePath: place.path("app/node_modules/Files.app"))
        let outcome = Cleaner.clean([item(place, "app/node_modules")], permanently: true,
                                    apps: AppInventory(running: [app], installed: []), protected: [], cancel: CancelFlag(),
                                    engine: .rust) { _, _ in }
        #expect(outcome.first?.succeeded == false)
        #expect(FileManager.default.fileExists(atPath: place.path("app/node_modules/a.js")))
    }

    @Test func aCancelledCleanupStops() throws {
        let place = try Place()
        defer { place.remove() }
        let cancel = CancelFlag()
        cancel.set()
        let outcomes = Cleaner.clean([item(place, "big")], permanently: true, apps: nobody, protected: [], cancel: cancel,
                                     engine: .rust) { _, _ in }
        #expect(outcomes.isEmpty)
        #expect(FileManager.default.fileExists(atPath: place.path("big/a")))
    }
}
