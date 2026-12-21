import Darwin
import Foundation

/// Discovers storage left behind by AI coding agents (Claude, T3 Code, Codex,
/// Cursor, Gemini/Antigravity, Grok, Cloud Code) and local agent VMs
/// (AgentHarness): caches, runaway task logs, superseded databases, old CLI
/// versions, per-project transcripts and VM rollback copies.
enum AgentStorage {
    /// Minimum size for general agent caches and directories.
    static let minimumBytes: Int64 = 50 << 20
    /// Minimum size for per-project transcripts and runaway log folders.
    static let sessionFloor: Int64 = 100 << 20
    /// Minimum size for old CLI versions and leftover `.old` binaries.
    static let oldBinaryFloor: Int64 = 20 << 20

    static func results(
        _ db: IndexDB,
        home: String = NSHomeDirectory(),
        minimumBytes: Int64 = minimumBytes,
        sessionFloor: Int64 = sessionFloor
    ) -> [ScanResult] {
        func lookup(_ display: String) -> DirRow? {
            let indexed = Paths.onVolume(display)
            guard let found = (try? db.locate(indexed))?.last, found.path == indexed, found.row.err == 0 else { return nil }
            return found.row
        }
        func children(_ display: String) -> [DirRow] {
            guard let row = lookup(display) else { return [] }
            return (try? db.children(of: row.id)) ?? []
        }

        var found: [ScanResult] = []
        func addDir(_ name: String, _ path: String, category: Category, action: CleanAction, floor: Int64 = minimumBytes) {
            guard let row = lookup(path), row.total >= floor else { return }
            found.append(ScanResult(
                target: Target(name: name, path: path, category: category, action: action),
                bytes: row.total, newest: row.newest
            ))
        }
        func addFile(_ name: String, _ path: String, category: Category, action: CleanAction = .remove, floor: Int64 = minimumBytes) {
            var st = stat()
            guard lstat(path, &st) == 0, st.st_mode & S_IFMT == S_IFREG else { return }
            let bytes = Int64(st.st_blocks) * 512
            guard bytes >= floor else { return }
            found.append(ScanResult(
                target: Target(name: name, path: path, category: category, action: action, isDirectory: false),
                bytes: bytes, newest: Int64(st.st_mtimespec.tv_sec)
            ))
        }

        // MARK: Claude Desktop & Claude Code
        addDir("Claude Desktop cache", "\(home)/Library/Application Support/Claude/Cache.noindex",
               category: .caches, action: .remove)
        addDir("Claude Linux VM image", "\(home)/Library/Application Support/Claude/vm_bundles",
               category: .developer, action: .remove)
        addDir("Claude scratch workspaces", "\(home)/Library/Application Support/Claude/scratch-workspaces",
               category: .developer, action: .remove)
        addDir("Claude Desktop Code sessions", "\(home)/Library/Application Support/Claude/claude-code-sessions",
               category: .developer, action: .remove)
        addDir("Claude Code runtime copies", "\(home)/Library/Application Support/Claude/claude-code-fixed",
               category: .developer, action: .remove)
        addElectronPartitionCaches(root: "\(home)/Library/Application Support/Claude/Partitions", appName: "Claude",
                                   lookup: lookup, children: children, minimumBytes: minimumBytes, into: &found)

        for project in children("\(home)/.claude/projects") where project.total >= sessionFloor && project.err == 0 {
            let label = readableProjectSlug(project.name)
            found.append(ScanResult(
                target: Target(name: "Claude Code transcripts (\(label))",
                               path: "\(home)/.claude/projects/\(project.name)",
                               category: .developer, action: .remove),
                bytes: project.total, newest: project.newest
            ))
        }

        // MARK: T3 Code
        addDir("T3 Code caches", "\(home)/.t3/caches", category: .caches, action: .contents)
        addDir("T3 Code logs", "\(home)/.t3/userdata/logs", category: .caches, action: .contents)
        addDir("T3 Code web cache", "\(home)/Library/Application Support/t3code-v2/Cache", category: .caches, action: .remove)
        addDir("T3 Code script cache", "\(home)/Library/Application Support/t3code-v2/Code Cache", category: .caches, action: .remove)
        addElectronPartitionCaches(root: "\(home)/Library/Application Support/t3code-v2/Partitions", appName: "T3 Code",
                                   lookup: lookup, children: children, minimumBytes: minimumBytes, into: &found)

        for snap in children("\(home)/.t3/recovery") where snap.total >= minimumBytes && snap.err == 0 {
            found.append(ScanResult(
                target: Target(name: "T3 Code recovery snapshot (\(snap.name))",
                               path: "\(home)/.t3/recovery/\(snap.name)",
                               category: .developer, action: .remove),
                bytes: snap.total, newest: snap.newest
            ))
        }

        // Superseded T3 Code v1 database beside active v2 database.
        let t3V1 = "\(home)/.t3/userdata/state.sqlite"
        let t3V2 = "\(home)/.t3/userdata/statev2.sqlite"
        if FileManager.default.fileExists(atPath: t3V2) {
            addFile("T3 Code legacy v1 database", t3V1, category: .developer)
        }

        // Runaway `.system_generated` task/step logs under T3 Code's Antigravity provider.
        let t3Antigravity = "\(home)/.t3/userdata/providers/antigravity"
        for account in children(t3Antigravity) where account.err == 0 {
            let brainRoot = "\(t3Antigravity)/\(account.name)/antigravity-acp/brain"
            for conv in children(brainRoot) where conv.total >= sessionFloor && conv.err == 0 {
                let sysGen = "\(brainRoot)/\(conv.name)/.system_generated"
                if let row = lookup(sysGen), row.total >= sessionFloor {
                    let shortID = String(conv.name.prefix(8))
                    found.append(ScanResult(
                        target: Target(name: "T3 Code agent logs (\(shortID))", path: sysGen,
                                       category: .developer, action: .remove),
                        bytes: row.total, newest: row.newest
                    ))
                }
            }
        }

        // MARK: Codex
        addDir("Codex archived sessions", "\(home)/.codex/archived_sessions", category: .developer, action: .remove)
        addDir("Codex session transcripts", "\(home)/.codex/sessions", category: .developer, action: .remove)
        addDir("Codex downloaded packages", "\(home)/.codex/packages", category: .developer, action: .remove)

        // MARK: Cursor
        addDir("Cursor plugin cache", "\(home)/.cursor/plugins/cache", category: .caches, action: .remove)
        for project in children("\(home)/.cursor/projects") where project.total >= sessionFloor && project.err == 0 {
            let label = readableProjectSlug(project.name)
            found.append(ScanResult(
                target: Target(name: "Cursor agent history (\(label))",
                               path: "\(home)/.cursor/projects/\(project.name)",
                               category: .developer, action: .remove),
                bytes: project.total, newest: project.newest
            ))
        }

        // MARK: Gemini / Antigravity CLI
        let geminiBrain = "\(home)/.gemini/antigravity-cli/brain"
        for conv in children(geminiBrain) where conv.total >= sessionFloor && conv.err == 0 {
            let sysGen = "\(geminiBrain)/\(conv.name)/.system_generated"
            if let row = lookup(sysGen), row.total >= sessionFloor {
                let shortID = String(conv.name.prefix(8))
                found.append(ScanResult(
                    target: Target(name: "Antigravity CLI logs (\(shortID))", path: sysGen,
                                   category: .developer, action: .remove),
                    bytes: row.total, newest: row.newest
                ))
            }
        }

        // MARK: Grok
        addDir("Grok CLI downloads", "\(home)/.grok/downloads", category: .caches, action: .remove)
        addDir("Grok marketplace cache", "\(home)/.grok/marketplace-cache", category: .caches, action: .remove)
        addDir("Grok daemon sessions", "\(home)/.grok/agent-host-daemon/sessions", category: .developer, action: .remove)
        addDir("Grok sessions", "\(home)/.grok/sessions", category: .developer, action: .remove)

        // MARK: Cloud Code
        addDir("Cloud Code LSP logs", "\(home)/Library/Application Support/cloud-code/duet-ai-lsp/logs",
               category: .caches, action: .remove)

        // MARK: Older versioned CLI binaries & `.old` leftovers
        let binaryFloor = min(minimumBytes, oldBinaryFloor)
        addOlderVersions(in: "\(home)/.local/share/claude/versions", label: "Old Claude Code binary",
                         lookup: lookup, children: children, floor: binaryFloor, into: &found)
        addOlderVersions(in: "\(home)/.local/share/cursor-agent/versions", label: "Old Cursor Agent binary",
                         lookup: lookup, children: children, floor: binaryFloor, into: &found)
        addOlderVersions(in: "\(home)/Library/Application Support/cloud-code/bin/versions", label: "Old Cloud Code binary",
                         lookup: lookup, children: children, floor: binaryFloor, into: &found)

        let localBin = "\(home)/.local/bin"
        for entry in (try? FileManager.default.contentsOfDirectory(atPath: localBin)) ?? [] where entry.hasSuffix(".old") {
            addFile("Old CLI binary: \(entry)", "\(localBin)/\(entry)", category: .caches, floor: binaryFloor)
        }

        // MARK: AgentHarness cache & VM rollback/staging copies
        addDir("AgentHarness cache", "\(home)/Library/Application Support/AgentHarness/cache",
               category: .caches, action: .remove)
        let harnessVM = "\(home)/Library/Application Support/AgentHarness/vm"
        for entry in (try? FileManager.default.contentsOfDirectory(atPath: harnessVM)) ?? [] {
            if entry.contains("-before-update") {
                addFile("AgentHarness pre-update VM backup (\(entry))", "\(harnessVM)/\(entry)", category: .developer)
            } else if entry.hasSuffix(".plugin-install") {
                addFile("AgentHarness staging VM image (\(entry))", "\(harnessVM)/\(entry)", category: .developer)
            }
        }

        return found
    }

