import BallastCore
import Foundation

/// The command line for people and agents: `Ballast status`, `list`,
/// `folder`, `explain`, `scan`, `clean`, `undo`, and `mcp`, which serves the
/// same commands as tools.
///
/// What it may clean is narrower than what the app may: only what Ballast
/// lists itself and calls safe, only to the Trash, and only once told to
/// (`--yes`). What needs a look, an app quit, a tool's own command or a
/// permanent delete is listed with its reason and left to the app.
enum AgentCommands {
    static let names = ["status", "list", "folder", "explain", "scan", "clean", "undo", "mcp", "help"]

    static let help = """
    Usage: Ballast <command> [options]

      status                    Free space, what's safe to clean, how old the index is
      list [--min MB] [--limit N]
                                What can be cleaned, largest first, with a verdict for each
      folder [PATH] [--limit N] What fills a folder (your home folder if left out)
      explain PATH              What a path is, and whether removing it is safe
      scan [--full]             Bring the index up to date (needs Full Disk Access)
      clean PATH… [--yes]       Move items from the list to the Trash; without --yes, a preview
      clean --safe [--yes]      The same for everything that's safe
      undo                      Put the last cleanup made here back from the Trash
      mcp                       Serve these as tools over MCP (stdio)

    Add --json for output a program can read.
    """

    struct Failure: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    // MARK: Arguments

    struct Options: Equatable {
        var paths: [String] = []
        var json = false, yes = false, safe = false, full = false
        var min: Int64 = 0
        var limit: Int?

        init(_ arguments: [String]) throws {
            var rest = arguments[...]
            func number(_ flag: String) throws -> Int {
                guard let text = rest.popFirst(), let value = Int(text), value >= 0 else {
                    throw Failure(message: "\(flag) needs a number.")
                }
                return value
            }
            while let argument = rest.popFirst() {
                switch argument {
                case "--json": json = true
                case "--yes": yes = true
                case "--safe": safe = true
                case "--full": full = true
                case "--min": min = Int64(Swift.min(try number(argument), 1_000_000_000)) * 1_000_000
                case "--limit": limit = try number(argument)
                case "--":
                    paths += rest.map(Self.absolute)
                    return
                case let flag where flag.hasPrefix("-"): throw Failure(message: "Unknown option \(flag). See `Ballast help`.")
                default: paths.append(Self.absolute(argument))
                }
            }
        }

        private static func absolute(_ path: String) -> String {
            // Not Foundation's standardizing: it may turn /private/tmp into
            // /tmp, and then nothing on the list matches.
            let full = (path as NSString).expandingTildeInPath
            let parts = ((full.hasPrefix("/") ? full : FileManager.default.currentDirectoryPath + "/" + full) as NSString).pathComponents
            var kept: [String] = []
            for part in parts where part != "/" && part != "." {
                if part == ".." { _ = kept.popLast() } else { kept.append(part) }
            }
            return "/" + kept.joined(separator: "/")
        }
    }

    // MARK: Answers

    struct Status: Encodable {
        let disk: String
        let freeBytes, totalBytes, safeToCleanBytes: Int64
        let free, total, safeToClean: String
        /// Nil before the first scan.
        let scannedAt: Date?
        let fills: [Part]
        let fullDiskAccess: Bool

        struct Part: Encodable { let name: String; let bytes: Int64; let size: String }
    }

    struct Item: Encodable, Equatable {
        let name, path: String
        let bytes: Int64
        let size, category, verdict, reason, action: String
        /// `clean` accepts it. Everything else is for the person, in the app.
        let canClean: Bool
        let freesAtLeast, freesUpTo: Int64?
        let lastChanged: Date?

        init(_ result: ScanResult, _ item: PlanItem) {
            name = item.name
            path = item.path
            bytes = item.bytes
            size = item.bytes.bytes
            category = result.target.category.rawValue
            verdict = item.safety.level.word
            reason = item.safety.reason
            action = item.action.summary(for: item.path)
            canClean = AgentCommands.canClean(result, item)
            freesAtLeast = item.reclaim.atLeast
            freesUpTo = item.reclaim.upTo
            let changed = max(result.newest, result.projectNewest)
            lastChanged = changed > 0 ? Date(timeIntervalSince1970: TimeInterval(changed)) : nil
        }
    }

    struct List: Encodable { let scannedAt: Date?; let found: Int; let items: [Item] }

