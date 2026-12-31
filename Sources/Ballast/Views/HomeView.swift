import AppKit
import SwiftUI

/// What should I do now? Free space, then at most five findings in order
/// of how much they matter, each with the one thing to do about it.
struct HomeView: View {
    let model: AppModel
    let go: (Destination) -> Void
    let explore: (String) -> Void

    @State private var showingSystemData = false
    @State private var confirmingEmptyTrash = false
    /// Worked out when the index or free space changes:
    /// building the bands filters the suggestions.
    @State private var segments: [DepthBar.Segment] = []
    @State private var held: StorageFigures?
    @State private var showsAll = false
    @AppStorage("dismissedFindings") private var savedDismissals = Data()
    @Environment(\.ballastDrop) private var drop

    /// Few enough to read at a glance.
    static let shortList = 5

    private var live: StorageFigures {
        StorageFigures(segments: segments, free: model.freeBytes, total: model.totalBytes,
                       reclaimable: model.reclaimable, trash: model.trashBytes, drain: drop.latest)
    }

    private var dismissals: FindingDismissals {
        (try? JSONDecoder().decode(FindingDismissals.self, from: savedDismissals)) ?? FindingDismissals()
    }

    var body: some View {
        let shown = held ?? live
        let dismissals = dismissals
        let all = model.findings
        let open = all.filter { !dismissals.hides($0) }
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.section) {
                StorageHeader(name: Paths.volumeName, detail: "\(shown.used.bytes) of \(shown.total.bytes) used",
                              free: shown.free, total: shown.total, segments: shown.segments, drain: shown.drain,
                              isLow: model.isLowOnSpace, systemData: { showingSystemData = true },
                              onSelectCategory: selectCategory)
                    .background(alignment: .top) { HeaderContours() }

                FindingsList(findings: showsAll ? open : Array(open.prefix(Self.shortList)), total: open.count,
                             hidden: all.count - open.count, showsAll: showsAll, busy: model.isBusyWithUserWork,
                             act: act, dismiss: dismiss,
                             toggleAll: { Motion.with(Motion.layout) { showsAll.toggle() } },
                             bringBack: { Motion.with(Motion.layout) { savedDismissals = Data() } })

                MacChecksLine(report: HealthModel.shared.local, isChecking: HealthModel.shared.checkingLocal) {
                    go(Destination(.home, page: .macChecks))
                }

                if model.showsUsageNotice {
                    UsageDataNotice(model: model)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .chartSurface(radius: Theme.Radius.row)
                        .transition(.opacity.animation(Motion.exit))
                }
            }
            .frame(maxWidth: Theme.Space.columnMax, alignment: .leading)
            .padding(.horizontal, Theme.Space.pageX)
            .padding(.vertical, 24)
            .frame(maxWidth: .infinity)
        }
        .onChange(of: model.depthKey, initial: true) { segments = model.depthSegments }
        .modifier(DropHoldWatcher(model: model, held: $held, live: live))
        .task {
            // Offline and read-only. An hour old is fresh enough.
            let health = HealthModel.shared
            if health.local.map({ $0.date.timeIntervalSinceNow < -3600 }) ?? true { await health.refresh() }
        }
        .onAppear { SystemMonitor.shared.beginHomeViewing() }
        .onDisappear { SystemMonitor.shared.endHomeViewing() }
        .systemDataSheet(isPresented: $showingSystemData, model: model, explore: explore)
        .confirmationDialog("Empty the Trash permanently?", isPresented: $confirmingEmptyTrash) {
            Button("Empty Trash Permanently", role: .destructive) { Task { await model.emptyTrash() } }
        } message: {
            Text("Everything currently in the Trash (including items on connected drives and files you trashed yourself) is deleted for good. Put Back won't work after this.")
        }
    }

    private func act(_ finding: Finding) {
        model.telemetry.recordOncePerRun(.findingActedOn(finding.kind, .acted))
        switch finding.action {
        case .reviewReady: Motion.with(Motion.feedback) { model.reviewEverythingReady() }
        case .reviewWaiting: go(Destination(page: .cleanup))
        case .emptyTrash: confirmingEmptyTrash = true
        case .startApp(let name): AppOpener.open(name, fallback: "/Applications")
        case .installers: files(.installers)
        case .unusedApps: files(.unusedApps)
        case .largestFiles: files(nil)
        case .growth: go(Destination(.grew))
        case .macChecks: go(Destination(.home, page: .macChecks))
        case .activity: go(Destination(.activity))
        case .fullDiskAccess: Access.openFullDiskAccessSettings()
        case .rescanLocked: Task { await model.rescanLocked() }
        case .adminScan: Task { await model.rescanLockedAsAdmin() }
        }
    }

    private func files(_ section: SuggestionSectionID?) {
        model.requestedFiles = section
        go(Destination(.files))
    }

    private func dismiss(_ finding: Finding) {
        model.telemetry.recordOncePerRun(.findingActedOn(finding.kind, .dismissed))
        var dismissals = dismissals
        dismissals.dismiss(finding)
        guard let data = try? JSONEncoder().encode(dismissals) else { return }
        Motion.with(Motion.exit) { savedDismissals = data }
        if finding.kind == .access, model.lostFullDiskAccess { model.dismissLostFullDiskAccess() }
    }

    private func selectCategory(_ category: DepthBar.Category) {
        switch category {
        case .applications: explore("/Applications")
        case .yourFiles: explore(Catalog.home)
        case .caches: model.openCleanup(.caches)
        case .build: model.openCleanup(.artifacts)
        case .system: showingSystemData = true
        case .trash: explore(Catalog.home + "/.Trash")
        case .other, .free: break
        }
    }
}

