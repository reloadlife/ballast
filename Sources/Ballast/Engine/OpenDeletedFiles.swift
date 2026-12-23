import AppKit
import Foundation

/// A running process holding deleted (unlinked) files open, which keeps APFS
/// from reclaiming their blocks until the process closes them or quits.
struct OpenDeletedProcess: Identifiable, Sendable, Hashable {
    let pid: pid_t
    let processName: String
    let bytes: Int64
    let fileCount: Int
    var id: pid_t { pid }
}

/// Runs `/usr/sbin/lsof -nP +L1 -F pcnDsik` on demand to find deleted files
/// still consuming disk space, deduplicated by `(device, inode)` and grouped
/// by process. Never force-kills processes.
enum OpenDeletedFiles {
    /// Minimum bytes held open by a process before showing it in System Data.
    static let minimumBytes: Int64 = 50 << 20

    /// Parses `-F pcnDsik` field output from `lsof`.
    static func parse(_ output: String, minimumBytes: Int64 = minimumBytes) -> [OpenDeletedProcess] {
        struct FileKey: Hashable {
            let device: String
            let inode: String
        }
        struct Acc {
            let pid: pid_t
            var name: String
            var bytes: Int64 = 0
            var files: Int = 0
        }

        var currentPID: pid_t?
        var currentCommand = ""
        var fdDevice: String?
        var fdInode: String?
        var fdSize: Int64?
        var fdLinks: Int?
        var seenInodes = Set<FileKey>()
        var byPID: [pid_t: Acc] = [:]

        func flushFD() {
            defer {
                fdDevice = nil
                fdInode = nil
                fdSize = nil
                fdLinks = nil
            }
            guard let pid = currentPID, let size = fdSize, size > 0 else { return }
            if let links = fdLinks, links > 0 { return }
            if let dev = fdDevice, let ino = fdInode, !dev.isEmpty, !ino.isEmpty {
                guard seenInodes.insert(FileKey(device: dev, inode: ino)).inserted else { return }
            }
            var acc = byPID[pid] ?? Acc(pid: pid, name: currentCommand)
            acc.bytes += size
            acc.files += 1
            byPID[pid] = acc
        }

        for rawLine in output.split(whereSeparator: \.isNewline) {
            guard let tag = rawLine.first else { continue }
            let value = String(rawLine.dropFirst())
            switch tag {
            case "p":
                flushFD()
                currentPID = pid_t(value)
                currentCommand = ""
            case "c":
                currentCommand = value
            case "f":
                flushFD()
            case "D":
                fdDevice = value
            case "i":
                fdInode = value
            case "s":
                fdSize = Int64(value)
            case "k":
                fdLinks = Int(value)
            default:
                break
            }
        }
        flushFD()

        return byPID.values
            .filter { $0.bytes >= minimumBytes }
            .map { OpenDeletedProcess(pid: $0.pid, processName: $0.name.isEmpty ? "PID \($0.pid)" : $0.name,
                                      bytes: $0.bytes, fileCount: $0.files) }
            .sorted { ($0.bytes, $1.pid) > ($1.bytes, $0.pid) }
    }

    /// Runs `lsof` on demand with a short timeout; returns empty on error.
    static func scan(timeout: Duration = .seconds(10), minimumBytes: Int64 = minimumBytes) -> [OpenDeletedProcess] {
        guard let result = try? CommandRunner.runSync(
            "/usr/sbin/lsof", ["-nP", "+L1", "-F", "pcnfDsik"],
            timeout: timeout, environment: CommandEnvironment.diagnostics
        ), !result.output.isEmpty else { return [] }
        return parse(result.output, minimumBytes: minimumBytes)
    }

    /// Looks up a running app (regular or menu-bar/accessory) matching `pid`
    /// so the UI can offer Quit, excluding Ballast itself.
    @MainActor
    static func runningApp(for pid: pid_t) -> RunningApp? {
        guard pid != getpid(),
              let app = NSRunningApplication(processIdentifier: pid),
              app.activationPolicy != .prohibited,
              let bundleID = app.bundleIdentifier else { return nil }
        return RunningApp(
            name: app.localizedName ?? bundleID,
            bundleID: bundleID,
            pid: pid,
            bundlePath: app.bundleURL?.path ?? ""
        )
    }
}
