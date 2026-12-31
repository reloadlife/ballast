import BallastCore
import SwiftUI

/// The startup disk read like a chart: how deep it's loaded and how much
/// open water is left, what can be dropped safely, then where the weight
/// sits. Tight first-screen hierarchy puts capacity, interactive composition,
/// the cleanup opportunity, and Largest Folders immediately in view.
struct OverviewView: View {
    let model: AppModel
    let open: (Destination, Int64?) -> Void
    let explore: (String) -> Void
    @State private var showingSystemData = false
    @State private var confirmingEmptyTrash = false
    /// The bands, worked out when the index or the free space changes:
    /// building them filters the suggestions.
    @State private var segments: [DepthBar.Segment] = []
    /// The figures from just before a cleanup, while it runs (see DropHold).
    @State private var held: StorageFigures?
    @Environment(\.ballastDrop) private var drop

    private var live: StorageFigures {
        StorageFigures(segments: segments, free: model.freeBytes, total: model.totalBytes,
                       reclaimable: model.reclaimable, trash: model.trashBytes, drain: drop.latest)
    }

    var body: some View {
        let shown = held ?? live
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.section) {
                VStack(alignment: .leading, spacing: 18) {
                    StorageHeader(
                        name: Paths.volumeName,
                        detail: "\(shown.used.bytes) of \(shown.total.bytes) used",
                        free: shown.free,
                        total: shown.total,
                        segments: shown.segments,
                        drain: shown.drain,
                        isLow: model.isLowOnSpace,
                        systemData: { showingSystemData = true },
                        onSelectCategory: selectCategory
                    )
                    .background(alignment: .top) { HeaderContours() }

                    CleanablePanel(
                        bytes: shown.reclaimable,
                        trash: shown.trash,
                        sweep: drop.freedToken,
                        canEmptyTrash: !model.isBusyWithUserWork,
                        allStaged: !model.hasUnplannedSafeSuggestions && shown.reclaimable > 0,
                        itemCount: model.safeSuggestions.count,
                        stageAndReview: {
                            Motion.with(Motion.feedback) { model.stageSafeSuggestionsForReview() }
                        },
                        review: { open(Destination(.cleanup), nil) },
                        emptyTrash: { confirmingEmptyTrash = true }
                    )
                }

                OverviewNotices(model: model)

                if !model.hotspots.isEmpty {
                    LargestFoldersSection(model: model, spots: model.hotspots) { open(Destination(.explorer), $0) }
                }

                LargestFilesSection(model: model, list: model.largeFiles,
                                    locked: (model.overview?.lockedByPermissions ?? 0) + (model.overview?.lockedByPrivacy ?? 0),
                                    rescan: { Task { await model.fullScan() } },
                                    canRescan: !model.isBusyWithUserWork)

                GrowthSection(model: model, explore: explore)

                if model.history.count >= 2 {
                    HistorySection(points: model.history)
                }
            }
            .frame(maxWidth: Theme.Space.contentMax, alignment: .leading)
            .padding(.horizontal, Theme.Space.pageX)
            .padding(.vertical, 24)
            .frame(maxWidth: .infinity)
        }
        .onChange(of: model.depthKey, initial: true) { segments = model.depthSegments }
        .modifier(DropHoldWatcher(model: model, held: $held, live: live))
        .sheet(isPresented: $showingSystemData) {
            SystemDataSheet(model: model) { action in
                showingSystemData = false
                switch action {
                case .explore(let path): explore(path)
                case .adminScan: Task { await model.rescanLockedAsAdmin() }
                case .none: break
                }
            }
            .ownsInkPlate()
        }
        .confirmationDialog("Empty the Trash permanently?", isPresented: $confirmingEmptyTrash) {
            Button("Empty Trash Permanently", role: .destructive) { Task { await model.emptyTrash() } }
        } message: {
            Text("Everything currently in the Trash (including items on connected drives and files you trashed yourself) is deleted for good. Put Back won't work after this.")
        }
    }

    /// Direct category navigation from the interactive DepthBar and legend.
    private func selectCategory(_ category: DepthBar.Category) {
        switch category {
        case .applications:
            explore("/Applications")
        case .yourFiles:
            explore(Catalog.home)
        case .caches:
            model.openSuggestions(section: .caches)
        case .build:
            model.openSuggestions(section: .artifacts)
        case .system:
            showingSystemData = true
        case .trash:
            explore(Catalog.home + "/.Trash")
        case .other, .free:
            break
        }
    }
}

// MARK: Notices

/// Folders Ballast couldn't measure compressed into a single calm disclosure
/// so notices never push the disk data off the first screen, plus the
/// independent one-time analytics question.
private struct OverviewNotices: View {
    let model: AppModel
    @State private var expanded = false