// MARK: Pieces (value-taking, so the snapshot tests can render them)

/// The findings as one flat list. The first one's button is the screen's
/// one plate; the rest are quiet.
struct FindingsList: View {
    let findings: [Finding]
    let total: Int
    var hidden = 0
    var showsAll = false
    var busy = false
    var act: (Finding) -> Void = { _ in }
    var dismiss: (Finding) -> Void = { _ in }
    var toggleAll: () -> Void = {}
    var bringBack: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if findings.isEmpty {
                EmptyChart(symbol: "checkmark", title: "Nothing to do",
                           message: "This Mac has room and nothing is slowing it down. Ballast looks again after every scan.")
            } else {
                VStack(spacing: 0) {
                    ForEach(findings) { finding in
                        let first = finding.id == findings.first?.id
                        if !first { ChartDivider(leading: 36) }
                        FindingRow(finding: finding, isFirst: first, busy: busy, act: { act(finding) }, dismiss: { dismiss(finding) })
                            .transition(.row)
                    }
                }
                .padding(.horizontal, Theme.Space.inset)
                .chartSurface()
            }
            if total > HomeView.shortList || hidden > 0 {
                HStack(spacing: Theme.Space.gap) {
                    if total > HomeView.shortList {
                        Button(showsAll ? "Show Fewer" : "Show All \(total)", action: toggleAll)
                    }
                    if hidden > 0 {
                        Button("Bring Back \(hidden) Hidden", action: bringBack)
                            .help("Show again what you put off with Not Now")
                    }
                }
                .buttonStyle(.borderless)
                .foregroundStyle(Theme.sea)
                .padding(.horizontal, 4)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("What to do now")
    }
}

private struct FindingRow: View {
    let finding: Finding
    let isFirst: Bool
    let busy: Bool
    let act: () -> Void
    let dismiss: () -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .center, spacing: 14) {
                mark
                text.frame(minWidth: 260, idealWidth: 260, maxWidth: .infinity, alignment: .leading)
                controls
            }
            HStack(alignment: .top, spacing: 14) {
                mark
                VStack(alignment: .leading, spacing: 10) {
                    text
                    controls
                }
                Spacer(minLength: 0)
            }
        }
        .padding(.vertical, isFirst ? 16 : 12)
        .contextMenu {
            Button(finding.action.title, action: act).disabled(isBlocked)
            if finding.canDismiss { Button("Not Now", action: dismiss) }
        }
        .accessibilityElement(children: .contain)
    }

    private var isBlocked: Bool { busy && finding.action.needsIdleDisk }

    @ViewBuilder private var mark: some View {
        Group {
            if finding.rank == .atRisk || finding.rank == .hurting {
                StatusMark(state: .attention)
            } else if let level = finding.level {
                SafetyMark(level: level)
            } else {
                Image(systemName: finding.kind.symbol).foregroundStyle(.secondary).accessibilityHidden(true)
            }
        }
        .font(.title3)
        .frame(width: 22)
    }

    private var text: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(finding.title)
                .font(isFirst ? .title3.weight(.semibold) : .body.weight(.medium))
                .monospacedDigit()
            Text(finding.why)
                .font(.callout)
                .foregroundStyle(.secondary)
                .monospacedDigit()
        }
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .combine)
    }

    private var controls: some View {
        HStack(spacing: 8) {
            if isFirst {
                Button(finding.action.title, action: act).buttonStyle(.ink).disabled(isBlocked)
            } else {
                Button(finding.action.title, action: act).buttonStyle(.bordered).disabled(isBlocked)
            }
            if finding.canDismiss {
                Button("Not Now", systemImage: "xmark", action: dismiss)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .foregroundStyle(.secondary)
                    .frame(width: 24, height: 24)
                    .contentShape(.rect)
                    .help("Not now: hide this for 30 days, or until it gets worse")
            } else {
                // Keeps every button on one edge.
                Color.clear.frame(width: 24, height: 24).accessibilityHidden(true)
            }
        }
        .fixedSize()
    }
}

