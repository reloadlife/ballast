import Foundation

/// Reads `docker system df` (when a Docker/OrbStack/Colima daemon is running)
/// to break out Buildx build cache and unused images separately from volumes,
/// and finds large Git LFS local object caches (`git lfs prune`).
enum DockerCleaner {
    struct Usage: Sendable, Equatable {
        let type: String
        let sizeBytes: Int64
        let reclaimableBytes: Int64
        let totalCount: Int
        let activeCount: Int
    }

    static let minimumBytes: Int64 = 50 << 20

    /// Parses newline-delimited JSON from `docker system df --format '{{json .}}'`.
    static func parseSystemDF(_ output: String) -> [Usage] {
        struct Row: Decodable {
            let type: String
            let size: String?
            let reclaimable: String?
            let totalCount: String?
            let active: String?
            enum CodingKeys: String, CodingKey {
                case type = "Type"
                case size = "Size"
                case reclaimable = "Reclaimable"
                case totalCount = "TotalCount"
                case active = "Active"
            }
        }
        let decoder = JSONDecoder()
        return output.split(whereSeparator: \.isNewline).compactMap { line in
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard trimmed.hasPrefix("{"), let data = trimmed.data(using: .utf8),
                  let row = try? decoder.decode(Row.self, from: data) else { return nil }
            let size = parseDockerSize(row.size ?? "") ?? 0
            let reclaimable = parseDockerSize(row.reclaimable ?? "") ?? 0
            return Usage(
                type: row.type,
                sizeBytes: size,
                reclaimableBytes: reclaimable,
                totalCount: Int(row.totalCount ?? "") ?? 0,
                activeCount: Int(row.active ?? "") ?? 0
            )
        }
    }

    /// Parses Docker size text like `"4.2GB (78%)"`, `"812.5MB"`, `"12.3kB"`, `"0B"`.
    static func parseDockerSize(_ raw: String) -> Int64? {
        let primary = raw.split(separator: "(").first.map { String($0).trimmingCharacters(in: .whitespaces) } ?? ""
        guard !primary.isEmpty else { return nil }
        let upper = primary.uppercased()
        let units: [(String, Double)] = [
            ("TIB", Double(1 << 40)), ("GIB", Double(1 << 30)), ("MIB", Double(1 << 20)), ("KIB", Double(1 << 10)),
            ("TB", 1e12), ("GB", 1e9), ("MB", 1e6), ("KB", 1e3), ("B", 1),
        ]
        guard let (unit, scale) = units.first(where: { upper.hasSuffix($0.0) }),
              let number = Double(upper.dropLast(unit.count).trimmingCharacters(in: .whitespaces)),
              number >= 0 else { return nil }
        return Int64((number * scale).rounded())
    }

    /// True when the active Docker context targets a local Unix socket (not
    /// a remote `ssh://` or `tcp://` engine).
    static func isLocalContext(timeout: Duration = .seconds(5)) -> Bool {
        let path = CommandEnvironment.path()
        guard let docker = CommandEnvironment.locate("docker", path: path) else { return true }
        guard let result = try? CommandRunner.runSync(
            docker, ["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"],
            timeout: timeout, environment: CommandEnvironment.tools(path: path)
        ), result.succeeded else { return true }
        return isLocalEndpoint(result.output)
    }

    static func isLocalEndpoint(_ output: String) -> Bool {
        let host = output.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return host.isEmpty || host.hasPrefix("unix://")
    }

    /// Queries the live Docker daemon with a short timeout; returns empty if
    /// Docker/OrbStack isn't installed, isn't running, or targets a remote host.
    static func liveUsage(timeout: Duration = .seconds(5)) -> [Usage] {
        let path = CommandEnvironment.path()
        guard let docker = CommandEnvironment.locate("docker", path: path) else { return [] }
        guard isLocalContext(timeout: timeout) else { return [] }
        guard let result = try? CommandRunner.runSync(
            docker, ["system", "df", "--format", "{{json .}}"],
            timeout: timeout, environment: CommandEnvironment.tools(path: path)
        ), result.succeeded else { return [] }
        return parseSystemDF(result.output)
    }

    /// Converts `docker system df` rows into Ballast suggestions. Never prunes volumes.
    static func results(
        usage: [Usage],
        home: String = NSHomeDirectory(),
        minimumBytes: Int64 = minimumBytes
    ) -> [ScanResult] {
        let fm = FileManager.default
        let buildxPath = fm.fileExists(atPath: "\(home)/.docker/buildx") ? "\(home)/.docker/buildx" : "\(home)/.docker"
        let runtimePath = [
            "\(home)/Library/Group Containers/HUAQ24HBR6.dev.orbstack",
            "\(home)/Library/Containers/com.docker.docker",
            "\(home)/.colima",
            "\(home)/Library/Application Support/rancher-desktop/lima",
            "\(home)/.docker",
        ].first { fm.fileExists(atPath: $0) } ?? "\(home)/.docker"

        var found: [ScanResult] = []
        for item in usage {
            switch item.type.lowercased() {
            case "build cache":
                let bytes = max(item.reclaimableBytes, item.sizeBytes)
                guard bytes >= minimumBytes else { continue }
                found.append(ScanResult(
                    target: Target(name: "Docker & Buildx build cache", path: buildxPath,
                                   category: .caches, action: .command(Catalog.dockerBuilderPrune)),
                    bytes: bytes
                ))
            case "images":
                guard item.reclaimableBytes >= minimumBytes else { continue }
                let unusedPath = runtimePath == buildxPath ? "\(home)/.docker/unused-images" : runtimePath + "/unused-images"
                found.append(ScanResult(
                    target: Target(name: "Docker unused images", path: unusedPath,
                                   category: .developer, action: .command(Catalog.dockerImagePrune)),
                    bytes: item.reclaimableBytes
                ))
            default:
                continue
            }
        }
        return found
    }

    /// Finds Git repositories with large `.git/lfs/objects` caches that can be
    /// safely trimmed with `git lfs prune`.
    static func gitLFSResults(_ db: IndexDB, minimumBytes: Int64 = minimumBytes) -> [ScanResult] {
        guard let lfsRows = try? db.rows(named: ["lfs"]) else { return [] }
        var found: [ScanResult] = []
        for lfs in lfsRows where lfs.err == 0 && lfs.total >= minimumBytes {
            guard let gitID = lfs.parent, let gitRow = try? db.row(gitID), gitRow.name == ".git",
                  let repoID = gitRow.parent, let repoRow = try? db.row(repoID),
                  let objects = try? db.child(of: lfs.id, named: "objects"),
                  objects.err == 0, objects.total >= minimumBytes,
                  let objectsPath = try? db.path(of: objects.id),
                  let repoPath = try? db.path(of: repoID) else { continue }
            let displayRepo = Paths.display(repoPath)
            let displayObjects = Paths.display(objectsPath)
            found.append(ScanResult(
                target: Target(name: "Git LFS cache (\(repoRow.name))", path: displayObjects,
                               category: .developer, action: .command("git -C \(Catalog.shellQuote(displayRepo)) lfs prune --verify-remote")),
                bytes: objects.total, newest: objects.newest
            ))
        }
        return found
    }
}