    var body: some View {
        let privacy = model.overview?.lockedByPrivacy ?? 0
        let admin = model.overview?.lockedByPermissions ?? 0
        let totalLocked = privacy + admin
        if model.lostFullDiskAccess || totalLocked > 0 || model.asksAboutUsageData {
            VStack(alignment: .leading, spacing: 10) {
                if model.lostFullDiskAccess {
                    QuietNotice(
                        symbol: "exclamationmark.triangle",
                        title: "Full Disk Access was reset by macOS.",
                        detail: Access.codeSignature.preservesPermissionsAcrossUpdates
                            ? "Re-enable Ballast once in Privacy & Security; future signed updates will keep it."
                            : "This copy is ad-hoc signed, so macOS drops permissions after each update."
                    ) {
                        Button("Dismiss") { model.dismissLostFullDiskAccess() }
                            .buttonStyle(.borderless)
                        Button("Open Settings") { Access.openFullDiskAccessSettings() }
                            .buttonStyle(.bordered)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .chartSurface(radius: Theme.Radius.row)
                }

                if totalLocked > 0 {
                    VStack(alignment: .leading, spacing: 0) {
                        Button {
                            Motion.with(Motion.layout) { expanded.toggle() }
                        } label: {
                            HStack(spacing: 10) {
                                Image(systemName: privacy > 0 && !model.hasFullDiskAccess ? "hand.raised" : "lock")
                                    .foregroundStyle(.secondary)
                                    .frame(width: 18)
                                Text("\(totalLocked.formatted()) folder\(totalLocked == 1 ? "" : "s") couldn't be measured")
                                    .font(.callout.weight(.medium))
                                Spacer(minLength: 8)
                                Text(expanded ? "Hide" : "Review access")
                                    .font(.callout)
                                    .foregroundStyle(Theme.sea)
                                Image(systemName: "chevron.right")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.secondary)
                                    .rotationEffect(.degrees(expanded ? 90 : 0))
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 10)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("\(totalLocked) folders couldn't be measured")
                        .accessibilityValue(expanded ? "Expanded" : "Collapsed")

                        if expanded {
                            ChartDivider(leading: 14)
                            VStack(alignment: .leading, spacing: 10) {
                                if privacy > 0 && !model.hasFullDiskAccess {
                                    QuietNotice(symbol: "hand.raised",
                                                title: "\(privacy.formatted()) folders are hidden by macOS privacy settings.",
                                                detail: "Allow Full Disk Access, then reopen Ballast.") {
                                        Button("Open Settings") { Access.openFullDiskAccessSettings() }
                                    }
                                } else if privacy > 0 {
                                    QuietNotice(symbol: "arrow.clockwise",
                                                title: "\(privacy.formatted()) folders were skipped before access was granted.",
                                                detail: "Scan them again now.") {
                                        Button("Rescan") { Task { await model.rescanLocked() } }
                                            .disabled(model.isBusyWithUserWork)
                                    }
                                }
                                if admin > 0 {
                                    QuietNotice(symbol: "lock",
                                                title: "\(admin.formatted()) system folders need an administrator to measure.",
                                                detail: "Ballast asks for your password once and reads only these.") {
                                        Button("Scan as Admin…") { Task { await model.rescanLockedAsAdmin() } }
                                            .disabled(model.isBusyWithUserWork)
                                    }
                                }
                            }
                            .buttonStyle(.bordered)
                            .padding(.horizontal, 14)
                            .padding(.vertical, 10)
                            .transition(.opacity)
                        }
                    }
                    .chartSurface(radius: Theme.Radius.row)
                }

                if model.asksAboutUsageData {
                    UsageDataQuestion(model: model)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .chartSurface(radius: Theme.Radius.row)
                        .transition(.opacity.animation(Motion.exit))
                }
            }
        }
    }
}

/// Asked once, on a launch after the first scan: a quiet row, not a
/// dialog. Either answer is final; Settings › Privacy can change it.
struct UsageDataQuestion: View {
    let model: AppModel
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        QuietNotice(symbol: "chart.bar.xaxis", title: "Help improve Ballast?",
                    detail: "Share anonymous usage data: no file names, paths or exact sizes.") {
            Button("What's Sent") {
                SettingsTab.select(.privacy)
                openSettings()
            }
            .buttonStyle(.link)
            Button("No Thanks") { answer(false) }
                .buttonStyle(.bordered)
            Button("Share") { answer(true) }
                .buttonStyle(.bordered)
        }
    }

    private func answer(_ share: Bool) {
        Motion.with(Motion.state) { model.setSharesUsageData(share) }
    }
}
