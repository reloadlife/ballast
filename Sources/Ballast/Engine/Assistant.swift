import Foundation
import FoundationModels

/// Apple's on-device language model, for two small jobs: turning a plain
/// question into a filter Ballast runs itself, and guessing what a folder
/// Ballast doesn't know is for. Everything stays on this Mac.
///
/// The model never supplies a figure, a verdict or an action. Answers are
/// Ballast's own measurements, and a guess is always labelled as one.
enum Assistant {
    /// False on Macs without Apple Intelligence, or with it off: the
    /// features aren't shown at all.
    static var isAvailable: Bool {
        SystemLanguageModel.default.isAvailable && SystemLanguageModel.default.supportsLocale()
    }

    static func query(for question: String) async throws -> AskQuery {
        let session = LanguageModelSession(instructions: """
            You turn a question about a Mac's storage or speed into a filter. Fill in only what the person says; \
            use 0, any or an empty string for everything else. "Big", "large" and "old" alone are not numbers.
            """)
        let reply = try await session.respond(to: question, generating: AskQuery.self, options: GenerationOptions(temperature: 0))
        return reply.content.grounded(in: question)
    }

    /// One or two sentences, or nil when there's nothing useful to say.
    static func guess(path: String, contents: [String]) async -> String? {
        guard isAvailable else { return nil }
        let session = LanguageModelSession(instructions: """
            You tell someone what a folder on their Mac most likely is: which app or tool made it and what it holds. \
            One or two short, plain sentences. Go by its path and what's inside. If that isn't enough, answer only: Unclear. \
            Don't say whether it can be deleted and don't give instructions.
            """)
        let inside = contents.prefix(25).joined(separator: ", ")
        let prompt = "Folder: \(path)\nInside: \(inside.isEmpty ? "not known" : inside)"
        guard let reply = try? await session.respond(to: prompt, options: GenerationOptions(temperature: 0, maximumResponseTokens: 120)) else { return nil }
        return presentable(reply.content, about: [path] + contents.prefix(25))
    }

    /// Drops any sentence that advises on deleting: that's the verdict's
    /// job, and the model isn't allowed near it. And drops a guess that
    /// names nothing from the folder itself: that one is made up.
    static func presentable(_ text: String, about evidence: [String]) -> String? {
        let banned = ["delet", "remov", "safe", "clean", "trash", "erase"]
        var kept: [String] = []
        text.enumerateSubstrings(in: text.startIndex..., options: .bySentences) { sentence, _, _, _ in
            guard let sentence = sentence?.trimmingCharacters(in: .whitespacesAndNewlines), !sentence.isEmpty else { return }
            let lower = sentence.lowercased()
            if !banned.contains(where: lower.contains) { kept.append(sentence) }
        }
        let result = kept.prefix(2).joined(separator: " ")
        if result.isEmpty || result.lowercased().hasPrefix("unclear") { return nil }
        let known = Set(evidence.flatMap(words)).subtracting(["users", "library", "application", "support", "folder", "files", "data"])
        return known.isDisjoint(with: words(result)) ? nil : result
    }

    private static func words(_ text: String) -> [String] {
        text.lowercased().split { !$0.isLetter && !$0.isNumber }.filter { $0.count > 3 }.map(String.init)
    }
}

/// What someone asked for, as a filter.
@Generable
struct AskQuery: Equatable, Sendable {
    @Generable
    enum Topic: String, CaseIterable, Sendable {
        case files, folders, apps, whatCanBeCleaned, whatGrew, freeSpace, slowMac, security, codeProjects, developerTools
    }

    @Generable
    enum Kind: String, CaseIterable, Sendable {
        case any, video, diskImageOrArchive, virtualMachine
    }

