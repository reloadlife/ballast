import CBallast
import Foundation
import os

/// Verdicts and cleaning. While both engines exist, neither can allow what
/// the other refuses.
extension RustEngine {
    /// The Rust rules for one moment: these apps, these protected folders.
    final class Rules: @unchecked Sendable {
        struct Facts: Encodable, Equatable {
            struct App: Encodable, Equatable {
                let name, id: String
                var pid: Int32?
                var path: String?
            }

            let home: String
            let temporary: String
            let protected: [String]
            let running: [App]
            let installed: [App]

            init(apps: AppInventory, protected: [String], temporaryDirectory: String) {
                home = NSHomeDirectory()
                temporary = temporaryDirectory
                self.protected = protected
                running = apps.running.map { App(name: $0.name, id: $0.bundleID, pid: $0.pid, path: $0.bundlePath) }
                installed = apps.installed.map { App(name: $0.name, id: $0.bundleID) }
            }
        }

        private let facts: Facts
        /// Nil when the library couldn't take the facts: everything's blocked.
        private let handle: OpaquePointer?

        private init(_ facts: Facts) {
            self.facts = facts
            var handle: OpaquePointer?
            do {
                try call { ballast_rules_new(try json(facts), &handle, $0) }
            } catch {
                ScanEngine.log.error("The Rust rules didn't start: \(error.localizedDescription, privacy: .public)")
            }
            self.handle = handle
        }

        deinit { ballast_rules_free(handle) }

        /// The last few, newest first: a list of paths is judged with the
        /// same apps, and canRemove(_:) with none.
        private static let recent = OSAllocatedUnfairLock(initialState: [Rules]())

        static func of(apps: AppInventory, protected: [String], temporaryDirectory: String) -> Rules {
            let facts = Facts(apps: apps, protected: protected, temporaryDirectory: temporaryDirectory)
            if let known = recent.withLock({ $0.first { $0.facts == facts } }) { return known }
            let made = Rules(facts)
            recent.withLock { $0 = [made] + $0.prefix(3) }
            return made
        }

        func assess(_ path: String, isDirectory: Bool) -> Safety {
            verdict { ballast_assess(handle, path, isDirectory, $0, $1) }
        }

        func assess(_ path: String, action: CleanAction) -> Safety {
            verdict { ballast_assess_action(handle, path, try json(ActionJSON(action)), $0, $1) }
        }

        /// No answer is a no.
        private func verdict(
            _ body: (UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>, UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>) throws -> Int32
        ) -> Safety {
            do {
                return try ask(VerdictJSON.self, body).safety
            } catch {
                return .blocked("Ballast couldn't check this: \(error.localizedDescription)")
            }
        }
    }

    private struct VerdictJSON: Decodable {
        struct App: Decodable {
            let name, id, path: String
            let pid: Int32
        }

        let level, reason: String
        let app: App?

        var safety: Safety {
            Safety(level: Safety.Level(engineName: level), reason: reason,
                   app: app.map { RunningApp(name: $0.name, bundleID: $0.id, pid: $0.pid, bundlePath: $0.path) })
        }
    }

    /// `CleanAction` as the library reads and writes it.
    struct ActionJSON: Codable {
        let type: String
        var command: String?
        var owners: [String]?
        var requiresReview: Bool?
        var bundleId: String?
        var data: [String]?

        init(_ action: CleanAction) {
            switch action {
            case .remove: type = "remove"
            case .contents: type = "contents"
            case .emptyTrash: type = "emptyTrash"
            case .command(let command): (type, self.command) = ("command", command)
            case .vacuum(let owners, let requiresReview):
                (type, self.owners, self.requiresReview) = ("vacuum", owners, requiresReview)
            case .uninstall(let bundleID, let data): (type, bundleId, self.data) = ("uninstall", bundleID, data)
            }
        }

        /// Nil for one this version doesn't know.
        var action: CleanAction? {
            switch type {
            case "remove": .remove
            case "contents": .contents
            case "emptyTrash": .emptyTrash
            case "command": command.map(CleanAction.command)
            case "vacuum": .vacuum(owners: owners ?? [], requiresReview: requiresReview ?? true)
            case "uninstall": bundleId.map { .uninstall(bundleID: $0, data: data ?? []) }
            default: nil
            }
        }
    }

    // MARK: Disagreements

