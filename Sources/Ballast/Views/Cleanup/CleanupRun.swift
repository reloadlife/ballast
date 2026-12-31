import AppKit
import SwiftUI

// What the Clean Up page shows once Clean is pressed: the run, then what
// came of it. Views that take plain values, so they render in snapshots.

// MARK: Working

/// What a cleanup is doing: its status, a thin progress line, and each
/// item ticking off as it's done. Value-taking; `CleaningProgress` feeds
/// it from the run's live progress.
struct CleaningProgressContent: View {
    let title: String
    /// The item being cleaned now; nil before the first and after the
    /// last (then the freed space is being measured).
    let current: Int?
    /// Every item is done and the folders are being remeasured.
    let measuring: Bool
    let items: [PlanItem]
    var stop: (() -> Void)?
    /// Off for snapshots, which can't draw a scroll view's content.
    var scrolls = true

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 8) {
                Text(title)
                    .font(.headline)
                    .contentTransition(.opacity)
                DepthProgress(fraction: fraction)
            }
            if !items.isEmpty {
                if scrolls {
                    ScrollView { itemList }
                        .scrollBounceBehavior(.basedOnSize)
                } else {
                    itemList
                }
            } else {
                Spacer(minLength: 0)
            }
            if let stop {
                Button("Stop After This Item", action: stop)
                    .buttonStyle(.bordered)
                    .help("Finishes the item being cleaned, then stops. Everything already in the Trash can be put back.")
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private var itemList: some View {
        VStack(spacing: 0) {
            ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                if index > 0 { Hairline(leading: 30) }
                row(item, state: state(at: index))
            }
        }
        .padding(.horizontal, 12)
        .chartSurface(radius: Theme.Radius.row)
    }

    private enum RowState { case done, now, waiting }

    private func state(at index: Int) -> RowState {
        if measuring { return .done }
        guard let current else { return .waiting }
        return index < current ? .done : index == current ? .now : .waiting
    }

    private var fraction: Double? {
        if measuring || items.isEmpty { return nil }
        guard let current else { return nil }
        return Double(current) / Double(items.count)
    }

    private func row(_ item: PlanItem, state: RowState) -> some View {
        HStack(spacing: 10) {
            Group {
                switch state {
                case .done:
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(Theme.sea)
                case .now:
                    ProgressView().controlSize(.small)
                case .waiting:
                    Image(systemName: "circle").foregroundStyle(.tertiary)
                }
            }
            .frame(width: 18, height: 18)
            Text(item.name)
                .font(.callout)
                .foregroundStyle(state == .waiting ? .secondary : .primary)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 6)
            ByteColumn(bytes: item.bytes, width: 70, font: Theme.soundingSmall, dimmed: state == .waiting)
        }
        .padding(.vertical, 7)
        .accessibilityElement(children: .combine)
        .accessibilityValue(state == .done ? "Done" : state == .now ? "Cleaning" : "Waiting")
    }
}

/// The live feed for `CleaningProgressContent`: the only view that reads
/// every progress report, so the rest of the page stays still.
struct CleaningProgress: View {
    let progress: ScanProgressModel
    let items: [PlanItem]
    /// Show `items` only when the run's title says it's a cleanup (for a
    /// page reopened mid-run, which doesn't know what it started).
    var itemsFromTitle = false
    let fallbackTitle: String
    var stop: (() -> Void)?

    /// Only a cleanup or auto-clean stops after its item; Put Back,
    /// emptying the Trash and remeasuring run to the end, so a page
    /// reopened during one of those (started from Cleanup History, say)
    /// offers no Stop that wouldn't do anything.
    nonisolated static func canStop(_ title: String?) -> Bool {
        guard let title else { return false }
        return title.hasPrefix("Cleaning") || title.hasPrefix("Auto-cleaning")
    }

    /// The furthest item seen, so remeasuring (whose paths aren't items)
    /// reads as "all done", not "back to the start".
    @State private var furthest: Int?

    var body: some View {
        let status = progress.status
        let path = status?.walk?.path
        let index = path.flatMap { path in items.firstIndex { $0.path == path } }
        let measuring = index == nil && furthest != nil
        let shows = !itemsFromTitle || (status?.title.hasPrefix("Cleaning") ?? false)
        CleaningProgressContent(title: measuring ? "Measuring the space freed" : (status?.title ?? fallbackTitle),
                                current: index ?? furthest, measuring: measuring, items: shows ? items : [],
                                stop: measuring || !Self.canStop(status?.title) ? nil : stop)
            .onChange(of: index) { _, new in
                if let new, new > (furthest ?? -1) { furthest = new }
            }
    }
}

