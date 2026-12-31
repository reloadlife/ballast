import Foundation

/// A repository, or a folder with build output that isn't in one, with
/// everything in it that a build makes again.
struct Project: Identifiable, Sendable {
    /// Display path of its root.
    let path: String
    let isRepository: Bool
    /// Its build folders, largest first; those in its linked worktrees too.
    let folders: [ScanResult]
    /// Linked worktrees Git has registered, the main one left out.
    let worktrees: Int
    /// Last change anywhere in it, or the last commit, checkout or staging.
    let changed: Date?

    var id: String { path }
    var name: String { (path as NSString).lastPathComponent }
    var reclaim: Reclaim { .total(folders.map(\.reclaim)) }

    /// Nothing has changed in it for `days`. Unknown isn't idle.
    func isIdle(days: Int, now: Date = .now) -> Bool {
        changed.map { now.timeIntervalSince($0) > Double(days) * 86_400 } ?? false
    }
}

enum Projects {
    /// What `.git` is inside a folder.
    enum GitLink: Equatable, Sendable {
        case folder
        /// A linked worktree or submodule: a file that says where the
        /// repository is ("gitdir: …").
        case file(String)
    }

    enum Sort: String, CaseIterable, Identifiable {
        case reclaim = "What comes back", changed = "Longest unused", name = "Name"
        var id: Self { self }
    }

    /// One project per root. Repositories without build output come along,
    /// so their worktrees can still be reached.
    static func group(_ results: [ScanResult], repositories: [String],
                      worktrees: (String) -> Int, lastActivity: (String) -> Date?,
                      git: @escaping (String) -> GitLink?) -> [Project] {
        var links: [String: GitLink?] = [:]
        func link(_ folder: String) -> GitLink? {
            if let known = links[folder] { return known }
            let found = git(folder)
            links[folder] = .some(found)
            return found
        }
        var folders: [String: [ScanResult]] = [:]
        var isRepository: [String: Bool] = [:]
        for result in results {
            let holder = holder(of: result)
            let root = root(of: holder, git: link)
            folders[root ?? holder, default: []].append(result)
            isRepository[root ?? holder] = root != nil
        }
        for path in repositories where folders[path] == nil {
            // A linked worktree picked by hand belongs to its repository.
            guard link(path) == .folder else { continue }
            folders[path] = []
            isRepository[path] = true
        }
        return folders.map { path, results in
            let isRepository = isRepository[path] ?? false
            let newest = results.map(\.projectNewest).max().flatMap { $0 > 0 ? Date(timeIntervalSince1970: TimeInterval($0)) : nil }
            return Project(path: path, isRepository: isRepository, folders: results.sorted { $0.reclaim.most > $1.reclaim.most },
                           worktrees: isRepository ? worktrees(path) : 0,
                           changed: [newest, isRepository ? lastActivity(path) : nil].compactMap { $0 }.max())
        }
    }

    /// The same, reading the disk.
    static func onDisk(_ results: [ScanResult], repositories: [String]) -> [Project] {
        group(results, repositories: repositories, worktrees: { root in
            (try? FileManager.default.contentsOfDirectory(atPath: root + "/.git/worktrees"))?.count { !$0.hasPrefix(".") } ?? 0
        }, lastActivity: { root in
            let date = GitWorktrees.lastActivity(root)
            return date == .distantPast ? nil : date
        }, git: link)
    }

    static func sorted(_ projects: [Project], by sort: Sort) -> [Project] {
        projects.sorted { a, b in
            switch sort {
            case .reclaim:
                // What surely comes back leads; shared folders come after.
                let (x, y) = (a.reclaim, b.reclaim)
                if x.certain != y.certain { return x.certain > y.certain }
                if x.most != y.most { return x.most > y.most }
            case .changed:
                if a.changed != b.changed { return (a.changed ?? .distantFuture) < (b.changed ?? .distantFuture) }
            case .name: break
            }
            let order = a.name.localizedStandardCompare(b.name)
            return order == .orderedSame ? a.path < b.path : order == .orderedAscending
        }
    }

    /// The folder that holds a build folder: "app" for "app/node_modules".
    private static func holder(of result: ScanResult) -> String {
        var folder = result.target.path
        for _ in 0..<(result.kind?.depth ?? 1) { folder = (folder as NSString).deletingLastPathComponent }
        return folder
    }

    /// The nearest repository around `folder`, itself included. A linked
    /// worktree leads to the repository it belongs to, a submodule to the
    /// one it's in. A home folder kept in Git doesn't swallow everything.
    static func root(of folder: String, home: String = NSHomeDirectory(), git: (String) -> GitLink?) -> String? {
        var folder = folder
        while folder.count > 1, folder != home {
            switch git(folder) {
            case .folder: return folder
            case .file(let text):
                guard let range = text.range(of: "gitdir:") else { return folder }
                let target = text[range.upperBound...].trimmingCharacters(in: .whitespacesAndNewlines)
                // Worked out here: Foundation would also respell /private/var.
                var parts = target.hasPrefix("/") ? [] : folder.split(separator: "/")
                for part in target.split(separator: "/") where part != "." {
                    if part == ".." { _ = parts.popLast() } else { parts.append(part) }
                }
                let path = Paths.display("/" + parts.joined(separator: "/"))
                if let inside = path.range(of: "/.git/", options: .backwards) { return String(path[..<inside.lowerBound]) }
                // A bare repository's worktree stands for itself.
                return folder
            case nil: folder = (folder as NSString).deletingLastPathComponent
            }
        }
        return nil
    }

    private static func link(_ folder: String) -> GitLink? {
        let path = folder + "/.git"
        var info = stat()
        guard lstat(path, &info) == 0 else { return nil }
        guard info.st_mode & S_IFMT == S_IFREG else { return .folder }
        // One short line; anything big isn't Git's.
        guard info.st_size < 4_096, let text = try? String(contentsOfFile: path, encoding: .utf8) else { return nil }
        return .file(text)
    }
}
