import AppKit
import SwiftUI

/// Everything that can go, on one page: tick, clean, see what came back.
/// Opens over whatever screen asked for it and leaves when it's done.
struct CleanupView: View {
    let model: AppModel
    let explore: (String) -> Void
    let close: () -> Void

    /// Nil shows every kind.
    @State private var filter: CleanupSection?
    @State private var query = ""
    @FocusState private var searchFocused: Bool
    /// Groups showing every row.
    @State private var expanded: Set<CleanupGroup> = []
    /// Worked out when the engines find something new or a verdict changes.
    @State private var candidates: [CleanupCandidate] = []
    @State private var lines: [CleanupGroup: [CleanupLine]] = [:]
    /// What the knowledge base says about the listed places, by path.
    @State private var explanations: [String: KnowledgeExplanation] = [:]
    @State private var permanently = false
    @State private var confirming = false
    @State private var confirmingEmptyTrash = false
    /// What was ready when Clean was pressed: nothing else is cleaned.
    @State private var confirmed: [PlanItem] = []
    /// What this page started and is still waiting on. The model's run
    /// state (`isCleaning`) is the source of truth; this only covers the
    /// moments around a run the model doesn't flag: stopping a background
    /// update first, and the reload after the run before its report lands.
    @State private var started: StartedRun?
    /// Whether the last report's items are still in the Trash; checked
    /// off the main thread (it looks at the disk).
    @State private var canPutBack: Bool?
    @Environment(\.openSettings) private var openSettings

    private enum StartedRun { case clean, putBack, emptyTrash }
    private enum Phase: Equatable { case choosing, working, result }

    /// Rows a long group shows before "Show All".
    private static let shortList = 12

    private var phase: Phase {
        if model.isCleaningObserved || started != nil { return .working }
        return model.lastClean == nil ? .choosing : .result
    }

    private var isSearching: Bool { !query.trimmingCharacters(in: .whitespaces).isEmpty }

