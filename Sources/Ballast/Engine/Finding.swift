import Foundation

/// One thing worth doing now, for Home. Built from what the engines
/// already return; a new feature adds a finding, not a screen.
struct Finding: Identifiable, Equatable, Sendable {
    /// Home's order: what's at risk, what hurts now, space that's ready,
    /// then what needs a step from the user first.
    enum Rank: Int, Comparable, Sendable {
        case atRisk, hurting, ready, needsStep
        static func < (a: Rank, b: Rank) -> Bool { a.rawValue < b.rawValue }
    }

    /// What it's about. The names are fixed: usage data can carry them.
    enum Kind: String, TelemetryToken {
        case drive, lowSpace = "low_space", memory, heavyApp = "heavy_app", ready, quitFirst = "quit_first", trash
        case startTool = "start_tool", unusedApps = "unused_apps", installers, growth, security, vulnerabilities
        case access, adminFolders = "admin_folders"
    }

    enum Action: Equatable, Sendable {
        /// The Clean Up page, with everything ready ticked.
        case reviewReady
        /// The Clean Up page as it is: something there waits on the user.
        case reviewWaiting
        case emptyTrash
        case startApp(String)
        case installers, unusedApps, growth, largestFiles
        case macChecks, activity
        case fullDiskAccess, rescanLocked, adminScan
    }

    let kind: Kind
    /// Tells findings of one kind apart (which drive, which app).
    var subject = ""
    let rank: Rank
    let title: String
    let why: String
    /// Measured, a range or unknown; nil when it isn't about space.
    var reclaim: Reclaim?
    /// The verdict on what it would clean, when it would clean something.
    var level: Safety.Level?
    let action: Action
    /// Orders findings of one rank, and says when a dismissed one got
    /// clearly worse. Bytes, a count or a share: only ever compared with
    /// itself or within its rank.
    var weight: Double = 0

    /// Stable, so "Not now" sticks.
    var id: String { subject.isEmpty ? kind.rawValue : "\(kind.rawValue):\(subject)" }

    /// What's at risk can't be waved away.
    var canDismiss: Bool { rank != .atRisk }
}

extension Finding {
    /// What the findings are worked out from. Plain values, for tests.
    struct Inputs: Sendable {
        var free: Int64 = 0
        var total: Int64 = 0
        /// Settings › Notifications: warn below this.
        var lowSpaceThreshold: Int64 = 0
        var health: LocalHealthReport?
        var vulnerabilities = 0
        var load = SustainedLoad.Heavy()
        /// Caches and build files that are ready.
        var ready = Reclaim.unknown
        var readyCount = 0
        /// Suggestions waiting on an open app, and those apps.
        var quitFirst = Reclaim.unknown
        var appsToQuit: [String] = []
        var stoppedTool: StoppedTool?
        var trash: Int64 = 0
        var installers: (count: Int, bytes: Int64) = (0, 0)
        var unusedApps: (count: Int, bytes: Int64) = (0, 0)
        var growth: GrowthRow?
        var growthSince: Date?
        var lostFullDiskAccess = false
        var hasFullDiskAccess = true
        var lockedByPrivacy = 0
        var lockedByPermissions = 0
    }

    /// Smaller than this isn't worth a line on Home.
    static let worthMentioning: Int64 = 1_000_000_000
    /// Growth in one folder worth asking about.
    static let notableGrowth: Int64 = 5_000_000_000

    static func all(_ input: Inputs) -> [Finding] {
        let atRisk = atRisk(input)
        // Low space that offers what's ready has said it already.
        let ready = atRisk.contains { $0.action == .reviewReady } ? [] : ready(input)
        return (atRisk + hurting(input) + ready + needsStep(input))
            .sorted { ($0.rank, -$0.weight, $0.id) < ($1.rank, -$1.weight, $1.id) }
    }

    private static func atRisk(_ input: Inputs) -> [Finding] {
        var found: [Finding] = []
        // "capacity" is the startup disk's space: said below, in one voice.
        for check in input.health?.storage ?? [] where check.state == .attention && check.id != "capacity" {
            found.append(Finding(kind: .drive, subject: check.id, rank: .atRisk, title: "Your drive needs attention: \(check.title)",
                                 why: check.detail, action: .macChecks, weight: .greatestFiniteMagnitude))
        }
        if input.total > 0, input.free < input.lowSpaceThreshold {
            let ready = input.ready.certain >= worthMentioning
            found.append(Finding(kind: .lowSpace, rank: .atRisk, title: "Only \(input.free.bytes) free",
                                 why: "That's below the \(input.lowSpaceThreshold.bytes) you set in Settings. Builds, updates and swap need room."
                                     + (ready ? " \(input.ready.certain.bytes) can be cleaned right now." : ""),
                                 action: ready ? .reviewReady : .largestFiles,
                                 weight: Double(input.lowSpaceThreshold - input.free)))
        }
        return found
    }