    private static func addElectronPartitionCaches(
        root: String, appName: String,
        lookup: (String) -> DirRow?, children: (String) -> [DirRow],
        minimumBytes: Int64, into found: inout [ScanResult]
    ) {
        let subCaches = ["Cache", "Cache.noindex", "Code Cache", "GPUCache",
                         "Service Worker/CacheStorage", "Shared Dictionary/cache"]
        for partition in children(root) where partition.total >= minimumBytes && partition.err == 0 {
            let pPath = root + "/" + partition.name
            for sub in subCaches {
                let path = pPath + "/" + sub
                if let row = lookup(path), row.total >= minimumBytes {
                    found.append(ScanResult(
                        target: Target(name: "\(appName) preview \(sub.lowercased())", path: path,
                                       category: .caches, action: .remove),
                        bytes: row.total, newest: row.newest
                    ))
                }
            }
        }
    }

    /// Finds older semver version folders or files beside a newer sibling.
    private static func addOlderVersions(
        in folder: String, label: String,
        lookup: (String) -> DirRow?, children: (String) -> [DirRow],
        floor: Int64, into found: inout [ScanResult]
    ) {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: folder)) ?? []
        guard names.count >= 2 else { return }
        for name in names where VersionedFolder.newer(than: name, among: names) != nil {
            let path = folder + "/" + name
            if let row = lookup(path), row.total >= floor {
                found.append(ScanResult(
                    target: Target(name: "\(label) (\(name))", path: path, category: .caches, action: .remove),
                    bytes: row.total, newest: row.newest
                ))
            } else {
                var st = stat()
                if lstat(path, &st) == 0, st.st_mode & S_IFMT == S_IFREG {
                    let bytes = Int64(st.st_blocks) * 512
                    if bytes >= floor {
                        found.append(ScanResult(
                            target: Target(name: "\(label) (\(name))", path: path, category: .caches,
                                           action: .remove, isDirectory: false),
                            bytes: bytes, newest: Int64(st.st_mtimespec.tv_sec)
                        ))
                    }
                }
            }
        }
    }

    /// "-Users-mamad-projects-mamad-pixevel-com" → "pixevel-com".
    static func readableProjectSlug(_ name: String) -> String {
        let parts = name.split(separator: "-").map(String.init)
        if let idx = parts.lastIndex(where: { $0 == "projects" || $0 == "repos" || $0 == "src" }), idx + 1 < parts.count {
            let tail = parts[(idx + 1)...]
            if tail.count >= 2 { return tail.dropFirst().joined(separator: "-") }
            return tail.joined(separator: "-")
        }
        return parts.suffix(2).joined(separator: "-")
    }
}
