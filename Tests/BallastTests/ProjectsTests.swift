import Foundation
import Testing
@testable import Ballast

@Suite struct ProjectsTests {
    private func folder(_ path: String, _ bytes: Int64, newest: Int64 = 0, shared: Bool = false) -> ScanResult {
        var result = ScanResult(target: Target(name: path, path: path, category: .artifacts, action: .remove), bytes: bytes,
                                newest: newest, measured: shared ? Reclaim(atLeast: 0, upTo: bytes) : .exactly(bytes))
        result.kind = .nodeModules
        result.projectNewest = newest
        return result
    }

    @Test func aMonorepoItsWorktreesAndSubmodulesAreOneProject() {
        let links: [String: Projects.GitLink] = [
            "/r/mono": .folder,
            // Outside the repository, and inside it.
            "/r/mono-fix": .file("gitdir: /r/mono/.git/worktrees/mono-fix\n"),
            "/r/mono/.worktrees/a": .file("gitdir: /r/mono/.git/worktrees/a\n"),
            "/r/mono/libs/sub": .file("gitdir: ../../.git/modules/libs/sub\n"),
            "/r/quiet": .folder,
        ]
        let projects = Projects.group([
            folder("/r/mono/node_modules", 10, newest: 100), folder("/r/mono/packages/web/node_modules", 20, newest: 300),
            folder("/r/mono-fix/node_modules", 5), folder("/r/mono/.worktrees/a/node_modules", 6), folder("/r/mono/libs/sub/node_modules", 7),
            folder("/r/loose/node_modules", 9),
        ], repositories: ["/r/mono", "/r/quiet", "/r/mono-fix"], worktrees: { $0 == "/r/mono" ? 2 : 0 },
           lastActivity: { $0 == "/r/quiet" ? Date(timeIntervalSince1970: 50) : nil }) { links[$0] }

        let byPath = Dictionary(uniqueKeysWithValues: projects.map { ($0.path, $0) })
        #expect(Set(byPath.keys) == ["/r/mono", "/r/loose", "/r/quiet"])
        #expect(byPath["/r/mono"]?.folders.map(\.bytes) == [20, 10, 7, 6, 5])
        #expect(byPath["/r/mono"]?.worktrees == 2)
        #expect(byPath["/r/mono"]?.changed == Date(timeIntervalSince1970: 300))
        #expect(byPath["/r/loose"]?.isRepository == false)
        #expect(byPath["/r/quiet"]?.folders.isEmpty == true)
        #expect(byPath["/r/quiet"]?.isIdle(days: 90) == true)
        #expect(byPath["/r/loose"]?.isIdle(days: 90) == false)
    }

    @Test func aHomeFolderInGitDoesNotSwallowEverything() {
        #expect(Projects.root(of: "/Users/x/a", home: "/Users/x") { $0 == "/Users/x" ? .folder : nil } == nil)
    }

    @Test func whatSurelyComesBackLeads() {
        let shared = Project(path: "/a", isRepository: true, folders: [folder("/a/n", 900, shared: true)], worktrees: 0, changed: nil)
        let own = Project(path: "/b", isRepository: true, folders: [folder("/b/n", 100)], worktrees: 0, changed: nil)
        #expect(Projects.sorted([shared, own], by: .reclaim).map(\.path) == ["/b", "/a"])
        #expect(Projects.sorted([own, shared], by: .name).map(\.path) == ["/a", "/b"])
    }

    /// The real reader against real Git: a linked worktree's build folder
    /// belongs to the repository.
    @Test func readsLinkedWorktreesFromDisk() throws {
        let base = FileManager.default.temporaryDirectory.appendingPathComponent("ballast-projects-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: base) }
        let repo = base.appendingPathComponent("repo").path
        try FileManager.default.createDirectory(atPath: repo, withIntermediateDirectories: true)
        _ = try GitWorktrees.git(repo, ["init", "-q"])
        _ = try GitWorktrees.git(repo, ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x"])
        _ = try GitWorktrees.git(repo, ["worktree", "add", "-q", "-b", "side", base.appendingPathComponent("side").path])
        // Git writes the resolved spelling of a temporary path.
        let root = Paths.canonical(base.path)
        let projects = Projects.onDisk([folder(root + "/side/node_modules", 5), folder(root + "/repo/node_modules", 9)], repositories: [])
        #expect(projects.count == 1)
        #expect(projects.first?.worktrees == 1)
        #expect(projects.first?.folders.count == 2)
    }
}
