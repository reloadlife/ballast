import Foundation

/// The kinds of things the Clean Up page can be narrowed to.
enum CleanupSection: String, CaseIterable, Hashable, Identifiable {
    case caches, artifacts, media, stale, developer, appData, personal

    var id: Self { self }

    init(_ category: Category) {
        self = switch category {
        case .caches: .caches
        case .artifacts: .artifacts
        case .stale: .stale
        case .developer: .developer
        case .appData: .appData
        case .personal: .personal
        }
    }

    func title(staleMonths: Int) -> String {
        switch self {
        case .caches: "Caches"
        case .artifacts: "Build files"
        case .media: "Music & media"
        case .stale: Category.stale.title(staleMonths: staleMonths)
        case .developer: "Developer tools"
        case .appData: "App data"
        case .personal: "Personal files"
        }
    }

    /// Music and media has no usage-data name.
    var telemetryID: SuggestionSectionID? {
        switch self {
        case .caches: .caches
        case .artifacts: .buildFiles
        case .media: nil
        case .stale: .untouched
        case .developer: .developerTools
        case .appData: .appData
        case .personal: .personalFiles
        }
    }
}

/// One thing the page can offer, whichever engine found it.
struct CleanupCandidate: Identifiable {
    let result: ScanResult
    let section: CleanupSection
    /// The app whose cache it is, so one app's folders read as one row.
    var app: String?
    /// The bigger entry that already counts and cleans it ("User caches").
    var parent: String?
    var id: String { result.id }
}

/// What the page does with a verdict: the three groups, in reading order.
enum CleanupGroup: CaseIterable, Hashable, Identifiable {
    case ready, quitFirst, yourCall

    var id: Self { self }

    init(_ level: Safety.Level?) {
        self = switch level {
        case .safe: .ready
        case .quitFirst: .quitFirst
        case .caution, .blocked, nil: .yourCall
        }
    }

    var title: String {
        switch self {
        case .ready: "Ready"
        case .quitFirst: "Quit an app first"
        case .yourCall: "Your call"
        }
    }

    var note: String {
        switch self {
        case .ready: "Apps and tools make these again when they need them."
        case .quitFirst: "In use right now. They move up to Ready once the app is closed."
        case .yourCall: "Look at these first. Nothing here is ticked for you."
        }
    }
}

/// One line on the page: a single row, or rows folded into one.
struct CleanupLine: Identifiable {
    enum Content {
        case row(ScanResult)
        /// Rows of one app, tool or kind of build folder.
        case group(title: String, symbol: String, kind: ArtifactKind?, rows: [ScanResult])
        /// A big folder and the parts of it that can go on their own.
        case parts(ScanResult, inside: [ScanResult])
        /// Cleaned from inside its own app; Ballast only shows the way.
        case guide(MediaLocation)
        /// Picked by hand somewhere else, or dropped in from Finder.
        case picked(PlanItem)
    }

    let id: String
    let content: Content
    let bytes: Int64
    /// Can be cleaned from here at all.
    var canTick = true

    /// Every row in it that can be cleaned on its own terms.
    var results: [ScanResult] {
        switch content {
        case .row(let result): [result]
        case .group(_, _, _, let rows): rows
        case .parts(let result, _): [result]
        case .guide, .picked: []
        }
    }
}