    struct Folder: Encodable {
        let path: String
        let bytes: Int64
        let size: String
        let scannedAt: Date?
        let folders, largeFiles: [Entry]

        struct Entry: Encodable { let path: String; let bytes: Int64; let size: String; let lastChanged: Date? }
    }

    struct Explanation: Encodable {
        let path: String
        let exists: Bool
        let bytes: Int64?
        let size: String?
        let whatItIs, kind, whenRemoved, guidance: String?
        let verdict, reason: String
        /// `clean` accepts it: it's on the list, and safe.
        let canClean: Bool
    }

    struct Scan: Encodable { let freeBytes: Int64; let free: String; let seconds: Int }

    struct Clean: Encodable {
        struct Line: Encodable, Equatable { let path: String; var bytes: Int64?; var size: String?; var note: String? }
        let preview: Bool
        let bytes: Int64
        let size: String
        /// Moved to the Trash, or what would be.
        let items: [Line]
        let refused: [Line]
        let next: String
    }

    struct Undo: Encodable { let restored: [String]; let problems: [String] }

    // MARK: Rules

    /// The app's own "safe" list, minus what can't come back from the Trash.
    static func canClean(_ result: ScanResult, _ item: PlanItem) -> Bool {
        result.isBulkSelectable && item.safety.level == .safe && !item.action.isAlwaysPermanent
    }

    /// Splits what was asked for into what may go and what may not, with the
    /// reason. Nested items go with the one around them.
    static func pick(_ paths: [String], from list: [(ScanResult, PlanItem)]) -> (items: [PlanItem], refused: [Clean.Line]) {
        let byPath = Dictionary(list.map { ($0.1.path, $0) }, uniquingKeysWith: { first, _ in first })
        var chosen: [ScanResult] = []
        var refused: [Clean.Line] = []
        for path in paths where !chosen.contains(where: { $0.target.path == path }) {
            guard let (result, item) = byPath[path] else {
                refused.append(.init(path: path, note: "Not on Ballast's list. Only what `list` shows can be cleaned here."))
                continue
            }
            guard canClean(result, item) else {
                let why = item.safety.level == .safe ? "\(item.action.summary(for: path)): can't be undone, so it's done in the app." : item.safety.reason
                refused.append(.init(path: path, bytes: item.bytes, size: item.bytes.bytes, note: why))
                continue
            }
            chosen.append(result)
        }
        let kept = StatusSnapshot.safeSuggestions(chosen) { byPath[$0.target.path]?.1 }
        return (kept.compactMap { byPath[$0.target.path]?.1 }, refused)
    }

    // MARK: Commands

    @MainActor
    static func main(_ arguments: [String]) -> Int32 {
        let command = arguments[0]
        let wantsJSON = arguments.contains("--json")
        do {
            if command == "help" { print(help); return 0 }
            if command == "mcp" { MCPServer.serve(); return 0 }
            let options = try Options(Array(arguments.dropFirst()))
            switch command {
            case "status": try show(status(), options) { status in
                print("\(status.disk): \(status.free) free of \(status.total)")
                print("\(status.safeToClean) safe to clean. \(age(status.scannedAt))")
                for part in status.fills { print("  \(pad(part.size))  \(part.name)") }
            }
            case "list": try show(list(options), options) { list in
                for item in list.items {
                    print("\(pad(item.size))  \(item.canClean ? "safe " : "app  ")  \(item.path)")
                    if !item.canClean { print("            \(item.verdict == "safe" ? item.action : item.reason)") }
                }
                print("\(list.items.count) of \(list.found) shown. \"safe\" can go with `clean`; \"app\" needs you, in Ballast. \(age(list.scannedAt))")
            }
            case "folder": try show(folder(options), options) { folder in
                print("\(folder.path): \(folder.size). \(age(folder.scannedAt))")
                for entry in folder.folders + folder.largeFiles { print("  \(pad(entry.size))  \(entry.path)") }
            }
            case "explain": try show(explain(options), options) { it in
                print("\(it.path)\(it.size.map { ": \($0)" } ?? "")")
                for line in [it.whatItIs, it.whenRemoved, it.guidance].compactMap(\.self) { print(line) }
                print("Verdict: \(it.verdict). \(it.reason)")
                if !it.canClean { print("Not something `clean` takes: anything here is yours to do, in Ballast.") }
            }
            case "scan": try show(scan(options), options) { print("Done in \($0.seconds)s. \($0.free) free.") }
            case "clean": try show(clean(options), options) { result in
                for item in result.items { print("\(pad(item.size ?? ""))  \(item.path)\(item.note.map { " (\($0))" } ?? "")") }
                for item in result.refused { print("  refused    \(item.path): \(item.note ?? "")") }
                print("\(result.preview ? "Would move" : "Moved") \(result.size) to the Trash. \(result.next)")
            }
            case "undo": try show(undo(), options) { result in
                for path in result.restored { print("put back  \(path)") }
                for problem in result.problems { print(problem) }
            }
            default: throw Failure(message: "Unknown command \(command). See `Ballast help`.")
            }
            return 0
        } catch {
            if wantsJSON, let data = try? encoder.encode(["error": error.localizedDescription]) {
                print(String(decoding: data, as: UTF8.self))
            } else {
                FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
            }
            return 1
        }
    }