    /// The stricter verdict. Any difference is a bug in one of the engines,
    /// so it's logged, and written to the file `BALLAST_DISAGREEMENTS` names.
    static func reconcile(_ swift: Safety, _ rust: Safety, about path: String) -> Safety {
        if let difference = difference(swift, rust) {
            ScanEngine.log.fault("Engines disagree about \(path, privacy: .private): \(difference, privacy: .private)")
            if let file = ProcessInfo.processInfo.environment["BALLAST_DISAGREEMENTS"] {
                disagreements.withLock { _ in
                    let line = Data("\(path): \(difference)\n".utf8)
                    if let handle = FileHandle(forWritingAtPath: file) {
                        defer { try? handle.close() }
                        _ = try? handle.seekToEnd()
                        try? handle.write(contentsOf: line)
                    } else {
                        _ = FileManager.default.createFile(atPath: file, contents: line)
                    }
                }
            }
        }
        return swift.stricter(rust)
    }

    private static let disagreements = OSAllocatedUnfairLock(initialState: ())

    /// Reasons only the Rust rules have. The Swift engine stays as it is
    /// until it's gone; these make things stricter, never looser.
    static let onlyInRust = [
        "Your IDE's Local History", "Holds an IDE's Local History",
        "Logs. Most can go, but some programs, chats above all", "Removing pieces of an app breaks it",
        ": a command in ~/.local/bin starts ",
        // The Rust engine's own command, which asks about more files.
        "Runs `git lfs prune`: removes old local copies",
    ]

    /// How two verdicts differ, or nil. One of `onlyInRust` is meant to,
    /// as long as it isn't laxer.
    static func difference(_ swift: Safety, _ rust: Safety) -> String? {
        if onlyInRust.contains(where: rust.reason.contains), swift.stricter(rust).level == rust.level { return nil }
        if swift.level == rust.level, swift.reason == rust.reason, swift.app?.bundleID == rust.app?.bundleID { return nil }
        return "Swift says \(swift.level) (\(swift.reason)), Rust says \(rust.level) (\(rust.reason))"
    }

    // MARK: Cleaning

    private struct ItemJSON: Encodable {
        let name, path: String
        let bytes: Int64
        let action: ActionJSON
        let isDirectory: Bool
        let level, reason: String
        let included: Bool
    }

    private struct OptionsJSON: Encodable {
        let permanently: Bool
        let kept, roots: [String]
        let library, staging: String
        let stagingThreshold: Int64
        let waitSeconds: Double
        let lookAgain: Bool
        let log: Log?

        struct Log: Encodable { let path, origin: String }
    }

    private struct AnswerJSON: Decodable {
        let outcomes: [OutcomeJSON]
        let record: String?
        let problem: String?
    }

    private struct OutcomeJSON: Decodable {
        struct Move: Decodable { let from, to: String }
        let item: Int
        let error, note: String?
        let moves: [Move]
    }

    /// What the library asks back during a cleanup.
    private final class Overseer {
        let next: (Int) -> Void
        /// Outcomes so far: what went to the Trash is known even if the
        /// engine fails later.
        var finished: [OutcomeJSON] = []
        /// Item (or nil for a path of its own), path, is a folder, and
        /// whether protected folders count.
        let judge: (Int?, String, Bool, Bool) -> Safety

        init(next: @escaping (Int) -> Void, judge: @escaping (Int?, String, Bool, Bool) -> Safety) {
            self.next = next
            self.judge = judge
        }
    }

