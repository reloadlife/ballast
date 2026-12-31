import Darwin
import Foundation
import Testing
@testable import Ballast

@Suite struct ReclaimTests {
    private static let size = 4 << 20

    /// A folder with real files, removed afterwards.
    private func withFolder(_ body: (URL) throws -> Void) throws {
        let root = URL(fileURLWithPath: Paths.canonical(NSTemporaryDirectory())).appendingPathComponent("reclaim-\(UUID().uuidString)")
        for name in ["a", "b"] {
            try FileManager.default.createDirectory(at: root.appendingPathComponent(name), withIntermediateDirectories: true)
        }
        defer { try? FileManager.default.removeItem(at: root) }
        try body(root)
    }

    private func write(_ url: URL) throws {
        var data = Data(count: Self.size)
        data.withUnsafeMutableBytes { arc4random_buf($0.baseAddress!, $0.count) }
        try data.write(to: url)
    }

    private func measure(_ urls: URL...) throws -> Int64 {
        try #require(UnsharedStorage.measure(urls.map(\.path)))
    }

    @Test func plainFilesAreUnshared() throws {
        try withFolder { root in
            try write(root.appendingPathComponent("a/one"))
            #expect(try measure(root.appendingPathComponent("a")) >= Self.size)
        }
    }

    /// Bun's node_modules and its cache: neither gives anything back
    /// alone, both together do, and once one is gone the other does.
    @Test func clonesComeBackOnlyTogether() throws {
        try withFolder { root in
            let (a, b) = (root.appendingPathComponent("a"), root.appendingPathComponent("b"))
            try write(a.appendingPathComponent("one"))
            try #require(clonefile(a.path + "/one", b.path + "/one", 0) == 0)
            #expect(try measure(a) == 0)
            #expect(try measure(b) == 0)
            let both = try measure(root)
            #expect(both >= Self.size && both < Self.size * 3 / 2)
            try FileManager.default.removeItem(at: b.appendingPathComponent("one"))
            #expect(try measure(a) >= Self.size)
        }
    }

    @Test func hardLinksComeBackOnlyTogether() throws {
        try withFolder { root in
            let (a, b) = (root.appendingPathComponent("a"), root.appendingPathComponent("b"))
            try write(a.appendingPathComponent("one"))
            try FileManager.default.linkItem(at: a.appendingPathComponent("one"), to: b.appendingPathComponent("two"))
            #expect(try measure(a) == 0)
            let both = try measure(root)
            #expect(both >= Self.size && both < Self.size * 3 / 2)
        }
    }

    @Test func excludedFoldersAreLeftOut() throws {
        try withFolder { root in
            try write(root.appendingPathComponent("a/one"))
            try write(root.appendingPathComponent("b/two"))
            let bytes = try #require(UnsharedStorage.measure([root.path], excluding: [root.path + "/b"]))
            #expect(bytes >= Self.size && bytes < Self.size * 3 / 2)
        }
    }

    @Test func nothingReadableGivesNoFigure() {
        #expect(UnsharedStorage.measure(["/nonexistent-\(UUID().uuidString)"]) == nil)
    }

    @Test func toolsThatClearPartGiveNoFigure() {
        for command in ["brew cleanup -s --prune=all", "pnpm store prune", "uv cache prune", Catalog.dockerPrune,
                        "xcrun simctl delete unavailable", "xcrun simctl runtime delete --unusable",
                        "git -C '/x' lfs prune --verify-remote", "conda clean --all --yes", "something new"] {
            #expect(Reclaim.of("/x", bytes: 100, action: .command(command), store: .none) == .unknown, "\(command)")
        }
        #expect(CleanAction.command("bun pm cache rm").reach == .all(inside: nil))
        #expect(CleanAction.command("npm cache clean --force").reach == .all(inside: "_cacache"))
        #expect(CleanAction.command(Catalog.dockerBuilderPrune).reach == .toolFigure)
        // Every tool in the catalogue has been put in one group or the other.
        #expect(Reclaim.of("/x", bytes: 100, action: .vacuum(owners: []), store: .none).isExact)
    }

    @Test func measurementsAreCappedAndExpire() {
        let store = UnsharedStore(url: nil)
        store.set(500, for: "/x", .remove)
        #expect(Reclaim.of("/x", bytes: 100, action: .remove, store: store) == .exactly(100))
        #expect(Reclaim.of("/x", bytes: 100, action: .contents, store: store).atLeast == nil)
        store.set(10, for: "/x", .remove, date: .now.addingTimeInterval(-UnsharedStore.lifetime - 1))
        #expect(Reclaim.of("/x", bytes: 100, action: .remove, store: store).atLeast == nil)
    }

    @Test func totalsAddOnlyWhatIsCertain() {
        let total = Reclaim.total([.exactly(1_000), Reclaim(atLeast: 0, upTo: 2_300), .unknown, Reclaim(atLeast: nil, upTo: 50)])
        #expect(total == Reclaim(atLeast: 1_000, upTo: 3_350))
        #expect(Reclaim.total([Reclaim]()) == .unknown)
        #expect(Reclaim(atLeast: 985, upTo: 1_000).isExact)
        #expect(Reclaim.total([.unknown]).phrase == nil)
    }

    @Test func aStoppedDockerReadsLikeAPersonWroteIt() {
        let message = Cleaner.failure(Catalog.dockerPrune, status: 1,
            output: "failed to connect to the docker API at unix:///Users/me/.orbstack/run/docker.sock; check if the path is correct")
        #expect(message.hasPrefix("Docker isn't running"))
        #expect(!message.contains("unix://"))
    }

    @Test func aShortfallIsExplained() {
        func report(freed: Int64) -> CleanReport {
            let item = PlanItem(name: "x", path: "/x", bytes: 1_000_000_000, action: .remove, isDirectory: true,
                                safety: .safe(""), included: true, measured: .exactly(1_000_000_000))
            return CleanReport(outcomes: [CleanOutcome(item: item, error: nil)], freed: freed, movedToTrash: 0, record: nil)
        }
        #expect(report(freed: 0).shortfall != nil)
        #expect(report(freed: 990_000_000).shortfall == nil)
    }
}