    private static func status() throws -> Status {
        guard let volume = Volume.capacity else { throw Failure(message: "Couldn't read the disk's free space.") }
        let saved = StatusSnapshot.load()
        let safe = saved?.scannedAt == nil ? 0 : saved?.safeToClean ?? 0
        return Status(disk: Paths.volumeName, freeBytes: volume.free, totalBytes: volume.total, safeToCleanBytes: safe,
                      free: volume.free.bytes, total: volume.total.bytes, safeToClean: safe.bytes, scannedAt: saved?.scannedAt,
                      fills: (saved?.segments ?? []).map { .init(name: $0.kind.title, bytes: $0.bytes, size: $0.bytes.bytes) },
                      fullDiskAccess: Access.hasFullDiskAccess)
    }

    private static func index() throws -> IndexDB {
        guard FileManager.default.fileExists(atPath: Paths.index), let db = try? IndexDB(path: Paths.index, mode: .read) else {
            throw Failure(message: "This disk hasn't been measured yet. Open Ballast once, or run `Ballast scan` with Full Disk Access.")
        }
        return db
    }

    /// Everything the Clean Up page would list from the index, with the
    /// verdict it has right now.
    @MainActor
    private static func suggestions(_ db: IndexDB) -> [(ScanResult, PlanItem)] {
        let preferences = Preferences.load()
        let apps = AppInventory.current()
        return IndexReader.cleanup(db, staleMonths: preferences.staleMonths, artifacts: ArtifactScanner.scan(db)).compactMap { result in
            PlanItem.assess(result, apps: apps, protected: preferences.protectedFolders).map { (result, $0) }
        }
    }

    @MainActor
    private static func list(_ options: Options) throws -> List {
        let db = try index()
        let all = suggestions(db).filter { $0.1.bytes >= options.min }.sorted { $0.1.bytes > $1.1.bytes }
        return List(scannedAt: IndexReader.overview(db)?.scannedAt, found: all.count,
                    items: all.prefix(options.limit ?? 50).map { Item($0.0, $0.1) })
    }

    private static func folder(_ options: Options) throws -> Folder {
        let db = try index()
        let path = Paths.display(options.paths.first ?? NSHomeDirectory())
        let volumePath = Paths.onVolume(path)
        guard let found = try db.locate(volumePath).last, found.path == volumePath else {
            throw Failure(message: "\(path) isn't a folder in Ballast's index. It may be new, a file, or excluded in Settings.")
        }
        func date(_ seconds: Int64) -> Date? { seconds > 0 ? Date(timeIntervalSince1970: TimeInterval(seconds)) : nil }
        let base = path == "/" ? "" : path
        let limit = options.limit ?? 20
        let children = try db.children(of: found.row.id).prefix(limit)
        let files = IndexReader.hasLargeFiles(db) ? try db.largeFiles(in: found.row.id) : []
        return Folder(path: path, bytes: found.row.total, size: found.row.total.bytes, scannedAt: IndexReader.overview(db)?.scannedAt,
                      folders: children.map { .init(path: base + "/" + $0.name, bytes: $0.total, size: $0.total.bytes, lastChanged: date($0.newest)) },
                      largeFiles: files.prefix(limit).map {
                          let file = LargeFile(row: $0, path: base + "/" + $0.file.name)
                          return .init(path: file.path, bytes: file.bytes, size: file.bytes.bytes, lastChanged: date(file.modified))
                      })
    }

