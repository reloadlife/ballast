import BallastCore
import CBallast
import Foundation
import os
import WidgetKit

/// The `ballast` command: the Rust engine's own, the same one Linux and
/// Windows have, run by this program. The Swift rules are asked about
/// everything it may remove, as in the app.
extension RustEngine {
    enum CommandLine {
        /// Options a command line can start with. Any other belongs to the
        /// app: macOS starts it with some of its own (`-NSDocument…`).
        private static let options: Set = ["--help", "-h", "--version", "-V", "--json"]

        /// Whether these arguments, the program's name first, are the Rust
        /// command's. `engine` says what does a part of the work: with parts
        /// of the Rust engine turned off, the commands Swift has are Swift's.
        static func takes(_ arguments: [String], does engine: (Part) -> Bool = RustEngine.does) -> Bool {
            guard arguments.count >= 2 else { return false }
            let first = arguments[1]
            // The command's own administrator scan says whose file the answer
            // goes in; the app's doesn't.
            if first == AdminScan.flag { return arguments.contains { $0.hasPrefix("--owner=") } }
            if first.hasPrefix("-") { return options.contains(first) }
            return !AgentCommands.names.contains(first) || Part.allCases.allSatisfy(engine)
        }

        /// Runs this process's arguments, and returns the code to exit with.
        static func main() -> Int32 {
            let before = lastPublished()
            let code = ballast_command_line { path, isDirectory, mindsProtection, action, verdict in
                guard let path else { return }
                // Named in full: a C function pointer can't capture `self`.
                let safety = RustEngine.CommandLine.judge(
                    String(cString: path), isDirectory: isDirectory, mindsProtection: mindsProtection,
                    action: action.map { String(cString: $0) })
                ballast_verdict_set(verdict, Int32(safety.level.rawValue), safety.reason)
            }
            // The library can't reach WidgetKit.
            if lastPublished() != before {
                WidgetCenter.shared.reloadAllTimelines()
                StatusSnapshot.waitForWidgetReload()
            }
            return code
        }

        private static func lastPublished() -> Date? {
            (try? FileManager.default.attributesOfItem(atPath: StatusSnapshot.url.path))?[.modificationDate] as? Date
        }

        /// The Swift rules' verdict. `action` is JSON, or nil for removing `path`.
        static func judge(_ path: String, isDirectory: Bool, mindsProtection: Bool, action: String?) -> Safety {
            if let problem = Preferences.shared.problem { return .blocked(problem) }
            guard let apps = apps() else { return .blocked("Ballast couldn't check which apps are open, so it stays.") }
            let protected = Preferences.current.protectedFolders
            guard let action else {
                return SafetyCheck.assess(path, isDirectory: isDirectory, apps: apps, protected: mindsProtection ? protected : [],
                                          engine: .swift)
            }
            guard let action = try? JSONDecoder().decode(ActionJSON.self, from: Data(action.utf8)).action else {
                return .blocked("Ballast's own rules don't know this way of cleaning, so it stays.")
            }
            // Only the verdict counts, so nothing is measured for it.
            return PlanItem.assess(name: (path as NSString).lastPathComponent, path: path, bytes: 0, action: action,
                                   isDirectory: isDirectory, apps: apps, protected: protected, measured: .unknown, engine: .swift).safety
        }

        private static let known = OSAllocatedUnfairLock<(apps: AppInventory, date: Date)?>(initialState: nil)

        /// What's open, at most a second ago: a list asks hundreds of times,
        /// and a cleanup can go on for minutes. The Rust rules look again
        /// before each item themselves. Nil when that isn't known yet and
        /// this isn't the main thread, where AppKit has to be asked.
        private static func apps() -> AppInventory? {
            let last = known.withLock { $0 }
            if let last, Date.now.timeIntervalSince(last.date) < 1 || !Thread.isMainThread { return last.apps }
            guard Thread.isMainThread else { return nil }
            return MainActor.assumeIsolated {
                // Without a turn of the run loop, AppKit's list stays as it
                // was when this process first asked.
                RunLoop.main.run(mode: .default, before: .now)
                let apps = AppInventory.current()
                known.withLock { $0 = (apps, .now) }
                return apps
            }
        }
    }
}