    var body: some View {
        let phase = phase
        ZStack {
            switch phase {
            case .choosing: choosing
            case .working: working
            case .result: if let report = model.lastClean { result(report) }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .transition(.opacity.animation(Motion.animation(Motion.state)))
        .animation(Motion.animation(Motion.state), value: phase)
        .onAppear { permanently = model.preferences.deletePermanentlyByDefault }
        .onChange(of: model.preferences.deletePermanentlyByDefault) { permanently = $1 }
        .task(id: model.lastClean?.record?.id) {
            canPutBack = nil
            guard let record = model.lastClean?.record else { return }
            canPutBack = await Task.detached(priority: .userInitiated) { record.canPutBack }.value
        }
        .confirmationDialog(CleanConsequences(confirmed, permanently: permanently).question, isPresented: $confirming) {
            let consequences = CleanConsequences(confirmed, permanently: permanently)
            Button(consequences.confirm, role: consequences.isIrreversible ? .destructive : nil) {
                let ids = Set(confirmed.map(\.id))
                start(.clean) { await model.cleanPlan(permanently: permanently, reviewedIDs: ids) }
            }
        } message: {
            let consequences = CleanConsequences(confirmed, permanently: permanently)
            Text("\(consequences.summary).\n\n\(consequences.undo)")
        }
        .confirmationDialog("Empty the Trash permanently?", isPresented: $confirmingEmptyTrash) {
            Button("Empty Trash Permanently", role: .destructive) {
                start(.emptyTrash) { await model.emptyTrash() }
            }
        } message: {
            Text("Everything in the Trash (including items on connected drives and files you trashed yourself) is deleted permanently. This can't be undone.")
        }
    }

    /// Runs `work` and covers the moments around it (see `started`).
    private func start(_ run: StartedRun, _ work: @escaping @MainActor () async -> Void) {
        started = run
        Task {
            await work()
            started = nil
            if run == .clean { permanently = model.preferences.deletePermanentlyByDefault }
        }
    }

    // MARK: Choosing

    private var choosing: some View {
        let shown = shownLines
        return ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.section) {
                if CleanupGroup.allCases.allSatisfy({ shown[$0, default: []].isEmpty }) {
                    nothing
                } else {
                    ForEach(CleanupGroup.allCases) { group in
                        if let rows = shown[group], !rows.isEmpty { section(group, rows) }
                    }
                }
                if model.measuring > 0 {
                    ChartSection(title: "Measuring \(model.measuring) item\(model.measuring == 1 ? "" : "s")", padded: false) {
                        SkeletonRows(count: min(model.measuring, 4)).padding(.horizontal, Theme.Space.inset)
                    }
                }
            }
            .frame(maxWidth: Theme.Space.contentMax, alignment: .leading)
            .padding(.horizontal, Theme.Space.pageX)
            .padding(.top, 18)
            .padding(.bottom, Theme.Space.section)
            .frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        .safeAreaInset(edge: .top, spacing: 0) { filterStrip }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            CleanupFooter(ready: model.readyItems, waiting: model.plan.count - model.readyItems.count,
                          permanently: $permanently, busy: model.isBusyWithUserWork, progress: model.scanProgress) {
                confirmed = model.readyItems
                confirming = true
            }
        }
        .toolbar {
            ToolbarItem {
                Menu("Cleanup Options", systemImage: "plus") {
                    Button("Add Files or Folders…", systemImage: "plus") { choose() }
                    Button("Check Everything Again", systemImage: "arrow.clockwise") {
                        model.refreshSafety()
                        Task { await model.loadAppCaches() }
                        Task { await model.loadMedia() }
                    }
                    Divider()
                    Button("Untick Everything") { Motion.with(Motion.exit) { model.clearPlan() } }
                        .disabled(model.plan.isEmpty)
                }
                .help("Add something to clean, or check again")
            }
        }
        .searchable(text: $query, placement: .toolbar, prompt: "Filter Cleanup")
        .searchFocused($searchFocused)
        .onAppear {
            applyRequestedSection()
            focusSearchIfRequested()
        }
        .onChange(of: model.searchRequested) { focusSearchIfRequested() }
        .onChange(of: model.requestedCleanupSection) { applyRequestedSection() }
        .task(id: FoundKey(cleanup: model.groupTotals, count: model.cleanup.count, stamp: model.cleanupStamp,
                           appCaches: model.appCaches, media: model.media)) { await gather() }
        .onChange(of: model.plannedPaths) { regroup() }
    }

    private var shownLines: [CleanupGroup: [CleanupLine]] {
        isSearching ? lines.mapValues { CleanupLines.filter($0, by: query) } : lines
    }

    private func applyRequestedSection() {
        guard let requested = model.requestedCleanupSection else { return }
        pick(requested)
        model.requestedCleanupSection = nil
    }

    private func pick(_ section: CleanupSection?) {
        Motion.with(Motion.layout) { filter = section }
        if let id = section?.telemetryID { model.noteSectionViewed(id) }
        regroup()
    }

    private func focusSearchIfRequested() {
        guard model.searchRequested else { return }
        model.searchRequested = false
        Task { searchFocused = true }
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.treatsFilePackagesAsDirectories = false
        panel.directoryURL = URL(fileURLWithPath: NSHomeDirectory())
        panel.prompt = "Add"
        if panel.runModal() == .OK {
            let urls = panel.urls
            Task { await model.add(urls: urls) }
        }
    }

    // MARK: What's on the page