enum CleanupLines {
    /// Every candidate in exactly one group by its verdict, then folded:
    /// build folders by kind, everything else by app or tool, and what a
    /// bigger row already covers inside that row. Largest first; what can
    /// only be looked at comes last.
    static func make(_ candidates: [CleanupCandidate], guides: [MediaLocation] = [], picked: [PlanItem] = [],
                     level: (ScanResult) -> Safety.Level?) -> [CleanupGroup: [CleanupLine]] {
        let known = Set(candidates.filter { $0.parent == nil }.map(\.id))
        var inside: [String: [ScanResult]] = [:]
        var top: [CleanupCandidate] = []
        var seen = Set<String>()
        for candidate in candidates where seen.insert(candidate.id).inserted {
            if let parent = candidate.parent, known.contains(parent) {
                inside[parent, default: []].append(candidate.result)
            } else {
                top.append(candidate)
            }
        }

        var lines: [CleanupGroup: [CleanupLine]] = [:]
        // Look-only rows never fold in with rows that can be ticked.
        struct Slot: Hashable {
            let group: CleanupGroup
            let canTick: Bool
        }
        let slots = Dictionary(grouping: top) { candidate in
            let level = level(candidate.result)
            // Emptying the Trash can't be undone: never among what comes back.
            let group = candidate.result.target.action == .emptyTrash ? .yourCall : CleanupGroup(level)
            return Slot(group: group, canTick: level != nil && level != .blocked)
        }
        for (slot, members) in slots {
            lines[slot.group, default: []] += fold(members, inside: inside, slot: "\(slot)", canTick: slot.canTick)
        }
        lines[.yourCall, default: []] += guides.map {
            CleanupLine(id: "guide:" + $0.id, content: .guide($0), bytes: $0.ownBytes, canTick: false)
        }
        for item in picked where !seen.contains(item.path) {
            lines[CleanupGroup(item.safety.level), default: []]
                .append(CleanupLine(id: "picked:" + item.path, content: .picked(item), bytes: item.reclaim.most))
        }
        return lines.mapValues { $0.sorted { ($0.canTick ? 0 : 1, -$0.bytes, $0.id) < ($1.canTick ? 0 : 1, -$1.bytes, $1.id) } }
    }

    private static func fold(_ members: [CleanupCandidate], inside: [String: [ScanResult]], slot: String,
                             canTick: Bool) -> [CleanupLine] {
        struct Family { var title: String, symbol: String, kind: ArtifactKind?, rows: [ScanResult] = [] }
        var families: [String: Family] = [:]
        var lines: [CleanupLine] = []
        func single(_ result: ScanResult) {
            lines.append(CleanupLine(id: result.id, content: .row(result), bytes: result.reclaim.most, canTick: canTick))
        }
        for member in members {
            let result = member.result
            if let parts = inside[result.id] {
                lines.append(CleanupLine(id: result.id, content: .parts(result, inside: parts.sorted { $0.reclaim.most > $1.reclaim.most }),
                                         bytes: result.reclaim.most, canTick: canTick))
            } else if let kind = result.kind {
                families["kind:\(kind)", default: Family(title: kind.title, symbol: kind.symbol, kind: kind)].rows.append(result)
            } else if member.section != .stale, let family = CleanerGroup.family(for: result) {
                families[family.id, default: Family(title: family.title, symbol: family.symbol, kind: nil)].rows.append(result)
            } else if let app = member.app {
                families["app:" + app, default: Family(title: app, symbol: "macwindow", kind: nil)].rows.append(result)
            } else {
                single(result)
            }
        }
        for (id, family) in families {
            // Build folders always say their kind and how they come back.
            guard family.rows.count > 1 || family.kind != nil else {
                single(family.rows[0])
                continue
            }
            let rows = family.rows.sorted { $0.reclaim.most > $1.reclaim.most }
            lines.append(CleanupLine(id: "\(slot):\(id)", content: .group(title: family.title, symbol: family.symbol, kind: family.kind, rows: rows),
                                     bytes: Reclaim.total(rows.map(\.reclaim)).most, canTick: canTick))
        }
        return lines
    }

