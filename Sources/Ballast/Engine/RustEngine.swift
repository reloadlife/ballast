import CBallast
import Foundation
import SQLite3

/// Which engine does a piece of work: the Rust one, or the Swift one it
/// took over from (docs/rust-core.md).
enum EngineChoice: Sendable {
    case swift, rust

    static func current(_ part: RustEngine.Part) -> EngineChoice {
        RustEngine.does(part) ? .rust : .swift
    }
}

/// The Rust engine, through its C interface: rust/crates/ballast-ffi. Only
/// the RustEngine files touch a C pointer.
enum RustEngine {
    /// What can be left to it by itself, in settings.json: `"rustEngine": ["scan"]`.
    enum Part: String, CaseIterable, Sendable {
        /// Full scans, updates and rescans.
        case scan
        /// Questions about an index, and the suggestion list.
        case reading
        /// Verdicts, where the stricter engine's stands, and cleaning.
        case cleaning
    }

    /// `BALLAST_RUST=scan,…`, `all` or `none`, for tests and trials.
    private static let override: Set<Part>? = ProcessInfo.processInfo.environment["BALLAST_RUST"].map { value in
        value == "all" ? Set(Part.allCases) : Set(value.split(separator: ",").compactMap { Part(rawValue: String($0)) })
    }

    static func does(_ part: Part) -> Bool {
        override?.contains(part) ?? isOn(part, in: Preferences.shared)
    }

    /// On, unless the settings file lists other parts. One that can't be read
    /// still counts when it names the part: what cleans then has to be the
    /// engine that refuses to without settings.
    static func isOn(_ part: Part, in settings: SharedSettings<Preferences>) -> Bool {
        if settings.current.rustEngine.contains(part.rawValue) { return true }
        guard let text = settings.unreadable else { return false }
        return text.range(of: #""rustEngine"\s*:\s*\[[^\]]*"\#(part.rawValue)""#, options: .regularExpression) != nil
    }

    /// Something went wrong in a way the app has no case for.
    struct Failed: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    /// Whether the library and the app call one and the same SQLite. Two
    /// copies in a process can corrupt a database both have open.
    static var sharesSQLite: Bool { ballast_sqlite_version() == sqlite3_libversion() }

    /// A `CancelFlag` as the library sees it.
    final class Cancel: @unchecked Sendable {
        let handle = ballast_cancel_new()
        func set() { ballast_cancel_set(handle) }
        deinit { ballast_cancel_free(handle) }
    }

    // MARK: Scanning

    static func fullScan(_ target: IndexTarget, report: StatusHandler, cancel: CancelFlag, wait: TimeInterval) throws -> Int {
        try withJob(report, cancel, wait) { job in
            var folders: Int64 = 0
            try call { try ballast_full_scan(json(TargetJSON(target)), job, &folders, $0) }
            return Int(folders)
        }
    }

    static func update(_ target: IndexTarget, report: StatusHandler, cancel: CancelFlag, wait: TimeInterval) throws -> Int {
        try withJob(report, cancel, wait) { job in
            var folders: Int64 = 0
            try call { try ballast_update(json(TargetJSON(target)), job, &folders, $0) }
            return Int(folders)
        }
    }

    static func rescan(
        _ paths: [String], target: IndexTarget, title: String, report: StatusHandler, cancel: CancelFlag, wait: TimeInterval
    ) throws {
        try withJob(report, cancel, wait) { job in
            try call { try ballast_rescan(json(TargetJSON(target)), json(paths), title, job, $0) }
        }
    }

    static func graft(_ results: [AdminResult], target: IndexTarget, cancel: CancelFlag, wait: TimeInterval) throws {
        try withJob({ _ in }, cancel, wait) { job in
            try call { try ballast_graft(json(TargetJSON(target)), json(results), job, $0) }
        }
    }

    private struct TargetJSON: Encodable {
        struct Volume: Encodable {
            let id, name, path, format: String
            let isReadOnly, isJournaled, isRemovable: Bool
            let total, free: Int64
        }

        let index, root: String
        let device: Int64
        let excluded: [String]
        let volume: Volume?

        init(_ target: IndexTarget) {
            index = target.index
            root = target.root
            device = Int64(target.device)
            excluded = target.excluded.paths.sorted()
            volume = target.volume.map {
                Volume(id: $0.uuid, name: $0.name, path: $0.path, format: $0.format, isReadOnly: $0.isReadOnly,
                       isJournaled: $0.isJournaled, isRemovable: $0.isRemovable, total: $0.total, free: $0.free)
            }
        }
    }

    // MARK: Calls

    /// Runs one call, and throws what the Swift engine would for its code.
    static func call(_ body: (UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>) throws -> Int32) throws {
        var error: UnsafeMutablePointer<CChar>?
        let code = try body(&error)
        guard code != BALLAST_OK else { return }
        let message = error.map(take) ?? ""
        switch code {
        case BALLAST_CANCELLED: throw CancellationError()
        case BALLAST_NEEDS_FULL_SCAN:
            ScanEngine.log.notice("Full scan needed: \(message, privacy: .public)")
            throw ScanEngine.Failure.needsFullScan(FullScanReason(rawValue: message) ?? .corruptIndex)
        case BALLAST_VOLUME_GONE: throw ScanEngine.Failure.volumeGone(message)
        case BALLAST_BUSY: throw ScanEngine.Failure.busy
        case BALLAST_INDEX_FAILED: throw IndexError(message: message)
        default:
            ScanEngine.log.error("The Rust engine failed (\(code)): \(message, privacy: .public)")
            throw Failed(message: message)
        }
    }

    /// Runs one call that answers in JSON.
    static func ask<Answer: Decodable>(
        _ type: Answer.Type = Answer.self,
        _ body: (UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>, UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>) throws -> Int32
    ) throws -> Answer {
        var answer: UnsafeMutablePointer<CChar>?
        try call { try body(&answer, $0) }
        guard let answer else { throw Failed(message: "The Rust engine gave no answer.") }
        return try JSONDecoder().decode(type, from: Data(take(answer).utf8))
    }

    /// Copies text the library made, and gives it back.
    private static func take(_ text: UnsafeMutablePointer<CChar>) -> String {
        defer { ballast_string_free(text) }
        return String(cString: text)
    }

    static func json(_ value: some Encodable) throws -> String {
        String(decoding: try JSONEncoder().encode(value), as: UTF8.self)
    }

    /// The report behind a C context pointer.
    private final class Listener {
        let report: StatusHandler
        init(_ report: @escaping StatusHandler) { self.report = report }
    }

    private static func withJob<T>(
        _ report: StatusHandler, _ cancel: CancelFlag, _ wait: TimeInterval,
        _ body: (UnsafePointer<BallastJob>) throws -> T
    ) throws -> T {
        // The library is done with both once the call returns.
        try withoutActuallyEscaping(report) { report in
            let listener = Listener(report)
            var job = BallastJob(
                context: Unmanaged.passUnretained(listener).toOpaque(),
                report: { context, progress in
                    guard let context, let progress = progress?.pointee else { return }
                    let walk = progress.is_walking ? WalkProgress(
                        dirs: Int(progress.folders), files: Int(progress.files), bytes: progress.bytes,
                        path: progress.path.map { String(cString: $0) } ?? "") : nil
                    let title = progress.title.map { String(cString: $0) } ?? ""
                    Unmanaged<Listener>.fromOpaque(context).takeUnretainedValue().report(ScanStatus(title: title, walk: walk))
                },
                cancel: cancel.rust.handle, wait_seconds: wait)
            return try withExtendedLifetime((listener, cancel)) { try body(&job) }
        }
    }
}