    private func gather() async {
        var found = model.cleanup.map { CleanupCandidate(result: $0, section: CleanupSection($0.target.category)) }
        let listed = found.map(\.result.target)
        func add(_ name: String, _ path: String, _ bytes: Int64, _ action: CleanAction, _ section: CleanupSection, app: String?, parent: String?) {
            // Another engine may list the same folder, or one around it.
            guard parent != nil || !listed.contains(where: {
                $0.path == path || Catalog.covers($0.path, action: $0.action ?? .remove, path)
            }) else { return }
            var result = ScanResult(target: Target(name: name, path: path, category: .caches, action: action), bytes: bytes)
            result.takeMeasurement()
            found.append(CleanupCandidate(result: result, section: section, app: app, parent: parent))
        }
        for app in model.appCaches ?? [] {
            for folder in app.folders {
                add(folder.title(appName: app.name), folder.path, folder.bytes, folder.action, .caches, app: app.name, parent: folder.coveredBy)
            }
        }
        for location in model.media ?? [] {
            guard let item = location.planCandidate else { continue }
            add(item.name, item.path, item.bytes, item.action, .media, app: nil, parent: location.coveredBy)
        }
        await model.assessAhead(found.map(\.result))
        guard !Task.isCancelled else { return }
        candidates = found
        regroup()
        let paths = found.filter { $0.section != .artifacts }.map(\.id)
        let known = await Knowledge.explainAsync(paths: paths)
        guard !Task.isCancelled else { return }
        explanations = known
    }

    private func regroup() {
        let shown = candidates.filter { filter == nil || $0.section == filter }
        let guides = filter == nil || filter == .media ? (model.media ?? []).filter { !$0.canAddToPlan } : []
        let all = Set(candidates.map(\.id))
        // Picked elsewhere, so no filter names it.
        let picked = filter == nil ? model.plan.filter { !all.contains($0.path) } : []
        let next = CleanupLines.make(shown, guides: guides, picked: picked) { model.listItem(for: $0)?.safety.level }
        if lines.isEmpty { lines = next } else { Motion.with(Motion.layout) { lines = next } }
    }

    // MARK: Filters

    private var filterStrip: some View {
        let present = Set(candidates.map(\.section)).union((model.media ?? []).isEmpty ? [] : [.media])
        return ScrollView(.horizontal, showsIndicators: false) {
            GlassEffectContainer(spacing: 8) {
                HStack(spacing: 6) {
                    chip("All", nil)
                    ForEach(CleanupSection.allCases.filter { present.contains($0) || filter == $0 }) { section in
                        chip(section.title(staleMonths: model.preferences.staleMonths), section)
                    }
                }
                .padding(.horizontal, Theme.Space.pageX)
                .padding(.vertical, 8)
            }
        }
        .frame(maxWidth: .infinity)
        .background(Theme.water.opacity(0.92))
        .overlay(alignment: .bottom) { ChartDivider() }
        .animation(Motion.animation(Motion.feedback), value: filter)
    }