// MARK: Result

/// What a cleanup did: the space freed as the screen's one figure, what
/// went to the Trash and what was deleted, what failed and why, and the
/// ways back (Put Back, Cleanup History).
struct CleanResultView: View {
    let report: CleanReport
    /// Whether this cleanup's items are still in the Trash; nil while
    /// that's being checked.
    let canPutBack: Bool?
    let putBackReport: PutBackReport?
    /// Another user run holds the gate: Put Back and Empty Trash wait.
    var busy = false
    var putBack: () -> Void = {}
    var emptyTrash: () -> Void = {}
    var done: () -> Void = {}
    var history: () -> Void = {}
    /// Off for snapshots, which can't draw a scroll view's content.
    var scrolls = true

    /// Counts up from zero to what was freed when live; starts at the final
    /// value when `scrolls == false` (static snapshots) so renders never show 0.
    @State private var shownFreed: Int64

    init(report: CleanReport, canPutBack: Bool?, putBackReport: PutBackReport?, busy: Bool = false,
         putBack: @escaping () -> Void = {}, emptyTrash: @escaping () -> Void = {},
         done: @escaping () -> Void = {}, history: @escaping () -> Void = {}, scrolls: Bool = true) {
        self.report = report
        self.canPutBack = canPutBack
        self.putBackReport = putBackReport
        self.busy = busy
        self.putBack = putBack
        self.emptyTrash = emptyTrash
        self.done = done
        self.history = history
        self.scrolls = scrolls
        _shownFreed = State(initialValue: scrolls ? 0 : report.freed)
    }

    private var cleaned: [CleanOutcome] { report.outcomes.filter(\.succeeded) }
    private var inPlaceCount: Int {
        cleaned.count {
            switch $0.item.action {
            case .command, .vacuum: true
            default: false
            }
        }
    }
    private var deletedPermanently: Int64 {
        let permanentRun = report.record?.permanent ?? false
        return cleaned.filter { outcome in
            guard outcome.moves.isEmpty, outcome.note == nil else { return false }
            switch outcome.item.action {
            case .emptyTrash: return true
            case .command, .vacuum, .uninstall: return false
            case .remove, .contents: return permanentRun
            }
        }.reduce(0) { $0 + $1.item.bytes }
    }
    /// What's worth knowing, each thing once however many items say it.
    private var notes: [String] {
        var seen = Set<String>()
        var notes = report.outcomes.compactMap(\.note).filter { seen.insert($0).inserted }
        if let shortfall = report.shortfall { notes.append(shortfall) }
        return notes
    }

    var body: some View {
        Group {
            if scrolls {
                ScrollView { content }
            } else {
                content
            }
        }
        .onAppear {
            Motion.with(Motion.figure) { shownFreed = report.freed }
        }
        .onChange(of: report.freed) { _, freed in
            Motion.with(Motion.figure) { shownFreed = freed }
        }
    }