    private static func hurting(_ input: Inputs) -> [Finding] {
        var found: [Finding] = []
        if input.load.memoryIsCritical {
            found.append(Finding(kind: .memory, rank: .hurting, title: "This Mac is out of memory",
                                 why: "macOS has reported critical memory pressure for more than \(SustainedLoad.minutes) minutes, so apps are slow. Quit what you don't need.",
                                 action: .activity, weight: 2))
        }
        for app in input.load.apps {
            found.append(Finding(kind: .heavyApp, subject: app.id, rank: .hurting, title: "\(app.name) is slowing this Mac down",
                                 why: "It has \(app.what) for more than \(SustainedLoad.minutes) minutes.",
                                 action: .activity, weight: 1))
        }
        return found
    }

    private static func ready(_ input: Inputs) -> [Finding] {
        guard input.ready.most >= 100_000_000 else { return [] }
        let title = if let certain = input.ready.atLeast, certain >= 100_000_000 {
            "\(certain.bytes) comes back safely"
        } else {
            "Up to \(input.ready.most.bytes) can be cleaned safely"
        }
        let more = input.ready.atLeast != nil && !input.ready.isExact
            ? " Up to \(input.ready.most.bytes) if other copies of the same files go too." : ""
        let places = "\(input.readyCount) cache and build folder\(input.readyCount == 1 ? "" : "s")"
        return [Finding(kind: .ready, rank: .ready, title: title,
                        why: "\(places) that apps and tools make again.\(more)",
                        reclaim: input.ready, level: .safe, action: .reviewReady,
                        weight: Double(input.ready.atLeast ?? input.ready.most))]
    }

    private static func needsStep(_ input: Inputs) -> [Finding] {
        var found: [Finding] = []
        // Without access every figure is short, so these two lead the rank.
        if input.lostFullDiskAccess {
            found.append(Finding(kind: .access, subject: "lost", rank: .needsStep, title: "macOS turned off Full Disk Access",
                                 why: "Ballast can't see all your folders until you turn it on again in Privacy & Security.",
                                 action: .fullDiskAccess, weight: .greatestFiniteMagnitude))
        } else if input.lockedByPrivacy > 0 {
            let folders = "\(input.lockedByPrivacy.formatted()) folder\(input.lockedByPrivacy == 1 ? "" : "s")"
            found.append(Finding(kind: .access, rank: .needsStep, title: "\(folders) couldn't be measured",
                                 why: input.hasFullDiskAccess ? "They were skipped before you gave Ballast Full Disk Access. Scan them now."
                                     : "macOS hides them until you give Ballast Full Disk Access.",
                                 action: input.hasFullDiskAccess ? .rescanLocked : .fullDiskAccess, weight: .greatestFiniteMagnitude))
        }
        if input.quitFirst.most >= worthMentioning, !input.appsToQuit.isEmpty {
            let names = input.appsToQuit.count > 2 ? "\(input.appsToQuit.count) apps"
                : input.appsToQuit.formatted(.list(type: .and))
            let certain = input.quitFirst.certain
            found.append(Finding(kind: .quitFirst, rank: .needsStep,
                                 title: "Quit \(names) to clean \(certain > 0 ? certain.bytes : "up to " + input.quitFirst.most.bytes)",
                                 why: "Their caches are in use while they're open.", reclaim: input.quitFirst, level: .quitFirst,
                                 action: .reviewWaiting, weight: Double(certain)))
        }
        if input.trash >= worthMentioning {
            found.append(Finding(kind: .trash, rank: .needsStep, title: "\(input.trash.bytes) is in the Trash",
                                 why: "It still takes up space. Emptying it is permanent.", reclaim: .exactly(input.trash),
                                 action: .emptyTrash, weight: Double(input.trash)))
        }
        if let tool = input.stoppedTool, tool.bytes >= worthMentioning {
            found.append(Finding(kind: .startTool, subject: tool.name, rank: .needsStep, title: "Start \(tool.name) to see what it can free",
                                 why: "It holds \(tool.bytes.bytes), and only \(tool.name) can say how much of that is unused.",
                                 reclaim: .unknown, action: .startApp(tool.name)))
        }
        if input.unusedApps.bytes >= worthMentioning {
            found.append(Finding(kind: .unusedApps, rank: .needsStep,
                                 title: "\(input.unusedApps.count) app\(input.unusedApps.count == 1 ? "" : "s") you don't open, \(input.unusedApps.bytes.bytes)",
                                 why: "Uninstalling moves an app and its data to the Trash.", reclaim: .exactly(input.unusedApps.bytes),
                                 level: .caution, action: .unusedApps, weight: Double(input.unusedApps.bytes)))
        }
        if input.installers.bytes >= worthMentioning {
            found.append(Finding(kind: .installers, rank: .needsStep,
                                 title: "\(input.installers.count) installer\(input.installers.count == 1 ? "" : "s") left over, \(input.installers.bytes.bytes)",
                                 why: "Disk images and packages you can download again.", reclaim: .exactly(input.installers.bytes),
                                 level: .caution, action: .installers, weight: Double(input.installers.bytes)))
        }
        if let row = input.growth, row.bytes >= notableGrowth {
            let since = input.growthSince.map { " since \($0.formatted(date: .abbreviated, time: .omitted))" } ?? ""
            found.append(Finding(kind: .growth, subject: row.path, rank: .needsStep, title: "\(row.name) grew by \(row.bytes.bytes)\(since)",
                                 why: "Check that you expected it.", action: .growth,
                                 // Gives nothing back by itself: after what does.
                                 weight: Double(row.bytes) / 1000))
        }
        let security = (input.health?.security ?? []).filter { $0.state == .attention }
        if !security.isEmpty {
            found.append(Finding(kind: .security, rank: .needsStep,
                                 title: security.count == 1 ? "\(security[0].title) is off" : "\(security.count) security settings are off",
                                 why: security.count == 1 ? security[0].detail : security.map(\.title).formatted(.list(type: .and)) + ".",
                                 action: .macChecks, weight: Double(security.count)))
        }
        if input.vulnerabilities > 0 {
            found.append(Finding(kind: .vulnerabilities, rank: .needsStep,
                                 title: "\(input.vulnerabilities) known \(input.vulnerabilities == 1 ? "vulnerability" : "vulnerabilities") in your packages",
                                 why: "Each one lists the update that fixes it.", action: .macChecks, weight: Double(input.vulnerabilities)))
        }
        if input.lockedByPermissions > 0 {
            let folders = "\(input.lockedByPermissions.formatted()) system folder\(input.lockedByPermissions == 1 ? "" : "s")"
            found.append(Finding(kind: .adminFolders, rank: .needsStep, title: "\(folders) need an administrator to measure",
                                 why: "Ballast asks for your password once and only reads them.", action: .adminScan, weight: -1))
        }
        return found
    }
}