    /// The lines with a row whose name or path matches; a match on a
    /// fold's own name keeps all of it.
    static func filter(_ lines: [CleanupLine], by query: String) -> [CleanupLine] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !needle.isEmpty else { return lines }
        func matches(_ fields: String?...) -> Bool {
            fields.contains { $0?.localizedCaseInsensitiveContains(needle) ?? false }
        }
        func matches(_ result: ScanResult) -> Bool { matches(result.target.name, result.target.path) }
        return lines.compactMap { line in
            switch line.content {
            case .row(let result): return matches(result) ? line : nil
            case .group(let title, let symbol, let kind, let rows):
                if matches(title) { return line }
                let kept = rows.filter { matches($0) }
                guard !kept.isEmpty else { return nil }
                return CleanupLine(id: line.id, content: .group(title: title, symbol: symbol, kind: kind, rows: kept),
                                   bytes: Reclaim.total(kept.map(\.reclaim)).most, canTick: line.canTick)
            case .parts(let result, let inside):
                if matches(result) { return line }
                let kept = inside.filter { matches($0) }
                return kept.isEmpty ? nil : CleanupLine(id: line.id, content: .parts(result, inside: kept), bytes: line.bytes, canTick: line.canTick)
            case .guide(let location): return matches(location.name, location.path, location.appName) ? line : nil
            case .picked(let item): return matches(item.name, item.path) ? line : nil
            }
        }
    }
}

/// What pressing Clean will do to these items, in words: how many go to
/// the Trash, how many are deleted for good, how many a tool cleans.
struct CleanConsequences {
    let count: Int
    let reclaim: Reclaim
    let trashed: Int
    let deleted: Int
    let deletedBytes: Int64
    let inPlace: Int
    let hasUninstalls: Bool
    let emptiesTrash: Bool

    init(_ items: [PlanItem], permanently: Bool) {
        count = items.count
        reclaim = .total(items.map(\.reclaim))
        hasUninstalls = items.contains { $0.action.isAlwaysTrashed }
        emptiesTrash = items.contains { $0.action == .emptyTrash }
        inPlace = items.count {
            switch $0.action {
            case .command, .vacuum: true
            default: false
            }
        }
        let gone = items.filter { item in
            if item.action == .emptyTrash { return true }
            return permanently && !item.action.isAlwaysTrashed && !item.action.isAlwaysPermanent
        }
        deleted = gone.count
        deletedBytes = gone.reduce(0) { $0 + $1.bytes }
        trashed = count - gone.count - items.count { $0.action.isAlwaysPermanent && $0.action != .emptyTrash }
    }

    var isIrreversible: Bool { deleted > 0 }
    var isMixed: Bool { [trashed > 0, deleted > 0, inPlace > 0].count { $0 } > 1 }

    /// "3 to Trash · 2 cleaned by their tools".
    var summary: String {
        var parts: [String] = []
        if trashed > 0 { parts.append("\(trashed) to Trash") }
        if deleted > 0 { parts.append("\(deleted) deleted permanently (\(deletedBytes.bytes))") }
        if inPlace > 0 { parts.append("\(inPlace) cleaned by \(inPlace == 1 ? "its tool" : "their tools")") }
        return parts.joined(separator: " · ")
    }

    /// What it means for getting things back.
    var undo: String {
        if emptiesTrash {
            let warning = "Emptying the Trash permanently deletes everything already in it (including connected drives)."
            return trashed > 0 ? "\(warning) Other items move to the Trash afterwards so Put Back still works for them." : warning
        }
        if isIrreversible { return "Deleting can't be undone.\(hasUninstalls ? " Apps still go to the Trash." : "")" }
        if inPlace > 0, trashed > 0 { return "Put Back returns what went to the Trash. What a tool cleans is gone at once." }
        if inPlace > 0 { return "Each tool cleans up after itself, right away." }
        return "Put Back returns everything until you empty the Trash."
    }

    /// " (up to 2.3 GB)", or nothing when only the tools know.
    private var size: String { reclaim.phrase.map { " (\($0))" } ?? "" }
    private var items: String { "\(count) item\(count == 1 ? "" : "s")" }

    var question: String {
        if isMixed || (inPlace > 0 && !isIrreversible) { return "Clean \(items)\(size)?" }
        if isIrreversible { return "Delete \(items) (\(deletedBytes.bytes)) permanently?" }
        return "Move \(items)\(size) to the Trash?"
    }

    var confirm: String {
        if isMixed { return isIrreversible ? "Clean and Delete Permanently" : "Clean" }
        if isIrreversible { return "Delete Permanently" }
        return inPlace > 0 ? "Clean" : "Move to Trash"
    }
}