    @Guide(description: """
        What they want to see. files: videos, archives, disk images, documents. folders: a folder they name. apps: Mac apps they don't open. \
        whatCanBeCleaned: they want to free up, clean or delete. whatGrew: what got bigger or filled up recently. \
        freeSpace: how much room is left. slowMac: speed, heat, memory, processor. security: firewall, encryption, drive health. \
        codeProjects: repositories. developerTools: Homebrew, packages, SDKs, simulators, AI models.
        """)
    var topic: Topic
    @Guide(description: "Which kind of file, if they name one")
    var kind: Kind
    @Guide(description: "Smallest size in gigabytes, if they give one, else 0")
    var minimumGigabytes: Double
    @Guide(description: "How many months unused or unchanged, if they give a time (a year is 12), else 0")
    var olderThanMonths: Int
    @Guide(description: "The name of a file, folder or app they mention, else empty")
    var name: String

    /// Models fill gaps with inventions, so a filter only counts when the
    /// question has words for it.
    func grounded(in question: String) -> AskQuery {
        var query = self
        // Only files have kinds.
        if kind != .any { query.topic = .files }
        let words = question.lowercased()
        let hasNumber = words.contains(where: \.isNumber)
        if !["gb", "gig", "mb", "meg", "tb", "tera"].contains(where: words.contains) || minimumGigabytes < 0 { query.minimumGigabytes = 0 }
        if !["month", "year", "week", "day"].contains(where: words.contains) || olderThanMonths < 0 { query.olderThanMonths = 0 }
        if !hasNumber, query.minimumGigabytes > 0, !words.contains("a gig"), !words.contains("one gig") { query.minimumGigabytes = 0 }
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let generic: Set<String> = ["mac", "disk", "video", "videos", "file", "files", "folder", "folders", "app", "apps", "archives", "space"]
        // The whole question isn't a name.
        let isQuestion = name.count > question.count * 3 / 4 && name.contains(" ")
        query.name = !isQuestion && name.count > 1 && words.contains(name.lowercased()) && !generic.contains(name.lowercased()) ? name : ""
        return query
    }
}

/// The answer: Ballast's own rows and figures, and the page with more.
struct AskAnswer: Equatable, Sendable {
    enum Kind: Sendable { case file, folder, app }

    struct Row: Identifiable, Equatable, Sendable {
        let name: String
        let path: String
        let bytes: Int64
        let kind: Kind
        var id: String { path }

        /// A folder from the index, before it's filtered.
        struct Folder: Sendable {
            let name: String
            let path: String
            let bytes: Int64
            let modified: Int64

            init(_ row: DirRow, path: String) {
                self.init(name: row.name, path: path, bytes: row.total, modified: row.newest)
            }

            init(name: String, path: String, bytes: Int64, modified: Int64) {
                self.name = name
                self.path = path
                self.bytes = bytes
                self.modified = modified
            }
        }
    }

    var title: String
    /// The largest that matched; `title` counts all of them.
    var rows: [Row] = []
    var screen: Screen

    static let shown = 6
    /// Named folders looked at; past this the count is "at least".
    static let folderLimit = 2000