    @MainActor
    private static func explain(_ options: Options) throws -> Explanation {
        guard let path = options.paths.first else { throw Failure(message: "explain needs a path.") }
        var st = stat()
        let exists = lstat(path, &st) == 0
        let isDirectory = exists && st.st_mode & S_IFMT == S_IFDIR
        let known = Knowledge.explanation(path: path)
        let safety = SafetyCheck.assess(path, isDirectory: isDirectory, apps: AppInventory.current(),
                                        protected: Preferences.load().protectedFolders)
        var bytes: Int64? = exists && !isDirectory ? Int64(st.st_blocks) * 512 : nil
        var listed: (ScanResult, PlanItem)?
        if let db = try? index() {
            if isDirectory, let found = try? db.locate(Paths.onVolume(path)).last, found.path == Paths.onVolume(path) {
                bytes = found.row.total
            }
            listed = suggestions(db).first { $0.1.path == path }
        }
        // On the list, its verdict there counts: it knows how it would be cleaned.
        let verdict = listed?.1.safety ?? safety
        return Explanation(path: path, exists: exists, bytes: bytes, size: bytes?.bytes, whatItIs: known?.title, kind: known?.kindTitle,
                           whenRemoved: known?.whenRemoved, guidance: known?.guidance, verdict: verdict.level.word, reason: verdict.reason,
                           canClean: listed.map { canClean($0.0, $0.1) } ?? false)
    }

    /// Shared with `--index`: an update, or a full scan when asked for, or
    /// when needed if `mayScan`.
    @MainActor
    static func updateIndex(full: Bool, mayScan: Bool = true, report: @escaping StatusHandler) throws {
        // Run from a terminal, macOS checks the terminal's access, not Ballast's:
        // every protected folder would read as empty and replace good sizes.
        guard Access.hasFullDiskAccess else {
            throw Failure(message: "Ballast needs Full Disk Access here, or protected folders would be indexed as empty. Grant it to the terminal or agent that runs this, or leave scanning to the app, which updates on its own while it's open.")
        }
        do {
            if full {
                try ScanEngine.fullScan(report: report, cancel: CancelFlag())
            } else {
                try ScanEngine.update(report: report, cancel: CancelFlag())
            }
        } catch let failure as ScanEngine.Failure {
            guard case .needsFullScan = failure else { throw failure }
            // An agent waiting for seconds shouldn't be left hanging for minutes.
            guard mayScan else { throw Failure(message: "The whole disk has to be read again, which takes minutes. Run `scan --full` (update_index with full), or open Ballast and let it scan.") }
            try ScanEngine.fullScan(report: report, cancel: CancelFlag())
        }
        StatusSnapshot.rebuild()
        // Today's folder sizes, for "what grew"; the app's session copy is left alone.
        if let db = try? IndexDB(path: Paths.index, mode: .read) {
            try? GrowthStore().record(IndexReader.growthSizes(db), newSession: false)
        }
        StatusSnapshot.waitForWidgetReload()
    }

    @MainActor
    private static func scan(_ options: Options) throws -> Scan {
        let start = Date.now
        try updateIndex(full: options.full, mayScan: false) { _ in }
        let free = Volume.freeBytes
        return Scan(freeBytes: free, free: free.bytes, seconds: Int(Date.now.timeIntervalSince(start)))
    }

    @MainActor
    private static func clean(_ options: Options) throws -> Clean {
        guard options.safe != !options.paths.isEmpty else {
            throw Failure(message: "clean needs paths from `list`, or --safe for everything that's safe (not both).")
        }
        let db = try index()
        let list = suggestions(db)
        let paths = options.safe ? list.filter { canClean($0.0, $0.1) }.map(\.1.path) : options.paths
        let (items, refused) = pick(paths, from: list)
        func answer(_ lines: [Clean.Line], refused: [Clean.Line], preview: Bool, next: String) -> Clean {
            let bytes = lines.reduce(0) { $0 + ($1.bytes ?? 0) }
            return Clean(preview: preview, bytes: bytes, size: bytes.bytes, items: lines, refused: refused, next: next)
        }
        guard options.yes else {
            return answer(items.map { .init(path: $0.path, bytes: $0.bytes, size: $0.bytes.bytes) }, refused: refused, preview: true,
                          next: "Nothing was changed. Run it again with --yes to do it.")
        }
        // Never beside an auto-clean, or another of these.
        guard let outcomes = try FileLock.tryLock(AutoClean.runLock, { try run(items) }) else { throw AutoClean.Busy() }
        StatusSnapshot.rebuild()
        StatusSnapshot.waitForWidgetReload()
        return answer(outcomes.filter(\.succeeded).map { .init(path: $0.item.path, bytes: $0.item.bytes, size: $0.item.bytes.bytes, note: $0.note) },
                      refused: refused + outcomes.filter { !$0.succeeded }.map { .init(path: $0.item.path, note: $0.error) }, preview: false,
                      next: outcomes.contains(where: \.succeeded)
                          ? "The space comes back once the Trash is emptied; until then `undo` (put_back) returns everything."
                          : "Nothing was moved.")
    }