    /// `Cleaner.clean`, done by the Rust engine. The Swift rules are asked
    /// before each item and before each thing inside a folder being emptied.
    /// With `log` it's logged while it happens, and open apps are looked for
    /// again before each item.
    static func clean(
        _ items: [PlanItem], permanently: Bool, apps: AppInventory, protected: [String], kept: [String],
        locations: AppLocations, stagingThreshold: Int64, stagingRoot: String, temporaryDirectory: String,
        log: (TrashLog, Cleaner.Origin)?, settings: SharedSettings<Preferences> = Preferences.shared, cancel: CancelFlag,
        progress: (Int, PlanItem) -> Void
    ) -> Cleaner.Logged {
        // Every way to clean comes through here.
        if let problem = settings.problem {
            return Cleaner.Logged(outcomes: items.filter(\.isReady).map { CleanOutcome(item: $0, error: problem) }, problem: problem)
        }
        func judge(_ index: Int?, _ path: String, _ isDirectory: Bool, _ mindsProtection: Bool) -> Safety {
            guard let index else {
                return SafetyCheck.assess(path, isDirectory: isDirectory, apps: apps, protected: mindsProtection ? protected : [],
                                          temporaryDirectory: temporaryDirectory, engine: .swift)
            }
            let item = items[index]
            if case .uninstall(let bundleID, let data) = item.action {
                return SafetyCheck.uninstall(item.path, bundleID: bundleID, data: data, apps: apps, protected: protected,
                                             locations: locations)
            }
            return PlanItem.assess(name: item.name, path: item.path, bytes: item.bytes, action: item.action,
                                   isDirectory: item.isDirectory, apps: apps, protected: protected,
                                   temporaryDirectory: temporaryDirectory, engine: .swift).safety
        }

        func outcomes(_ list: [OutcomeJSON]) -> [CleanOutcome] {
            list.map { outcome in
                CleanOutcome(item: items[outcome.item], error: outcome.error, note: outcome.note,
                             moves: outcome.moves.map { TrashMove(from: $0.from, to: $0.to) })
            }
        }

        func record(_ id: String?) -> CleanupRecord? {
            guard let log, let id = id.flatMap(UUID.init(uuidString:)) else { return nil }
            return log.0.load().last { $0.id == id }
        }

        var finished: [OutcomeJSON] = []
        do {
            let options = OptionsJSON(permanently: permanently, kept: kept, roots: locations.roots, library: locations.library,
                                      staging: stagingRoot, stagingThreshold: stagingThreshold, waitSeconds: 10,
                                      lookAgain: log != nil, log: log.map { .init(path: $0.0.url.path, origin: $0.1.rawValue) })
            let list = items.map {
                ItemJSON(name: $0.name, path: $0.path, bytes: $0.bytes, action: ActionJSON($0.action), isDirectory: $0.isDirectory,
                         level: $0.safety.level.engineName, reason: $0.safety.reason, included: $0.included)
            }
            // The library is done with both once the call returns.
            let answer = try withoutActuallyEscaping(progress) { progress in
                let overseer = Overseer(next: { progress($0, items[$0]) }, judge: judge)
                defer { finished = overseer.finished }
                var cleaning = BallastCleaning(
                    context: Unmanaged.passUnretained(overseer).toOpaque(),
                    next: { context, item in
                        guard let context else { return }
                        Unmanaged<Overseer>.fromOpaque(context).takeUnretainedValue().next(Int(item))
                    },
                    finished: { context, outcome in
                        guard let context, let outcome,
                              let outcome = try? JSONDecoder().decode(OutcomeJSON.self, from: Data(String(cString: outcome).utf8))
                        else { return }
                        Unmanaged<Overseer>.fromOpaque(context).takeUnretainedValue().finished.append(outcome)
                    },
                    judge: { context, item, path, isDirectory, mindsProtection, verdict in
                        guard let context, let path else { return }
                        let overseer = Unmanaged<Overseer>.fromOpaque(context).takeUnretainedValue()
                        let safety = overseer.judge(item < 0 ? nil : Int(item), String(cString: path), isDirectory, mindsProtection)
                        ballast_verdict_set(verdict, Int32(safety.level.rawValue), safety.reason)
                    },
                    cancel: cancel.rust.handle)
                return try withExtendedLifetime((overseer, cancel)) {
                    try ask(AnswerJSON.self) {
                        ballast_clean(try json(Rules.Facts(apps: apps, protected: protected, temporaryDirectory: temporaryDirectory)),
                                      try json(list), try json(options), &cleaning, $0, $1)
                    }
                }
            }
            return Cleaner.Logged(outcomes: outcomes(answer.outcomes), record: record(answer.record), problem: answer.problem)
        } catch {
            ScanEngine.log.error("Cleaning with the Rust engine failed: \(error.localizedDescription, privacy: .public)")
            let left = items.indices.filter { index in items[index].isReady && !finished.contains { $0.item == index } }
            let all = outcomes(finished) + left.map { CleanOutcome(item: items[$0], error: error.localizedDescription) }
            return Cleaner.Logged(outcomes: all, problem: error.localizedDescription)
        }
    }
}

extension RustEngine {
    /// `PutBack.run`, by the engine that knows what it put there.
    static func putBack(_ id: UUID, in log: TrashLog) -> PutBack.Result {
        struct Answer: Decodable {
            let restored: [OutcomeJSON.Move]
            let problems: [String]
        }
        do {
            let answer = try ask(Answer.self) { ballast_put_back(log.url.path, id.uuidString, $0, $1) }
            return PutBack.Result(restored: answer.restored.map { TrashMove(from: $0.from, to: $0.to, restored: true) },
                                  problems: answer.problems)
        } catch {
            return PutBack.Result(problems: [error.localizedDescription])
        }
    }
}

extension Safety.Level {
    /// The name the library uses. A word it doesn't know blocks.
    init(engineName: String) {
        self = switch engineName {
        case "safe": .safe
        case "quitFirst": .quitFirst
        case "caution": .caution
        default: .blocked
        }
    }

    var engineName: String {
        switch self {
        case .safe: "safe"
        case .quitFirst: "quitFirst"
        case .caution: "caution"
        case .blocked: "blocked"
        }
    }
}