/// "Not now": hides a finding for 30 days, or until it's clearly worse.
struct FindingDismissals: Codable, Equatable, Sendable {
    struct Entry: Codable, Equatable, Sendable {
        let date: Date
        let weight: Double
    }

    static let lifetime: TimeInterval = 30 * 86_400
    /// "Clearly worse": half as much again as when it was dismissed.
    static let worse = 1.5

    private(set) var entries: [String: Entry] = [:]

    mutating func dismiss(_ finding: Finding, now: Date = .now) {
        entries = entries.filter { now.timeIntervalSince($0.value.date) < Self.lifetime }
        entries[finding.id] = Entry(date: now, weight: finding.weight)
    }

    func hides(_ finding: Finding, now: Date = .now) -> Bool {
        guard finding.canDismiss, let entry = entries[finding.id],
              now.timeIntervalSince(entry.date) < Self.lifetime else { return false }
        return entry.weight <= 0 || finding.weight < entry.weight * Self.worse
    }
}

/// Tells load that lasts from a spike: an app counts once it has been over
/// the line in every sample for a while.
struct SustainedLoad {
    static let minutes = 2
    static let minimum = TimeInterval(minutes * 60)
    /// A sample or two under the line doesn't start the clock again.
    static let grace: TimeInterval = 20

    struct App: Equatable, Sendable, Identifiable {
        let id: String
        let name: String
        /// "used a lot of processor time".
        let what: String
    }

    struct Heavy: Equatable, Sendable {
        var apps: [App] = []
        var memoryIsCritical = false
    }

    private struct Stretch {
        let since: Date
        var last: Date
        /// Nil for memory pressure, which is no one app's.
        var app: App?
    }

    private var stretches: [String: Stretch] = [:]

    mutating func update(_ culprits: [SystemCulprit], pressure: MemoryPressureLevel, at now: Date) -> Heavy {
        stretches = stretches.filter { now.timeIntervalSince($0.value.last) <= Self.grace }
        // Lots of memory in use with none short hurts nobody.
        for culprit in culprits where culprit.severity == .critical && culprit.kind != .memoryHog {
            let app = App(id: culprit.id, name: culprit.group.name, what: Self.what(culprit.kind))
            stretches[culprit.id, default: Stretch(since: now, last: now)].last = now
            stretches[culprit.id]?.app = app
        }
        if pressure == .critical { stretches["", default: Stretch(since: now, last: now)].last = now }
        let lasting = stretches.values.filter { now.timeIntervalSince($0.since) >= Self.minimum }
        return Heavy(apps: lasting.compactMap(\.app).sorted { $0.id < $1.id }, memoryIsCritical: lasting.contains { $0.app == nil })
    }

    private static func what(_ kind: SystemCulprit.Kind) -> String {
        switch kind {
        case .cpuHog: "used a lot of processor time"
        case .thermalDriver: "been heating it up"
        case .pressureDriver, .memoryHog: "used most of the memory"
        case .cpuAndMemory: "used a lot of processor time and memory"
        }
    }
}