    /// Files, folders and apps answer with rows; everything else is a page.
    static func make(_ query: AskQuery, files: LargeFileList, folders: [Row.Folder],
                     apps: [UnusedApp], staleMonths: Int, cleanable: Int64, free: Int64, now: Date = .now) -> AskAnswer {
        var query = query
        let floor = Int64(query.minimumGigabytes * 1_000_000_000)
        // Unused apps were already picked by age, with their own calendar.
        let before = query.olderThanMonths > (query.topic == .apps ? staleMonths : 0)
            ? Calendar.current.date(byAdding: .month, value: -query.olderThanMonths, to: now) : nil
        func fits(_ name: String, _ bytes: Int64, _ date: Date?) -> Bool {
            if bytes < floor { return false }
            if !query.name.isEmpty, !name.localizedCaseInsensitiveContains(query.name) { return false }
            // Without a date there's no telling, so it isn't claimed to be old.
            if let before { return date.map { $0 < before } ?? false }
            return true
        }
        func date(_ seconds: Int64) -> Date? { seconds > 0 ? Date(timeIntervalSince1970: Double(seconds)) : nil }

        switch query.topic {
        case .files:
            guard files.isComplete else {
                return AskAnswer(title: "Large files are listed after the next full scan", screen: .files)
            }
            // Smaller files are only counted in their folder's size.
            query.minimumGigabytes = max(query.minimumGigabytes, Double(LargeFiles.threshold) / 1_000_000_000)
            let kind: FileKind? = switch query.kind {
            case .any: nil
            case .video: .video
            case .diskImageOrArchive: .archive
            case .virtualMachine: .virtualMachine
            }
            let rows = files.files.filter { (kind == nil || $0.kind == kind) && fits($0.name, $0.bytes, date($0.modified)) }
                .map { Row(name: $0.name, path: $0.path, bytes: $0.bytes, kind: .file) }
            let noun = switch query.kind {
            case .any: ("file", "files")
            case .video: ("video", "videos")
            case .diskImageOrArchive: ("disk image or archive", "disk images and archives")
            case .virtualMachine: ("virtual machine file", "virtual machine files")
            }
            return list(rows, noun, query, since: "not changed for", screen: .files)
        case .folders:
            let rows = outermost(folders.filter { fits($0.name, $0.bytes, date($0.modified)) })
                .map { Row(name: $0.name, path: $0.path, bytes: $0.bytes, kind: .folder) }
            return list(rows, ("folder", "folders"), query, since: "not changed for", screen: .disk,
                        atLeast: folders.count >= folderLimit)
        case .apps:
            // Only apps unused for this long are known.
            query.olderThanMonths = max(query.olderThanMonths, staleMonths)
            let rows = apps.filter { fits($0.app.name, $0.bytes, $0.lastUsed ?? .distantPast) }
                .map { Row(name: $0.app.name, path: $0.app.path, bytes: $0.bytes, kind: .app) }
            return list(rows, ("app", "apps"), query, since: "not opened for", screen: .files)
        case .whatCanBeCleaned:
            return AskAnswer(title: cleanable > 0 ? "\(cleanable.bytes) can be cleaned" : "Nothing is ready to clean", screen: .cleanup)
        case .freeSpace: return AskAnswer(title: "\(free.bytes) is free", screen: .disk)
        case .whatGrew: return AskAnswer(title: "Growth shows which folders got bigger, and when", screen: .growth)
        case .slowMac: return AskAnswer(title: "Performance shows what's using this Mac right now", screen: .performance)
        case .security: return AskAnswer(title: "Health has this Mac's drive and security checks", screen: .health)
        case .codeProjects: return AskAnswer(title: "Projects lists your repositories and their build folders", screen: .projects)
        case .developerTools: return AskAnswer(title: "Tools lists Homebrew packages and developer tools", screen: .tools)
        }
    }

    private static func list(_ rows: [Row], _ noun: (one: String, many: String), _ query: AskQuery, since: String, screen: Screen, atLeast: Bool = false) -> AskAnswer {
        let sorted = rows.sorted { $0.bytes > $1.bytes }
        var title = sorted.isEmpty ? "No \(noun.many)" : (atLeast ? "At least " : "") + "\(sorted.count.formatted()) \(sorted.count == 1 ? noun.one : noun.many)"
        if !query.name.isEmpty { title += " named “\(query.name)”" }
        if query.minimumGigabytes > 0 { title += " of \(Int64(query.minimumGigabytes * 1_000_000_000).bytes) or more" }
        if query.olderThanMonths > 0 { title += ", \(since) \(query.olderThanMonths) month\(query.olderThanMonths == 1 ? "" : "s")" }
        if sorted.count > 1 { title += ", \(sorted.reduce(0) { $0 + $1.bytes }.bytes) together" }
        return AskAnswer(title: title, rows: Array(sorted.prefix(shown)), screen: screen)
    }

    /// Without folders that sit inside another match, which already counts
    /// them.
    private static func outermost(_ folders: [Row.Folder]) -> [Row.Folder] {
        let paths = Set(folders.map(\.path))
        return folders.filter { folder in
            var parent = (folder.path as NSString).deletingLastPathComponent
            while parent.count > 1 {
                if paths.contains(parent) { return false }
                parent = (parent as NSString).deletingLastPathComponent
            }
            return true
        }
    }
}