    private func chip(_ title: String, _ section: CleanupSection?) -> some View {
        let isOn = filter == section
        return Button { pick(section) } label: {
            Text(title)
                .font(.callout.weight(isOn ? .semibold : .regular))
                .padding(.horizontal, 11)
                .padding(.vertical, 5)
                .contentShape(.capsule)
        }
        .buttonStyle(.plain)
        .glassEffect(isOn ? .regular.tint(Theme.sea.opacity(0.24)).interactive() : .regular.interactive(), in: .capsule)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    // MARK: Groups

    @ViewBuilder private var nothing: some View {
        if isSearching {
            EmptyChart(symbol: "magnifyingglass", title: "Nothing matches “\(query)”",
                       message: "Try part of an app's name, a folder's name or its path.") {
                Button("Clear Search") { query = "" }.buttonStyle(.bordered)
            }
        } else if model.isLoadingSuggestions || candidates.isEmpty && !model.cleanup.isEmpty {
            ChartSection(title: "Looking for what can go", padded: false) {
                SkeletonRows(count: 6).padding(.horizontal, Theme.Space.inset)
            }
        } else if let filter {
            EmptyChart(symbol: "checkmark", title: "Nothing in \(filter.title(staleMonths: model.preferences.staleMonths))",
                       message: "Ballast looks again after every scan.") {
                Button("Show Everything") { pick(nil) }.buttonStyle(.bordered)
            }
        } else {
            EmptyChart(symbol: "checkmark", title: "Nothing to clean",
                       message: "Caches and build files show up here as apps and tools make them. You can also add files yourself, or drop them here from Finder.") {
                Button("Add Files or Folders…") { choose() }.buttonStyle(.bordered)
            }
            VerdictLegend()
        }
    }

    private func section(_ group: CleanupGroup, _ rows: [CleanupLine]) -> some View {
        let showsAll = isSearching || expanded.contains(group) || rows.count <= Self.shortList + 2
        let shown = showsAll ? rows : Array(rows.prefix(Self.shortList))
        let results = rows.flatMap(\.results)
        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(group.title).font(.title3.weight(.semibold))
                    Text(group.note).font(.callout).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                if group == .ready { selectMenu(results) }
            }
            .padding(.horizontal, 4)

            VStack(spacing: 0) {
                ForEach(shown) { line in
                    VStack(spacing: 0) {
                        if line.id != shown.first?.id { Hairline(leading: 34) }
                        lineView(line, in: group)
                    }
                    .transition(.row)
                }
                if !isSearching, rows.count > Self.shortList + 2 {
                    Hairline(leading: 34)
                    ShowMoreButton(total: rows.count, expanded: showsAll) {
                        Motion.with(showsAll ? Motion.exit : Motion.layout) {
                            if showsAll { expanded.remove(group) } else { expanded.insert(group) }
                        }
                    }
                }
            }
            .padding(.horizontal, Theme.Space.inset)
            .chartSurface()
        }
        .transition(.row)
    }

    private func selectMenu(_ results: [ScanResult]) -> some View {
        Menu("Select") {
            Button("Everything Ready") { set(results, true) }
            Button("Nothing") { set(results, false) }
            Divider()
            Button("Only Build Files Older Than 3 Months") {
                let cutoff = Int64(Date.now.addingTimeInterval(-90 * 86_400).timeIntervalSince1970)
                set(results, false)
                set(results.filter { $0.kind != nil && $0.newest > 0 && $0.newest < cutoff }, true)
            }
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .foregroundStyle(Theme.sea)
        .fixedSize()
    }

    private func set(_ results: [ScanResult], _ on: Bool) {
        Motion.with(Motion.feedback) {
            for result in results { tick(result).wrappedValue = on }
        }
    }

    @ViewBuilder
    private func lineView(_ line: CleanupLine, in group: CleanupGroup) -> some View {
        switch line.content {
        case .row(let result):
            row(result, canTick: line.canTick)
        case .group(let title, let symbol, let kind, let rows):
            CleanupFold(title: title, symbol: symbol, summary: summary(rows, kind: kind),
                        bytes: .total(rows.map(\.reclaim)),
                        // Your call is a decision per row, never per fold.
                        ticks: group == .yourCall ? [] : rows.map(tick),
                        waitsFor: group == .quitFirst ? onlyApp(rows) : nil, quit: { quit($0, for: rows) },
                        rule: kind.map(rule), forceExpanded: isSearching) {
                ForEach(rows) { result in
                    Hairline()
                    row(result, canTick: line.canTick)
                }
            }
        case .parts(let result, let inside):
            CleanupFold(title: result.target.name, symbol: "archivebox",
                        summary: "\(homeRelative(result.target.path)) · \(inside.count) app\(inside.count == 1 ? "" : "s") can be cleaned on \(inside.count == 1 ? "its" : "their") own",
                        bytes: result.reclaim, ticks: line.canTick && group != .yourCall ? [tick(result)] : [],
                        forceExpanded: isSearching) {
                ForEach(inside) { part in
                    Hairline()
                    row(part, canTick: true)
                }
            }
        case .guide(let location):
            GuideRow(location: location, reveal: { Finder.reveal(location.path) },
                     openApp: { location.appName.map { AppOpener.open($0, fallback: location.path) } })
        case .picked(let item):
            CleanupRow(name: item.name, path: item.path, bytes: item.bytes, reclaim: item.reclaim, item: item,
                       tick: Binding(get: { item.isReady }, set: { on in
                           Motion.with(Motion.feedback) {
                               if item.safety.level == .caution { model.setIncluded(item, on) } else if !on { model.removeFromPlan(item) }
                           }
                       }),
                       actions: CleanupRowActions(quit: { model.quit($0) }, explore: { explore(item.path) },
                                                  remove: { Motion.with(Motion.exit) { model.removeFromPlan(item) } }))
        }
    }

    private func row(_ result: ScanResult, canTick: Bool) -> some View {
        let path = result.target.path
        let item = model.listItem(for: result)
        return CleanupRow(name: result.target.name, path: path, bytes: result.bytes, reclaim: result.reclaim, item: item,
                          tick: canTick && item?.safety.level != .blocked ? tick(result) : nil,
                          covered: !model.isPlanned(path) && model.isPlannedOrCovered(path),
                          explanation: explanations[path],
                          newest: result.kind != nil || result.target.category == .stale ? result.newest : nil,
                          command: result.target.hint,
                          actions: CleanupRowActions(quit: { quit($0, for: [result]) }, explore: { explore(path) }))
    }

    private func summary(_ rows: [ScanResult], kind: ArtifactKind?) -> String {
        guard let kind else { return "\(rows.count) items" }
        return "\(rows.count) folder\(rows.count == 1 ? "" : "s") · back with \(kind.rebuild)"
    }

    private func rule(_ kind: ArtifactKind) -> (title: String, help: String, open: () -> Void) {
        let rule = model.autoClean.rule(for: kind)
        return (rule.enabled ? "Auto: after \(rule.days) day\(rule.days == 1 ? "" : "s")" : "Auto-clean…",
                rule.enabled ? "Change this rule in Settings" : "Clean these automatically when a project goes unused",
                {
                    SettingsTab.select(.autoClean)
                    openSettings()
                })
    }

    private func onlyApp(_ rows: [ScanResult]) -> RunningApp? {
        let apps = Set(rows.compactMap { model.listItem(for: $0)?.safety.app })
        return apps.count == 1 ? apps.first : nil
    }

    /// Quitting the app is asking for its caches to go: they're ticked, and
    /// turn ready once it's closed.
    private func quit(_ app: RunningApp, for rows: [ScanResult]) {
        set(rows, true)
        model.quit(app)
    }

    /// A row's checkbox: on the list, and looked at where that's needed.
    /// Ticking a "check before cleaning" row is the look.
    private func tick(_ result: ScanResult) -> Binding<Bool> {
        let path = result.target.path
        return Binding {
            if let planned = model.plan.first(where: { $0.path == path }) {
                return planned.safety.level != .caution || planned.included
            }
            return model.isPlannedOrCovered(path)
        } set: { on in
            let planned = model.plan.first { $0.path == path }
            if on {
                if planned == nil, !model.isPlannedOrCovered(path) { model.toggle(result) }
                if let item = model.plan.first(where: { $0.path == path }), item.safety.level == .caution {
                    model.setIncluded(item, true)
                }
            } else if let planned {
                model.removeFromPlan(planned)
            }
        }
    }

    // MARK: Working and result

    private var working: some View {
        let cannotStop = started == .putBack || started == .emptyTrash
        return CleaningProgress(
            progress: model.scanProgress,
            items: cannotStop ? [] : confirmed.isEmpty ? model.readyItems : confirmed,
            // Reopened mid-run: the run's own title says whether it's a cleanup.
            itemsFromTitle: started == nil,
            fallbackTitle: fallbackTitle,
            stop: cannotStop || !model.isCleaningObserved ? nil : { model.cancelScan() }
        )
        .frame(maxWidth: 620)
        .padding(.vertical, 24)
    }

    private var fallbackTitle: String {
        switch started {
        case .clean?: model.isCleaningObserved ? "Cleaning" : "Getting ready to clean"
        case .putBack?: "Putting back"
        case .emptyTrash?: "Emptying the Trash"
        case nil: "Cleaning"
        }
    }

    private func result(_ report: CleanReport) -> some View {
        CleanResultView(
            report: report,
            canPutBack: canPutBack,
            putBackReport: model.putBackReport,
            busy: model.isBusyWithUserWork,
            putBack: {
                guard let record = report.record else { return }
                start(.putBack) { await model.putBack(record.id) }
            },
            emptyTrash: { confirmingEmptyTrash = true },
            done: {
                model.dismissCleanReport()
                confirmed = []
                close()
            },
            history: { model.isHistoryShown = true }
        )
    }
}