/// Everything that passed, folded into one line that opens Mac checks.
struct MacChecksLine: View {
    let report: LocalHealthReport?
    let isChecking: Bool
    var open: () -> Void = {}

    private var checks: [HealthFinding] { (report?.storage ?? []) + (report?.security ?? []) }

    private var title: String {
        guard report != nil else { return isChecking ? "Checking this Mac…" : "This Mac hasn't been checked" }
        let passed = checks.count { $0.state == .passed }
        let attention = checks.count { $0.state == .attention }
        let done = "\(passed) check\(passed == 1 ? "" : "s") passed"
        return attention > 0 ? "\(done), \(attention) need\(attention == 1 ? "s" : "") attention" : done
    }

    var body: some View {
        Button(action: open) {
            HStack(spacing: 14) {
                StatusMark(state: report == nil ? .information : checks.contains { $0.state == .attention } ? .attention : .passed)
                    .font(.title3)
                    .frame(width: 22)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).fontWeight(.medium).monospacedDigit()
                    Text("Drive health, FileVault, firewall, Gatekeeper, system protection and package vulnerabilities")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                Image(systemName: "chevron.right")
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, Theme.Space.inset)
            .padding(.vertical, 12)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .chartSurface()
        .help("Open Mac Checks")
        .accessibilityHint("Opens Mac Checks")
    }
}

/// Says that usage data is shared, before any is: sharing starts when this
/// comes on screen. Stays until answered; Settings › Privacy can change it.
struct UsageDataNotice: View {
    let model: AppModel
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        QuietNotice(symbol: "chart.bar.xaxis", title: "Ballast shares anonymous usage data",
                    detail: "Which features get used and rough size ranges. Never file names, paths or exact sizes.") {
            Button("What's Sent") {
                SettingsTab.select(.privacy)
                openSettings()
            }
            .buttonStyle(.link)
            Button("Turn Off") { answer(false) }
                .buttonStyle(.bordered)
            Button("OK") { answer(true) }
                .buttonStyle(.bordered)
        }
        .onAppear { model.usageNoticeShown() }
    }

    private func answer(_ share: Bool) {
        Motion.with(Motion.state) { model.answerUsageNotice(keepSharing: share) }
    }
}

extension Finding.Action {
    var title: String {
        switch self {
        case .reviewReady: "Review and Clean"
        case .reviewWaiting: "Show What's Waiting"
        case .emptyTrash: "Empty Trash…"
        case .startApp(let name): "Open \(name)"
        case .installers: "Show Installers"
        case .unusedApps: "Show Apps"
        case .growth: "Show What Grew"
        case .largestFiles: "Show Largest Files"
        case .macChecks: "Show Checks"
        case .activity: "Show Activity"
        case .fullDiskAccess: "Open Settings"
        case .rescanLocked: "Scan Them"
        case .adminScan: "Scan as Admin…"
        }
    }

    /// Waits while a scan or cleanup the user started runs.
    var needsIdleDisk: Bool {
        switch self {
        case .emptyTrash, .rescanLocked, .adminScan: true
        default: false
        }
    }
}

private extension Finding.Kind {
    var symbol: String {
        switch self {
        case .trash: "trash"
        case .startTool: "play.circle"
        case .growth: "chart.line.uptrend.xyaxis"
        case .security, .vulnerabilities: "lock.shield"
        case .access: "hand.raised"
        case .adminFolders: "lock"
        case .unusedApps: "xmark.app"
        case .installers: "opticaldiscdrive"
        default: "circle"
        }
    }
}
