import AppKit
import BallastCore
import CoreServices
import Darwin
import Foundation
import os
import Security

enum Paths {
    /// The writable APFS data volume. /Users, /Applications, /Library and /opt
    /// are firmlinks into it, so walking it (not "/") counts everything once.
    static let volumeRoot = "/System/Volumes/Data"
    static let supportDir = NSHomeDirectory() + "/Library/Application Support/Ballast"
    static let index = supportDir + "/index.sqlite"
    /// Folder sizes over time; outside the index, which a full scan replaces.
    static let growth = supportDir + "/growth.sqlite"
    /// Persistent system telemetry samples and culprit spike events.
    static let monitorHistory = supportDir + "/monitor-history.sqlite"
    /// Where the background auto-clean run writes its log.
    static let logsDir = NSHomeDirectory() + "/Library/Logs/Ballast"
    /// Other volumes' indexes, one folder per volume UUID. The startup
    /// disk's index stays at `index`, where the CLI and widget read it.
    static let volumesDir = supportDir + "/volumes"

    /// "…/volumes/<UUID>", or nil when `uuid` isn't a UUID: it becomes a
    /// folder name, so nothing else may get through.
    static func volumeDir(_ uuid: String, in directory: String = volumesDir) -> String? {
        guard let canonical = UUID(uuidString: uuid)?.uuidString else { return nil }
        return directory + "/" + canonical
    }

    static func volumeIndex(_ uuid: String, in directory: String = volumesDir) -> String? {
        volumeDir(uuid, in: directory).map { $0 + "/index.sqlite" }
    }

    /// "/System/Volumes/Data/Users/x" → "/Users/x"
    static func display(_ path: String) -> String {
        if path == volumeRoot { return "/" }
        return path.hasPrefix(volumeRoot + "/") ? String(path.dropFirst(volumeRoot.count)) : path
    }

    /// Foundation may abbreviate /private/var back to /var after resolving
    /// symlinks. Keep one spelling for index lookups and safety boundaries.
    static func canonical(_ path: String) -> String {
        let resolved = display(URL(fileURLWithPath: path).resolvingSymlinksInPath().path)
        for alias in ["/var", "/tmp", "/etc"] where resolved == alias || resolved.hasPrefix(alias + "/") {
            return "/private" + resolved
        }
        return resolved
    }

    /// "/Users/x" → "/System/Volumes/Data/Users/x"
    static func onVolume(_ path: String) -> String {
        if path == volumeRoot || path.hasPrefix(volumeRoot + "/") { return path }
        return path == "/" ? volumeRoot : volumeRoot + path
    }

    static var volumeName: String { DiskCapacity.volumeName }
}

enum Volume {
    static var device: dev_t {
        var st = stat()
        lstat(Paths.volumeRoot, &st)
        return st.st_dev
    }

    /// Changes when the volume's FSEvents history is reset; stored event IDs
    /// are only meaningful while this stays the same.
    static var eventsUUID: String? { eventsUUID(device) }

    /// The FSEvents store of any volume. ExFAT and FAT volumes get a new
    /// one each time they're mounted; APFS and Mac OS Extended keep theirs.
    static func eventsUUID(_ device: dev_t) -> String? {
        guard let uuid = FSEventsCopyUUIDForDevice(device) else { return nil }
        return CFUUIDCreateString(nil, uuid) as String
    }

    /// Free space the way the Overview and Finder count it; the widget reads
    /// the same figure through the same code.
    static var capacity: (free: Int64, total: Int64)? { DiskCapacity.current }

    static var freeBytes: Int64 { capacity?.free ?? 0 }
}

enum Access {
    /// TCC.db is readable only by processes with Full Disk Access.
    static var hasFullDiskAccess: Bool {
        let fd = open("/Library/Application Support/com.apple.TCC/TCC.db", O_RDONLY)
        guard fd >= 0 else { return false }
        close(fd)
        return true
    }

    @MainActor
    static func openFullDiskAccessSettings() {
        NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")!)
    }

    /// How this running copy of Ballast is code-signed. Ad-hoc signatures
    /// change their CDHash on every build, causing macOS TCC to invalidate
    /// Full Disk Access and other grants after each update.
    enum CodeSignature: Equatable, Sendable {
        case developerID(teamID: String)
        case development(teamID: String)
        case adHoc
        case unsigned

        var preservesPermissionsAcrossUpdates: Bool {
            switch self {
            case .developerID, .development: true
            case .adHoc, .unsigned: false
            }
        }

        var label: String {
            switch self {
            case .developerID(let team): "Developer ID (\(team))"
            case .development(let team): "Apple Development (\(team))"
            case .adHoc: "Ad-hoc (resets permissions on update)"
            case .unsigned: "Unsigned"
            }
        }
    }

    static var codeSignature: CodeSignature {
        var code: SecCode?
        guard SecCodeCopySelf([], &code) == errSecSuccess, let selfCode = code else { return .unsigned }
        var staticCode: SecStaticCode?
        guard SecCodeCopyStaticCode(selfCode, [], &staticCode) == errSecSuccess, let sc = staticCode else { return .unsigned }
        var infoRef: CFDictionary?
        let flags = SecCSFlags(rawValue: kSecCSSigningInformation)
        guard SecCodeCopySigningInformation(sc, flags, &infoRef) == errSecSuccess,
              let info = infoRef as? [String: Any] else { return .unsigned }
        let codeFlags = (info[kSecCodeInfoFlags as String] as? UInt32) ?? 0
        let isAdHoc = (codeFlags & SecCodeSignatureFlags.adhoc.rawValue) != 0
        let teamID = (info[kSecCodeInfoTeamIdentifier as String] as? String) ?? ""
        if isAdHoc || teamID.isEmpty { return .adHoc }
        if let certs = info[kSecCodeInfoCertificates as String] as? [SecCertificate],
           let leaf = certs.first,
           let summary = SecCertificateCopySubjectSummary(leaf) as String?,
           summary.hasPrefix("Developer ID Application") {
            return .developerID(teamID: teamID)
        }
        return .development(teamID: teamID)
    }
}

final class CancelFlag: Sendable {
    private let state = OSAllocatedUnfairLock(initialState: false)
    /// The same flag for the Rust engine, which checks its own.
    let rust = RustEngine.Cancel()
    var isSet: Bool { state.withLock { $0 } }
    func set() {
        state.withLock { $0 = true }
        rust.set()
    }
}

/// Lets progress through a few times a second, from any thread.
final class Throttle: Sendable {
    private let last = OSAllocatedUnfairLock(initialState: UInt64(0))
    private let interval: UInt64

    init(milliseconds: UInt64 = 150) { interval = milliseconds * 1_000_000 }

    func ready() -> Bool {
        let now = DispatchTime.now().uptimeNanoseconds
        return last.withLock { last in
            guard now - last >= interval else { return false }
            last = now
            return true
        }
    }
}