/// The page's one figure and one button: what's ticked, what happens to
/// it, and Clean.
struct CleanupFooter: View {
    let ready: [PlanItem]
    /// Ticked, but still waiting on an open app or a look.
    let waiting: Int
    @Binding var permanently: Bool
    var busy = false
    var progress: ScanProgressModel?
    var clean: () -> Void = {}

    var body: some View {
        let consequences = CleanConsequences(ready, permanently: permanently)
        VStack(spacing: 0) {
            ChartDivider()
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .center, spacing: Theme.Space.gap) {
                    figure(consequences)
                    Spacer(minLength: Theme.Space.gap)
                    controls(consequences)
                }
                VStack(alignment: .leading, spacing: 12) {
                    figure(consequences)
                    controls(consequences)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxWidth: Theme.Space.contentMax)
            .padding(.horizontal, Theme.Space.pageX)
            .padding(.vertical, 14)
        }
        .frame(maxWidth: .infinity)
        .background(Theme.water)
    }

    private func figure(_ consequences: CleanConsequences) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            if ready.isEmpty {
                Text("Nothing ticked").font(.title3.weight(.semibold))
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    if consequences.reclaim.isKnown {
                        if !consequences.reclaim.isExact {
                            Text(consequences.reclaim.atLeast == nil ? "up to" : "at least").foregroundStyle(.secondary)
                        }
                        Sounding(bytes: consequences.reclaim.atLeast ?? consequences.reclaim.most, font: Theme.hero(26))
                    } else {
                        Text("Size not known").font(.title3.weight(.semibold))
                    }
                }
                Text(consequences.summary)
                    .foregroundStyle(consequences.isIrreversible ? AnyShapeStyle(Theme.destructive) : AnyShapeStyle(.secondary))
                    .monospacedDigit()
            }
            if waiting > 0 {
                Text("\(waiting) more ticked, waiting on an open app or your check")
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }
            if busy, let progress { BusyNote(progress: progress) }
        }
        .font(.callout)
        .accessibilityElement(children: .combine)
    }

    private func controls(_ consequences: CleanConsequences) -> some View {
        HStack(spacing: 14) {
            Picker("When cleaning", selection: $permanently) {
                Text("Move to Trash").tag(false)
                Text("Delete Now").tag(true)
            }
            .pickerStyle(.menu)
            .labelsHidden()
            .fixedSize()
            .help(consequences.undo)

            Group {
                if consequences.isIrreversible {
                    Button("Clean…", action: clean).buttonStyle(.inkDestructiveLarge)
                } else {
                    Button("Clean…", action: clean).buttonStyle(.inkLarge)
                }
            }
            .disabled(ready.isEmpty || busy)
            .keyboardShortcut(.return, modifiers: .command)
            .help(consequences.undo)
        }
        .fixedSize()
    }
}

/// The four verdicts, by shape, for an empty page.
struct VerdictLegend: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Ballast checks every item so cleaning never breaks an app:")
                .foregroundStyle(.secondary)
            ForEach([Safety.Level.safe, .quitFirst, .caution, .blocked], id: \.self) { level in
                // A fixed mark column, so the titles line up whatever the
                // symbol's width.
                HStack(spacing: 8) {
                    SafetyMark(level: level)
                        .frame(width: 20)
                        .accessibilityHidden(true)
                    Text(level.title)
                }
            }
        }
        .font(.callout)
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .combine)
    }
}

/// Why Clean waits, read from the running job's live progress so only
/// this line redraws as it changes.
private struct BusyNote: View {
    let progress: ScanProgressModel

    var body: some View {
        let title = progress.status.map { $0.title.prefix(1).lowercased() + $0.title.dropFirst() } ?? "the current task"
        Text("Clean is available once \(title) finishes.").foregroundStyle(.secondary)
    }
}

/// Changes when an engine finds something new or a verdict changes.
private struct FoundKey: Equatable {
    let cleanup: [Category: Int64]
    let count: Int
    let stamp: Int
    let appCaches: [AppCacheBreakdown]?
    let media: [MediaLocation]?
}