    @MainActor
    private static func run(_ items: [PlanItem]) throws -> [CleanOutcome] {
        var outcomes: [CleanOutcome] = []
        var record: CleanupRecord?
        for item in items {
            // Apps can open while a long list is cleaned: look again for each.
            // The list of open apps only changes when the run loop turns.
            RunLoop.main.run(until: .now)
            outcomes += Cleaner.clean([item], permanently: false, apps: AppInventory.current(), cancel: CancelFlag()) { _, _ in }
            // Logged after every item, so a run stopped halfway can be put back.
            guard var next = CleanupRecord(outcomes: outcomes, permanent: false) else { continue }
            next.agent = true
            if let record { (next.id, next.date) = (record.id, record.date) }
            TrashLog.standard.update(next)
            guard TrashLog.standard.load().contains(where: { $0.id == next.id && $0.items.count == next.items.count }) else {
                throw Failure(message: "\(item.path) was moved to the Trash, but that couldn't be logged, so undo won't know about it. Stopped there; put it back in Finder if you need it.")
            }
            record = next
        }
        // Without Full Disk Access, what macOS hid in a folder that was only
        // partly emptied (it has a note then) would be indexed as gone, and
        // so would the Trash; the app catches up on both from the change log.
        let full = Access.hasFullDiskAccess
        var touched = outcomes.filter { $0.succeeded && (full || $0.item.action == .remove || $0.note == nil) }.map(\.item.path)
        if full, !touched.isEmpty { touched.append(NSHomeDirectory() + "/.Trash") }
        ScanEngine.remeasure(touched, volumes: []) { _ in }
        return outcomes
    }

    @MainActor
    private static func undo() throws -> Undo {
        // Only what was cleaned here: a person's own cleanups are theirs to undo.
        guard var record = TrashLog.standard.load().last(where: { $0.agent && $0.canPutBack }) else {
            throw Failure(message: "No cleanup made from the command line or by an agent is left in the Trash.")
        }
        let result = PutBack.run(&record)
        TrashLog.standard.update(record)
        if !result.restored.isEmpty {
            // The items themselves, not the folders around them: those may
            // hold things this process can't read.
            let trash = Access.hasFullDiskAccess ? [NSHomeDirectory() + "/.Trash"] : []
            ScanEngine.remeasure(result.restored.map(\.from) + trash, volumes: []) { _ in }
            StatusSnapshot.rebuild()
            StatusSnapshot.waitForWidgetReload()
        }
        return Undo(restored: result.restored.map(\.from), problems: result.problems)
    }

    // MARK: Output

    static var encoder: JSONEncoder {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        encoder.dateEncodingStrategy = .iso8601
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return encoder
    }

    private static func show<Answer: Encodable>(_ answer: Answer, _ options: Options, text: (Answer) -> Void) throws {
        if options.json { print(String(decoding: try encoder.encode(answer), as: UTF8.self)) } else { text(answer) }
    }

    private static func pad(_ size: String) -> String { String(repeating: " ", count: max(10 - size.count, 0)) + size }

    private static func age(_ date: Date?) -> String {
        date.map { "Scanned \($0.formatted(.relative(presentation: .numeric)))." } ?? "Not scanned yet."
    }
}

extension Safety.Level {
    /// The verdict in a word a program can match on.
    var word: String {
        switch self {
        case .safe: "safe"
        case .quitFirst: "quit_app_first"
        case .caution: "check_first"
        case .blocked: "blocked"
        }
    }
}