    private var content: some View {
            VStack(alignment: .leading, spacing: Theme.Space.gap + 6) {
                hero
                tally
                if let putBackReport, putBackReport.recordID == report.record?.id {
                    PutBackSummary(report: putBackReport)
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .chartSurface(radius: Theme.Radius.row)
                } else if report.movedToTrash > 0 {
                    trashActions
                }
                if !notes.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(notes, id: \.self) { note in
                            Label(note, systemImage: "info.circle")
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                if !report.failures.isEmpty {
                    failures
                }
                VStack(spacing: 8) {
                    Button(action: done) {
                        Text("Done").frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.inkLarge)
                    .keyboardShortcut(.defaultAction)
                    Button("Cleanup History", action: history)
                        .buttonStyle(.textLink)
                        .font(.callout)
                }
                .frame(maxWidth: .infinity)
                .padding(.top, 4)
            }
            .padding(16)
    }

    private var hero: some View {
        VStack(alignment: .leading, spacing: 4) {
            Label(heroBadgeTitle,
                  systemImage: report.failures.isEmpty ? "checkmark.seal.fill" : "exclamationmark.triangle")
                .font(.headline)
                .foregroundStyle(report.failures.isEmpty ? AnyShapeStyle(Theme.verdictSafe) : AnyShapeStyle(Theme.verdictCaution))
            if report.freed > 0 {
                Sounding(bytes: shownFreed, font: Theme.hero(36))
                Text("of space recovered on disk")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            } else if report.movedToTrash > 0 {
                Sounding(bytes: report.movedToTrash, font: Theme.hero(34))
                Text("moved to the Trash — empty it to reclaim space")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else if inPlaceCount > 0 {
                Text("Maintenance completed")
                    .font(.title2.weight(.semibold))
                Text("Tool cleanup and compaction finished. The disk measured the same available space.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Text("No space recovered yet")
                    .font(.title2.weight(.semibold))
                Text("The disk measured the same available space as before.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.top, 8)
        .accessibilityElement(children: .combine)
    }

    private var heroBadgeTitle: String {
        if !report.failures.isEmpty { return "Cleaned, with problems" }
        if report.freed > 0 { return "Space freed" }
        if report.movedToTrash > 0 { return "Moved to Trash" }
        return "Completed"
    }

    private var tally: some View {
        VStack(spacing: 0) {
            tallyRow("Processed", value: "\(cleaned.count) of \(report.outcomes.count) item\(report.outcomes.count == 1 ? "" : "s")",
                     bytes: nil)
            if report.movedToTrash > 0 {
                Hairline()
                tallyRow("Moved to Trash", value: nil, bytes: report.movedToTrash)
            }
            if inPlaceCount > 0 {
                Hairline()
                tallyRow("In-place maintenance", value: "\(inPlaceCount) \(inPlaceCount == 1 ? "task" : "tasks")", bytes: nil)
            }
            if deletedPermanently > 0 {
                Hairline()
                tallyRow("Deleted permanently", value: nil, bytes: deletedPermanently)
            }
        }
        .padding(.horizontal, 12)
        .chartSurface(radius: Theme.Radius.row)
    }

    private func tallyRow(_ title: String, value: String?, bytes: Int64?) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(title).font(.callout)
            Spacer(minLength: 8)
            if let value {
                Text(value).font(.callout).monospacedDigit().foregroundStyle(.secondary)
            }
            if let bytes {
                ByteColumn(bytes: bytes, width: 80, font: Theme.soundingSmall)
            }
        }
        .padding(.vertical, 8)
        .accessibilityElement(children: .combine)
    }

    private var trashActions: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("\(report.movedToTrash.bytes) is in the Trash and still uses space until you empty it.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                if canPutBack == true {
                    Button("Put Back", systemImage: "arrow.uturn.backward", action: putBack)
                        .help("Move everything this cleanup put in the Trash back where it was")
                }
                Button("Empty Trash…", role: .destructive, action: emptyTrash)
                    .help("Permanently delete everything in the Trash")
            }
            .buttonStyle(.bordered)
            .disabled(busy)
        }
    }

    private var failures: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Not cleaned").font(.headline)
            VStack(spacing: 0) {
                ForEach(Array(report.failures.enumerated()), id: \.element.id) { index, failure in
                    if index > 0 { Hairline(leading: 26) }
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Image(systemName: "exclamationmark.circle")
                            .foregroundStyle(.secondary)
                            .frame(width: 18)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(failure.item.name).font(.callout.weight(.medium))
                            Text(failure.error ?? "It couldn't be cleaned. Try again, or remove it in Finder.")
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: 6)
                        ByteColumn(bytes: failure.item.bytes, width: 70, font: Theme.soundingSmall, dimmed: true)
                    }
                    .padding(.vertical, 8)
                    .accessibilityElement(children: .combine)
                }
            }
            .padding(.horizontal, 12)
            .chartSurface(radius: Theme.Radius.row)
            // Emptying the Trash isn't a list item, so only list items
            // that failed are still there to try again.
            if report.failures.contains(where: { $0.item.action != .emptyTrash }) {
                Text("They stay ticked, so you can try again.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
    }
}

/// What Put Back did: how much came back, and what stayed in the Trash.
/// Draws no surface of its own; the caller places it.
struct PutBackSummary: View {
    let report: PutBackReport

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label(report.restored > 0 ? "Put back \(report.restored) item\(report.restored == 1 ? "" : "s")" : "Nothing was put back",
                  systemImage: "arrow.uturn.backward.circle")
                .font(.callout.weight(.medium))
            ForEach(Array(report.problems.enumerated()), id: \.offset) { _, problem in
                Text(problem)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }
}
