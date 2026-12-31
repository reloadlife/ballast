import AppKit
import BallastCore
import SwiftUI

/// Full-window live System Monitor & control center: CPU (aggregate + per-core
/// P/E bars + load averages), Memory (binary composition + swap + pressure),
/// persistent scrubbable History & Spike Timeline, Network & Disk I/O sparklines,
/// Battery hardware health/watts/cycles/temp, Keep Awake (IOKit power assertion),
/// sampling pause/cadence, topbar readout controls, expandable App Groups,
/// Suspend/Resume (SIGSTOP/SIGCONT), and a deep Process Inspector sheet.
struct SystemMonitorView: View {
    let model: AppModel
    @State private var monitor = SystemMonitor.shared
    @State private var viewMode: ActivityViewMode = .apps
    @State private var processSort: ProcessSort = .cpu
    @State private var activityFilter: ActivityFilter = .all
    @State private var processSearch = ""
    @State private var expandedGroups: Set<String> = []
    @State private var showAllRows = false
    @State private var inspectedDetails: ProcessDetails?
    @State private var showTopbarPopover = false
    @State private var copiedDiagnostics = false
    @State private var historyMetric: HistoryMetric = .cpu
    @State private var confirmClearHistory = false
    @State private var showAllSensors = false
    @State private var customFanTargets: [Int: Double] = [:]
    @FocusState private var searchFocused: Bool
    @State private var pendingForceQuitProcess: ProcessReading?
    @State private var pendingForceQuitGroup: AppResourceGroup?

    enum ActivityViewMode: String, CaseIterable, Identifiable {
        case apps = "Apps"
        case processes = "Processes"
        var id: Self { self }
    }

    enum ProcessSort: String, CaseIterable, Identifiable {
        case cpu = "CPU"
        case memory = "Memory"
        case name = "Name"
        var id: Self { self }
    }

    enum ActivityFilter: String, CaseIterable, Identifiable {
        case all = "All"
        case highCPU = "High CPU"
        case highRAM = "High RAM"
        case suspended = "Paused"
        var id: Self { self }
    }

    enum HistoryMetric: String, CaseIterable, Identifiable {
        case cpu = "CPU"
        case memory = "Memory"
        case temp = "Temp"
        case network = "Network"
        case disk = "Disk I/O"
        case battery = "Battery"
        var id: Self { self }
    }

    private var snap: SystemSnapshot { monitor.snapshot }

    private var suspendedCount: Int {
        snap.allProcesses.count(where: \.isSuspended)
    }

    private var filteredGroups: [AppResourceGroup] {
        let query = processSearch.trimmingCharacters(in: .whitespacesAndNewlines)
        var list = snap.appGroups
        if !query.isEmpty {
            list = list.filter { group in
                group.name.localizedCaseInsensitiveContains(query)
                    || (group.bundlePath?.localizedCaseInsensitiveContains(query) ?? false)
                    || group.processes.contains {
                        $0.name.localizedCaseInsensitiveContains(query) || String($0.pid).contains(query)
                    }
            }
        }
        switch activityFilter {
        case .all: break
        case .highCPU: list = list.filter { $0.cpuPercent >= 10.0 }
        case .highRAM: list = list.filter { $0.memoryBytes >= 256 * 1024 * 1024 }
        case .suspended: list = list.filter(\.hasSuspendedProcess)
        }
        switch processSort {
        case .cpu:
            return list.sorted { ($0.cpuPercent, $0.memoryBytes) > ($1.cpuPercent, $1.memoryBytes) }
        case .memory:
            return list.sorted { ($0.memoryBytes, $0.cpuPercent) > ($1.memoryBytes, $1.cpuPercent) }
        case .name:
            return list.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        }
    }

    private var filteredProcesses: [ProcessReading] {
        let query = processSearch.trimmingCharacters(in: .whitespacesAndNewlines)
        var list = snap.allProcesses.isEmpty
            ? (processSort == .memory ? snap.topMemory : snap.topCPU)
            : snap.allProcesses
        if !query.isEmpty {
            list = list.filter {
                $0.name.localizedCaseInsensitiveContains(query)
                    || String($0.pid).contains(query)
                    || ($0.executablePath?.localizedCaseInsensitiveContains(query) ?? false)
            }
        }
        switch activityFilter {
        case .all: break
        case .highCPU: list = list.filter { $0.cpuPercent >= 10.0 }
        case .highRAM: list = list.filter { $0.memoryBytes >= 256 * 1024 * 1024 }
        case .suspended: list = list.filter(\.isSuspended)
        }
        switch processSort {
        case .cpu:
            return list.sorted { ($0.cpuPercent, $0.memoryBytes) > ($1.cpuPercent, $1.memoryBytes) }
        case .memory:
            return list.sorted { ($0.memoryBytes, $0.cpuPercent) > ($1.memoryBytes, $1.cpuPercent) }
        case .name:
            return list.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.section) {
                controlBar
                if !snap.culprits.isEmpty {
                    culpritsSection
                }
                vitalsHeroStrip
                PageColumns {
                    cpuSection
                    memorySection
                    ioAndPowerGrid
                } trailing: {
                    historySection
                    activitySection
                    thermalsAndFansSection
                }
            }
            .frame(maxWidth: Theme.Space.pageMax, alignment: .leading)
            .padding(.horizontal, Theme.Space.pageX)
            .padding(.vertical, 24)
            .frame(maxWidth: .infinity)
        }
        .background(alignment: .top) { ContourField(lines: 5, seed: 0x5157E3) }
        .onAppear { monitor.beginDetailedViewing() }
        .onDisappear { monitor.endDetailedViewing() }
        .onChange(of: model.searchRequested) {
            guard model.searchRequested else { return }
            model.searchRequested = false
            Task { searchFocused = true }
        }
        .sheet(item: $inspectedDetails) { details in
            ProcessInspectorSheet(
                details: details,
                onSuspend: {
                    monitor.suspendProcess(details.process)
                    inspectedDetails = nil
                },
                onResume: {
                    monitor.resumeProcess(details.process)
                    inspectedDetails = nil
                },
                onQuit: {
                    monitor.terminateProcess(details.process, force: false)
                    inspectedDetails = nil
                },
                onForceQuit: {
                    monitor.terminateProcess(details.process, force: true)
                    inspectedDetails = nil
                }
            )
        }
        .confirmationDialog(
            "Force quit \(pendingForceQuitProcess?.name ?? "process")?",
            isPresented: Binding(get: { pendingForceQuitProcess != nil }, set: { if !$0 { pendingForceQuitProcess = nil } }),
            presenting: pendingForceQuitProcess
        ) { process in
            Button("Force Quit", role: .destructive) {
                monitor.terminateProcess(process, force: true)
                pendingForceQuitProcess = nil
            }
            Button("Cancel", role: .cancel) { pendingForceQuitProcess = nil }
        } message: { process in
            Text("Unsaved changes in \(process.name) (PID \(process.pid)) may be lost.")
        }
        .confirmationDialog(
            "Force quit \(pendingForceQuitGroup?.name ?? "app")?",
            isPresented: Binding(get: { pendingForceQuitGroup != nil }, set: { if !$0 { pendingForceQuitGroup = nil } }),
            presenting: pendingForceQuitGroup
        ) { group in
            Button("Force Quit", role: .destructive) {
                monitor.terminateGroup(group, force: true)
                pendingForceQuitGroup = nil
            }
            Button("Cancel", role: .cancel) { pendingForceQuitGroup = nil }
        } message: { group in
            Text("All \(group.processCount) process\(group.processCount == 1 ? "" : "es") belonging to \(group.name) will close immediately.")
        }
        .confirmationDialog(
            "Clear monitor history?",
            isPresented: $confirmClearHistory
        ) {
            Button("Clear History", role: .destructive) { monitor.clearHistory() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Removes saved CPU, memory, network, disk, and spike incident history.")
        }
    }

    // MARK: Top Control Bar

    private var controlBar: some View {
        HStack(spacing: 10) {
            HStack(spacing: 8) {
                Circle()
                    .fill(monitor.isPaused ? Theme.verdictCaution : Theme.verdictSafe)
                    .frame(width: 7, height: 7)
                Text(monitor.chipName)
                    .font(.callout.weight(.semibold))
                    .lineLimit(1)
                if snap.cpu.coreCount > 0 || snap.memory.total > 0 {
                    Text([
                        snap.cpu.coreCount > 0 ? "\(snap.cpu.coreCount) cores" : nil,
                        snap.memory.total > 0 ? RateText.memory(snap.memory.total) : nil,
                    ].compactMap { $0 }.joined(separator: " · "))
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }

            Spacer(minLength: 8)

            HStack(spacing: 6) {
                Button {
                    monitor.isPaused.toggle()
                } label: {
                    Label(monitor.isPaused ? "Resume" : "Pause",
                          systemImage: monitor.isPaused ? "play.fill" : "pause.fill")
                        .font(.caption.weight(.medium))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .help(monitor.isPaused ? "Resume live sampling" : "Freeze live telemetry to inspect a spike")

                Menu {
                    ForEach(SystemMonitor.SampleCadence.allCases) { cadence in
                        Button {
                            monitor.sampleCadence = cadence
                        } label: {
                            HStack {
                                Text("Every \(cadence.rawValue)")
                                if monitor.sampleCadence == cadence {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                } label: {
                    Label(monitor.sampleCadence.rawValue, systemImage: "timer")
                        .font(.caption.weight(.medium).monospacedDigit())
                }
                .menuStyle(.borderedButton)
                .controlSize(.small)
                .fixedSize()
                .help("Live sampling interval")

                Button {
                    monitor.setKeepAwake(!monitor.keepAwake)
                } label: {
                    Label(monitor.keepAwake ? "Awake" : "Keep Awake",
                          systemImage: monitor.keepAwake ? "cup.and.saucer.fill" : "cup.and.saucer")
                        .font(.caption.weight(.medium))
                }
                .buttonStyle(.bordered)
                .tint(monitor.keepAwake ? Theme.sea : nil)
                .controlSize(.small)
                .help(monitor.keepAwake ? "Preventing idle display sleep — click to release" : "Prevent Mac from sleeping while open")

                Button {
                    showTopbarPopover.toggle()
                } label: {
                    Label("Topbar", systemImage: "menubar.rectangle")
                        .font(.caption.weight(.medium))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .popover(isPresented: $showTopbarPopover, arrowEdge: .bottom) {
                    topbarControlsPopover
                }
                .help("Configure live menu bar indicators")

                Button {
                    let report = monitor.diagnosticsSummary(model: model)
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(report, forType: .string)
                    copiedDiagnostics = true
                    Task {
                        try? await Task.sleep(for: .seconds(1.8))
                        copiedDiagnostics = false
                    }
                } label: {
                    Label(copiedDiagnostics ? "Copied" : "Copy Report",
                          systemImage: copiedDiagnostics ? "checkmark" : "doc.on.doc")
                        .font(.caption.weight(.medium))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .help("Copy live system diagnostics snapshot to clipboard")
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .chartSurface()
    }

    private var topbarControlsPopover: some View {
        @Bindable var bindableModel = model
        return VStack(alignment: .leading, spacing: 10) {
            Text("Menu Bar Readout")
                .font(.subheadline.weight(.semibold))
            Toggle("Show in menu bar", isOn: $bindableModel.preferences.showMenuBarItem)
            Divider()
            Group {
                Toggle("CPU meter", isOn: $bindableModel.preferences.menuBarShowsCPU)
                Toggle("Memory ring", isOn: $bindableModel.preferences.menuBarShowsMemory)
                Toggle("Free storage", isOn: $bindableModel.preferences.menuBarShowsFreeSpace)
                Toggle("Network rate", isOn: $bindableModel.preferences.menuBarShowsNetwork)
                Toggle("Hover to peek panel", isOn: $bindableModel.preferences.menuBarHoverOpens)
            }
            .disabled(!model.preferences.showMenuBarItem)
        }
        .toggleStyle(.switch)
        .controlSize(.small)
        .padding(14)
        .frame(width: 230)
    }

    // MARK: Culprits

    private var culpritsSection: some View {
        ChartSection(
            title: "Heavy load right now",
            note: "Apps and processes (including helpers) currently driving high CPU, memory, or thermal load."
        ) {
            VStack(spacing: 0) {
                ForEach(Array(snap.culprits.enumerated()), id: \.element.id) { index, culprit in
                    if index > 0 { ChartDivider(leading: 32) }
                    HStack(spacing: 10) {
                        if let path = culprit.group.bundlePath {
                            Image(nsImage: Icons.icon(for: path))
                                .resizable()
                                .frame(width: 22, height: 22)
                        } else {
                            Image(systemName: culprit.kind.symbol)
                                .foregroundStyle(Theme.hazard)
                                .frame(width: 22, height: 22)
                        }
                        VStack(alignment: .leading, spacing: 1) {
                            HStack(spacing: 6) {
                                Text(culprit.group.name).fontWeight(.semibold)
                                if culprit.group.processCount > 1 {
                                    Text("\(culprit.group.processCount) processes")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                            }
                            Text(culprit.summary)
                                .font(.callout.monospacedDigit())
                                .foregroundStyle(Theme.hazard)
                        }
                        Spacer()
                        if culprit.group.canTerminate {
                            Button("Quit") { monitor.terminateGroup(culprit.group, force: false) }
                                .buttonStyle(.bordered)
                                .controlSize(.small)
                            Button("Force Quit") { pendingForceQuitGroup = culprit.group }
                                .buttonStyle(.bordered)
                                .tint(.red)
                                .controlSize(.small)
                        }
                    }
                    .padding(.vertical, Theme.Space.rowY)
                }
            }
        }
    }

    // MARK: Hero vitals

    private var vitalsHeroStrip: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 175), spacing: 12)], spacing: 12) {
            heroTile(
                title: "CPU",
                value: "\(snap.cpu.percent)%",
                subtitle: "User \(Int((snap.cpu.user * 100).rounded()))% · Sys \(Int((snap.cpu.system * 100).rounded()))%",
                alert: snap.cpu.total >= 0.85,
                history: monitor.cpuHistory,
                tint: snap.cpu.total >= 0.85 ? Theme.hazard : Theme.sea
            )
            heroTile(
                title: "Memory",
                value: "\(snap.memory.percent)%",
                subtitle: snap.memory.total > 0
                    ? "\(RateText.memory(snap.memory.used)) of \(RateText.memory(snap.memory.total)) · \(snap.memory.pressure.title)"
                    : "Measuring…",
                alert: snap.memory.pressure != .normal,
                history: monitor.memoryHistory,
                tint: snap.memory.pressure != .normal ? Theme.hazard : Theme.depth[2]
            )
            heroTile(
                title: "Storage Free",
                value: model.totalBytes > 0 ? model.freeBytes.compactBytes : "—",
                subtitle: model.totalBytes > 0 ? "of \(model.totalBytes.compactBytes) on \(Paths.volumeName)" : Paths.volumeName,
                alert: model.isLowOnSpace,
                history: nil,
                tint: model.isLowOnSpace ? Theme.hazard : Theme.depth[3]
            )
            heroTile(
                title: "Network",
                value: RateText.bytesPerSecond(snap.network.downloadBytesPerSec),
                subtitle: "↑ \(RateText.bytesPerSecond(snap.network.uploadBytesPerSec))" + (snap.network.interfaceName.map { " · \($0)" } ?? ""),
                alert: false,
                history: monitor.netInHistory,
                maxValue: nil,
                tint: Theme.sea
            )
        }
    }

    private func heroTile(
        title: String,
        value: String,
        subtitle: String,
        alert: Bool,
        history: [Double]?,
        maxValue: Double? = 1.0,
        tint: Color
    ) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(title)
                    .font(.callout.weight(.medium))
                    .foregroundStyle(.secondary)
                Spacer()
                if alert {
                    Circle().fill(Theme.hazard).frame(width: 7, height: 7)
                }
            }
            Text(value)
                .font(Theme.hero(28))
                .foregroundStyle(alert ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                .lineLimit(1)
                .minimumScaleFactor(0.8)
            if let history {
                SparklineChart(values: history, maxValue: maxValue, tint: tint, lineWidth: 1.6, showEndDot: true)
                    .frame(height: 26)
            } else {
                SizeBar(fraction: model.totalBytes > 0 ? Double(model.usedBytes) / Double(model.totalBytes) : 0, tint: tint)
                    .frame(height: 6)
                    .padding(.vertical, 10)
            }
            Text(subtitle)
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .padding(Theme.Space.inset)
        .frame(maxWidth: .infinity, alignment: .leading)
        .chartSurface()
    }

    // MARK: Persistent History & Spike Timeline

    private var historySection: some View {
        let points = monitor.historyPoints
        let events = monitor.spikeEvents
        return ChartSection(
            title: "History",
            note: "Persisted telemetry across restarts. Hover the timeline to inspect past spikes and the top app at that moment."
        ) {
            HStack(spacing: 8) {
                Picker("Range", selection: $monitor.historyRange) {
                    ForEach(MonitorHistoryRange.allCases) { range in
                        Text(range.title).tag(range)
                    }
                }
                .pickerStyle(.segmented)
                .tint(Theme.control)
                .frame(width: 224)
                .labelsHidden()

                if !points.isEmpty || !events.isEmpty {
                    Button {
                        confirmClearHistory = true
                    } label: {
                        Image(systemName: "trash")
                            .font(.caption)
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .help("Clear saved monitor history")
                }
            }
        } content: {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 6) {
                    ForEach(HistoryMetric.allCases) { metric in
                        if metric == .battery && snap.battery == nil && !points.contains(where: { $0.batteryPercent != nil }) {
                            EmptyView()
                        } else if metric == .temp && snap.thermals.cpuTempC == nil && !points.contains(where: { $0.cpuTempC != nil }) {
                            EmptyView()
                        } else {
                            let active = historyMetric == metric
                            Button {
                                Motion.with(Motion.feedback) { historyMetric = metric }
                            } label: {
                                Text(metric.rawValue)
                                    .font(.caption.weight(active ? .semibold : .medium))
                                    .foregroundStyle(active ? AnyShapeStyle(Theme.onInk) : AnyShapeStyle(.secondary))
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 4)
                                    .background(active ? Theme.control : Color.primary.opacity(0.05), in: .capsule)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    Spacer()
                    if !points.isEmpty {
                        historySummaryPills(points: points)
                    }
                }

                if points.count < 2 {
                    HStack(spacing: 8) {
                        Image(systemName: "clock.arrow.circlepath")
                            .foregroundStyle(.secondary)
                        Text("Collecting history… Samples save every 15 seconds while Ballast is running and stay across restarts.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                    .padding(.vertical, 18)
                    .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    InteractiveHistoryChart(
                        points: points,
                        metric: historyMetric,
                        range: monitor.historyRange
                    )
                }

                if !events.isEmpty {
                    ChartDivider()
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("Recorded Spikes & Culprits")
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(.secondary)
                            Spacer()
                            Text("\(events.count) in \(monitor.historyRange.title)")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.tertiary)
                        }
                        VStack(spacing: 2) {
                            ForEach(events.prefix(8)) { event in
                                HStack(spacing: 8) {
                                    Circle()
                                        .fill(event.severity == .critical ? Theme.hazard : Theme.verdictCaution)
                                        .frame(width: 6.5, height: 6.5)
                                    Text(event.appName)
                                        .font(.caption.weight(.semibold))
                                        .lineLimit(1)
                                    Text(event.summary)
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(event.severity == .critical ? Theme.hazard : .secondary)
                                        .lineLimit(1)
                                    Spacer(minLength: 6)
                                    Text(formatEventTime(event.timestamp, range: monitor.historyRange))
                                        .font(.caption2.monospacedDigit())
                                        .foregroundStyle(.tertiary)
                                }
                                .padding(.horizontal, 6)
                                .padding(.vertical, 4)
                                .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                            }
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func historySummaryPills(points: [MonitorHistoryPoint]) -> some View {
        let stats: (peak: String, avg: String) = {
            switch historyMetric {
            case .cpu:
                let vals = points.map(\.cpuTotal)
                let peak = Int(((vals.max() ?? 0) * 100).rounded())
                let avg = Int(((vals.reduce(0, +) / Double(max(vals.count, 1))) * 100).rounded())
                return ("Peak \(peak)%", "Avg \(avg)%")
            case .memory:
                let vals = points.map(\.memoryFraction)
                let peak = Int(((vals.max() ?? 0) * 100).rounded())
                let avg = Int(((vals.reduce(0, +) / Double(max(vals.count, 1))) * 100).rounded())
                return ("Peak \(peak)%", "Avg \(avg)%")
            case .temp:
                let vals = points.compactMap(\.cpuTempC)
                let peak = vals.max() ?? 0
                let avg = vals.isEmpty ? 0 : vals.reduce(0, +) / Double(vals.count)
                return (String(format: "Peak %.0f°C", peak), String(format: "Avg %.0f°C", avg))
            case .network:
                let peak = points.map { max($0.netInBytesPerSec, $0.netOutBytesPerSec) }.max() ?? 0
                let avg = points.map(\.netInBytesPerSec).reduce(0, +) / Double(max(points.count, 1))
                return ("Peak \(RateText.bytesPerSecond(peak))", "Avg ↓\(RateText.bytesPerSecond(avg))")
            case .disk:
                let peak = points.map { max($0.diskReadBytesPerSec, $0.diskWriteBytesPerSec) }.max() ?? 0
                let avg = points.map { $0.diskReadBytesPerSec + $0.diskWriteBytesPerSec }.reduce(0, +) / Double(max(points.count, 1))
                return ("Peak \(RateText.bytesPerSecond(peak))", "Avg \(RateText.bytesPerSecond(avg))")
            case .battery:
                let vals = points.compactMap(\.batteryPercent)
                let hi = vals.max() ?? 0
                let lo = vals.min() ?? 0
                return ("High \(hi)%", "Low \(lo)%")
            }
        }()
        HStack(spacing: 8) {
            Text(stats.peak)
            Text("·").foregroundStyle(.quaternary)
            Text(stats.avg)
        }
        .font(.caption.monospacedDigit())
        .foregroundStyle(.secondary)
    }

    private func formatEventTime(_ date: Date, range: MonitorHistoryRange) -> String {
        if range == .d7 {
            return date.formatted(.dateTime.month(.abbreviated).day().hour().minute())
        }
        return date.formatted(.dateTime.hour().minute().second())
    }

    // MARK: CPU

    private var cpuSection: some View {
        ChartSection(title: "Processor", note: cpuNote) {
            VStack(alignment: .leading, spacing: 14) {
                SparklineChart(
                    values: monitor.cpuHistory,
                    maxValue: 1.0,
                    tint: snap.cpu.total >= 0.85 ? Theme.hazard : Theme.sea,
                    lineWidth: 2,
                    showEndDot: true
                )
                .frame(height: 64)

                HStack(spacing: 20) {
                    metricPair("User", "\(Int((snap.cpu.user * 100).rounded()))%")
                    metricPair("System", "\(Int((snap.cpu.system * 100).rounded()))%")
                    metricPair("Idle", "\(Int((snap.cpu.idle * 100).rounded()))%")
                    if snap.cpu.loadAverage.count == 3 {
                        metricPair("Load avg (1 / 5 / 15m)", snap.cpu.loadAverage.map { String(format: "%.2f", $0) }.joined(separator: "  "))
                    }
                    Spacer()
                    metricPair("Uptime", RateText.uptime(snap.uptime))
                }

                if !snap.cpu.perCore.isEmpty {
                    ChartDivider()
                    VStack(alignment: .leading, spacing: 8) {
                        Text(coreGroupTitle)
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(.secondary)
                        HStack(alignment: .bottom, spacing: 5) {
                            ForEach(Array(snap.cpu.perCore.enumerated()), id: \.offset) { idx, load in
                                VStack(spacing: 4) {
                                    GeometryReader { geo in
                                        VStack(spacing: 0) {
                                            Spacer(minLength: 0)
                                            RoundedRectangle(cornerRadius: 3, style: .continuous)
                                                .fill(load >= 0.85 ? Theme.hazard : (load >= 0.5 ? Theme.sea : Theme.depth[2]))
                                                .frame(height: max(geo.size.height * CGFloat(load), 3))
                                        }
                                    }
                                    .frame(height: 44)
                                    Text("\(idx + 1)")
                                        .font(.caption2.monospacedDigit())
                                        .foregroundStyle(.tertiary)
                                }
                                .help("Core \(idx + 1): \(Int((load * 100).rounded()))%")
                            }
                        }
                    }
                }
            }
        }
    }

    private var cpuNote: String {
        let cores = snap.cpu.coreCount
        if snap.cpu.performanceCores > 0 && snap.cpu.efficiencyCores > 0 {
            return "\(cores) logical cores (\(snap.cpu.performanceCores) performance, \(snap.cpu.efficiencyCores) efficiency)."
        }
        return cores > 0 ? "\(cores) logical cores." : "Live utilization across all cores."
    }

    private var coreGroupTitle: String {
        if snap.cpu.performanceCores > 0 && snap.cpu.efficiencyCores > 0 {
            return "Per-core load (\(snap.cpu.performanceCores)P + \(snap.cpu.efficiencyCores)E cores)"
        }
        return "Per-core load"
    }

    // MARK: Memory

    private var memorySection: some View {
        let mem = snap.memory
        return ChartSection(
            title: "Memory",
            note: "Pressure: \(mem.pressure.title) · Swap: \(RateText.memory(mem.swapUsed))"
                + (mem.swapTotal > 0 ? " of \(RateText.memory(mem.swapTotal))" : "")
        ) {
            VStack(alignment: .leading, spacing: 14) {
                MemoryCompositionBar(memory: mem, height: 12)

                SparklineChart(
                    values: monitor.memoryHistory,
                    maxValue: 1.0,
                    tint: mem.pressure != .normal ? Theme.hazard : Theme.depth[2],
                    lineWidth: 1.8,
                    showEndDot: true
                )
                .frame(height: 48)

                LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 12)], spacing: 10) {
                    memorySwatch("App Memory", bytes: mem.app, color: Theme.depth[4])
                    memorySwatch("Wired", bytes: mem.wired, color: Theme.depth[3])
                    memorySwatch("Compressed", bytes: mem.compressed, color: Theme.depth[2])
                    memorySwatch("Cached Files", bytes: mem.cached, color: Theme.depth[0])
                    memorySwatch("Available", bytes: mem.free, color: Theme.water, bordered: true)
                }
            }
        }
    }

    private func memorySwatch(_ label: String, bytes: UInt64, color: Color, bordered: Bool = false) -> some View {
        HStack(spacing: 8) {
            RoundedRectangle(cornerRadius: 3, style: .continuous)
                .fill(color)
                .overlay {
                    if bordered {
                        RoundedRectangle(cornerRadius: 3, style: .continuous)
                            .strokeBorder(Theme.contour, lineWidth: 1)
                    }
                }
                .frame(width: 10, height: 10)
            VStack(alignment: .leading, spacing: 1) {
                Text(label).font(.caption).foregroundStyle(.secondary)
                Text(RateText.memory(bytes)).font(.callout.weight(.medium).monospacedDigit())
            }
            Spacer(minLength: 0)
        }
    }

    // MARK: Thermals & Fan Controls

    private var thermalsAndFansSection: some View {
        let thermals = snap.thermals
        let hotManualWarning = thermals.anyManualFan && ((thermals.cpuTempC ?? 0) >= 92 || snap.thermalState == .critical)
        return ChartSection(
            title: "Thermals & Fan Control",
            note: thermals.fans.isEmpty
                ? "Live AppleSMC temperature sensors. This Mac uses passive cooling (no internal fans)."
                : "Live AppleSMC temperature sensors and hardware fan speed control. Writing fan targets requests macOS administrator approval."
        ) {
            if !thermals.fans.isEmpty {
                HStack(spacing: 6) {
                    if monitor.isUpdatingFans {
                        ProgressView()
                            .controlSize(.small)
                            .scaleEffect(0.75)
                    }
                    Text(thermals.anyManualFan ? "Manual" : "Auto")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(thermals.anyManualFan ? Theme.verdictCaution : Theme.verdictSafe)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background((thermals.anyManualFan ? Theme.verdictCaution : Theme.verdictSafe).opacity(0.13), in: .capsule)
                }
            }
        } content: {
            VStack(alignment: .leading, spacing: 14) {
                if hotManualWarning {
                    HStack(spacing: 10) {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .foregroundStyle(Theme.hazard)
                        Text("CPU temperature is high while fans are in manual mode.")
                            .font(.callout.weight(.medium))
                            .foregroundStyle(Theme.hazard)
                        Spacer()
                        Button("Return to Auto") { monitor.setFansAuto() }
                            .buttonStyle(.borderedProminent)
                            .tint(Theme.hazard)
                            .controlSize(.small)
                    }
                    .padding(10)
                    .background(Theme.hazard.opacity(0.10), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                }

                // Key temperature cards
                if !thermals.sensors.isEmpty {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 138), spacing: 10)], spacing: 10) {
                        if let cpuC = thermals.cpuTempC {
                            tempTile(label: "CPU Die", celsius: cpuC, sub: thermals.cpuAverageC.map { String(format: "Avg %.0f°C", $0) })
                        }
                        if let gpuC = thermals.gpuTempC {
                            tempTile(label: "GPU", celsius: gpuC, sub: nil)
                        }
                        if let ssdC = thermals.ssdTempC {
                            tempTile(label: "NAND SSD", celsius: ssdC, sub: nil)
                        }
                        if let batC = thermals.batteryTempC ?? snap.battery?.temperatureC {
                            tempTile(label: "Battery", celsius: batC, sub: nil)
                        }
                        if let encC = thermals.enclosureTempC {
                            tempTile(label: "Palm Rest", celsius: encC, sub: nil)
                        }
                    }

                    if monitor.cpuTempHistory.count >= 2 {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text("CPU Temperature Trend")
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(.secondary)
                                Spacer()
                                if let cpuC = thermals.cpuTempC {
                                    Text(String(format: "%.1f °C", cpuC))
                                        .font(.caption.weight(.semibold).monospacedDigit())
                                        .foregroundStyle(tempColor(cpuC))
                                }
                            }
                            SparklineChart(
                                values: monitor.cpuTempHistory,
                                maxValue: 105,
                                tint: tempColor(thermals.cpuTempC ?? 50),
                                fillOpacity: 0.16,
                                lineWidth: 1.6,
                                showEndDot: true
                            )
                            .frame(height: 36)
                        }
                    }

                    DisclosureGroup(isExpanded: $showAllSensors) {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 200), spacing: 10)], spacing: 6) {
                            ForEach(thermals.sensors) { sensor in
                                HStack(spacing: 6) {
                                    Circle()
                                        .fill(tempColor(sensor.celsius))
                                        .frame(width: 6, height: 6)
                                    Text(sensor.label)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                    Spacer(minLength: 4)
                                    Text(String(format: "%.1f °C", sensor.celsius))
                                        .font(.caption.weight(.medium).monospacedDigit())
                                }
                                .padding(.horizontal, 8)
                                .padding(.vertical, 5)
                                .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                            }
                        }
                        .padding(.top, 6)
                    } label: {
                        Text("All SMC Sensors (\(thermals.sensors.count))")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(.secondary)
                    }
                } else {
                    Text("Waiting for AppleSMC sensor readings…")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }

                // Hardware Fan Controls
                if !thermals.fans.isEmpty {
                    ChartDivider()

                    VStack(alignment: .leading, spacing: 10) {
                        HStack(spacing: 6) {
                            Text("Fan Speed Presets")
                                .font(.subheadline.weight(.medium))
                            Spacer()
                            ForEach(FanPreset.allCases) { preset in
                                let isAutoActive = preset == .auto && !thermals.anyManualFan
                                Button {
                                    monitor.applyFanPreset(preset)
                                } label: {
                                    Label(preset.rawValue, systemImage: preset.symbol)
                                        .font(.caption.weight(.medium))
                                }
                                .buttonStyle(.bordered)
                                .tint(isAutoActive ? Theme.sea : (preset == .fullBlast ? Theme.hazard : nil))
                                .controlSize(.small)
                                .disabled(monitor.isUpdatingFans)
                            }
                        }

                        VStack(spacing: 10) {
                            ForEach(thermals.fans) { fan in
                                fanControlRow(fan)
                            }
                        }

                        if let err = monitor.fanControlError {
                            HStack(spacing: 6) {
                                Image(systemName: "exclamationmark.circle.fill")
                                    .foregroundStyle(Theme.hazard)
                                Text(err)
                                    .font(.caption)
                                    .foregroundStyle(Theme.hazard)
                            }
                        }
                    }
                }
            }
        }
    }

    private func tempColor(_ c: Double) -> Color {
        if c >= 85 { return Theme.hazard }
        if c >= 68 { return Theme.verdictCaution }
        return Theme.sea
    }

    private func tempTile(label: String, celsius: Double, sub: String?) -> some View {
        let tint = tempColor(celsius)
        return VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(label)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
                Spacer()
                if let sub {
                    Text(sub)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.tertiary)
                }
            }
            Text(String(format: "%.1f°C", celsius))
                .font(.title3.weight(.semibold).monospacedDigit())
                .foregroundStyle(celsius >= 85 ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
            SizeBar(fraction: min(max((celsius - 20) / 85.0, 0.04), 1.0), tint: tint)
                .frame(height: 5)
        }
        .padding(10)
        .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
    }

    private func fanControlRow(_ fan: FanReading) -> some View {
        let sliderBinding = Binding<Double>(
            get: { customFanTargets[fan.index] ?? Double(max(fan.targetRPM, fan.minRPM)) },
            set: { customFanTargets[fan.index] = $0 }
        )
        let pendingRPM = Int(sliderBinding.wrappedValue.rounded())
        let hasPendingChange = abs(pendingRPM - fan.targetRPM) >= 50 || (!fan.isManual && customFanTargets[fan.index] != nil)

        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: "fan.fill")
                    .font(.callout)
                    .foregroundStyle(fan.isManual ? Theme.verdictCaution : Theme.sea)
                Text(fan.name)
                    .font(.callout.weight(.semibold))
                Text(fan.isManual ? "Manual" : "Auto")
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(fan.isManual ? Theme.verdictCaution : .secondary)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 1.5)
                    .background(Color.primary.opacity(0.06), in: .capsule)
                Spacer()
                Text("\(fan.actualRPM.formatted()) RPM")
                    .font(.callout.weight(.semibold).monospacedDigit())
                Text("(\(fan.percent)%)")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }

            SizeBar(fraction: fan.fraction, tint: fan.isManual ? Theme.verdictCaution : Theme.sea)
                .frame(height: 6)

            HStack(spacing: 10) {
                Text("\(fan.minRPM.formatted())")
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.tertiary)
                    .frame(width: 38, alignment: .leading)
                Slider(
                    value: sliderBinding,
                    in: Double(fan.minRPM)...Double(max(fan.maxRPM, fan.minRPM + 100)),
                    step: 100
                )
                .controlSize(.small)
                Text("\(fan.maxRPM.formatted())")
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.tertiary)
                    .frame(width: 40, alignment: .trailing)

                Button("Set \(pendingRPM.formatted())") {
                    monitor.setFan(fan.index, rpm: pendingRPM)
                    customFanTargets.removeValue(forKey: fan.index)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(monitor.isUpdatingFans || !hasPendingChange)
            }
        }
        .padding(10)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
    }

    // MARK: Network, Disk I/O & Rich Power / Battery Health

    private var ioAndPowerGrid: some View {
        HStack(alignment: .top, spacing: Theme.Space.gap) {
            ChartSection(
                title: "Network & Disk I/O",
                note: [snap.network.interfaceName, snap.network.ipAddress].compactMap { $0 }.joined(separator: " · ")
            ) {
                VStack(alignment: .leading, spacing: 12) {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("Network").font(.subheadline.weight(.medium))
                            Spacer()
                            Text("↓ \(RateText.bytesPerSecond(snap.network.downloadBytesPerSec)) · ↑ \(RateText.bytesPerSecond(snap.network.uploadBytesPerSec))")
                                .font(.callout.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        DualSparklineChart(primary: monitor.netInHistory, secondary: monitor.netOutHistory)
                            .frame(height: 44)
                    }
                    ChartDivider()
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("Disk I/O").font(.subheadline.weight(.medium))
                            Spacer()
                            Text("R \(RateText.bytesPerSecond(snap.diskIO.readBytesPerSec)) · W \(RateText.bytesPerSecond(snap.diskIO.writeBytesPerSec))")
                                .font(.callout.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        DualSparklineChart(primary: monitor.diskReadHistory, secondary: monitor.diskWriteHistory)
                            .frame(height: 44)
                    }
                }
            }

            ChartSection(
                title: "Power & Battery",
                note: "Live battery health, power draw, and thermals."
            ) {
                VStack(alignment: .leading, spacing: 10) {
                    if let battery = snap.battery {
                        HStack(alignment: .firstTextBaseline) {
                            Label(battery.isCharging ? "Charging" : (battery.isPluggedIn ? "Power Adapter" : "On Battery"),
                                  systemImage: battery.isCharging ? "battery.100percent.bolt" : "battery.100percent")
                                .font(.subheadline.weight(.medium))
                            Spacer()
                            Text("\(battery.percent)%")
                                .font(.title3.weight(.semibold).monospacedDigit())
                                .foregroundStyle(battery.percent <= 15 && !battery.isCharging ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                        }
                        SizeBar(fraction: Double(battery.percent) / 100.0,
                                tint: battery.percent <= 15 && !battery.isCharging ? Theme.hazard : Theme.verdictSafe)
                            .frame(height: 7)
                        if let mins = battery.timeRemainingMinutes {
                            let h = mins / 60
                            let m = mins % 60
                            Text(h > 0 ? "\(h)h \(m)m remaining" : "\(m)m remaining")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        ChartDivider()
                        if let watts = battery.watts {
                            powerRow("Power Draw", String(format: "%+.1f W", watts))
                        }
                        if let adapter = battery.adapterWatts, battery.isPluggedIn {
                            powerRow("Adapter", "\(adapter) W")
                        }
                        if let health = battery.healthPercent {
                            powerRow("Battery Health", "\(health)%",
                                     tint: health < 80 ? Theme.verdictCaution : nil)
                        }
                        if let cycles = battery.cycleCount {
                            powerRow("Cycle Count", "\(cycles)")
                        }
                        if let temp = battery.temperatureC {
                            powerRow("Battery Temp", String(format: "%.1f °C", temp),
                                     tint: temp >= 40 ? Theme.verdictCaution : nil)
                        }
                        ChartDivider()
                    }
                    powerRow("Thermal State", snap.thermalState.title,
                             tint: snap.thermalState.rawValue >= 2 ? Theme.hazard : (snap.thermalState == .fair ? Theme.verdictCaution : Theme.verdictSafe))
                    powerRow("Sleep Prevention", monitor.keepAwake ? "Active" : "Normal",
                             tint: monitor.keepAwake ? Theme.sea : nil)
                    powerRow("System Uptime", RateText.uptime(snap.uptime))
                }
            }
            .frame(maxWidth: 320)
        }
    }

    private func powerRow(_ label: String, _ value: String, tint: Color? = nil) -> some View {
        HStack {
            Text(label).font(.caption).foregroundStyle(.secondary)
            Spacer()
            Text(value)
                .font(.caption.weight(.medium).monospacedDigit())
                .foregroundStyle(tint.map { AnyShapeStyle($0) } ?? AnyShapeStyle(.primary))
        }
    }

    // MARK: Interactive Apps & Processes Control Center

    private var activitySection: some View {
        let totalCount = viewMode == .apps ? filteredGroups.count : filteredProcesses.count
        let limit = showAllRows ? totalCount : 15

        return ChartSection(
            title: viewMode == .apps ? "Apps & Processes" : "All Processes",
            note: "Expand an app to inspect its helpers, pause runaway tasks (SIGSTOP), or inspect command arguments."
        ) {
            HStack(spacing: 8) {
                TextField("Filter name, PID, path…", text: $processSearch)
                    .textFieldStyle(.roundedBorder)
                    .focused($searchFocused)
                    .frame(width: 170)

                Picker("View", selection: $viewMode) {
                    ForEach(ActivityViewMode.allCases) { mode in
                        Text(mode.rawValue).tag(mode)
                    }
                }
                .pickerStyle(.segmented)
                .tint(Theme.control)
                .frame(width: 146)
                .labelsHidden()

                Picker("Sort by", selection: $processSort) {
                    ForEach(ProcessSort.allCases) { sort in
                        Text(sort.rawValue).tag(sort)
                    }
                }
                .pickerStyle(.segmented)
                .tint(Theme.control)
                .frame(width: 168)
                .labelsHidden()
            }
        } content: {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 6) {
                    ForEach(ActivityFilter.allCases) { filter in
                        if filter == .suspended && suspendedCount == 0 && activityFilter != .suspended {
                            EmptyView()
                        } else {
                            let active = activityFilter == filter
                            Button {
                                Motion.with(Motion.feedback) { activityFilter = filter }
                            } label: {
                                HStack(spacing: 4) {
                                    Text(filter.rawValue)
                                    if filter == .suspended && suspendedCount > 0 {
                                        Text("\(suspendedCount)")
                                            .font(.caption2.monospacedDigit())
                                            .foregroundStyle(active ? AnyShapeStyle(Theme.onInk) : AnyShapeStyle(Theme.verdictCaution))
                                    }
                                }
                                .font(.caption.weight(active ? .semibold : .medium))
                                .foregroundStyle(active ? AnyShapeStyle(Theme.onInk) : AnyShapeStyle(.secondary))
                                .padding(.horizontal, 9)
                                .padding(.vertical, 4)
                                .background(active ? Theme.control : Color.primary.opacity(0.05), in: .capsule)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    Spacer()
                    Text("\(totalCount) \(viewMode == .apps ? "apps" : "processes")")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }

                if totalCount == 0 {
                    Text(processSearch.isEmpty && activityFilter == .all ? "Sampling processes…" : "No matching processes.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .padding(.vertical, 10)
                } else if viewMode == .apps {
                    let visible = Array(filteredGroups.prefix(limit))
                    let maxCPU = max(visible.map(\.cpuPercent).max() ?? 100, 50)
                    let maxRAM = max(Double(snap.memory.total) * 0.45, Double(visible.map(\.memoryBytes).max() ?? 1), 1)
                    VStack(spacing: 2) {
                        ForEach(visible) { group in
                            let isExpanded = expandedGroups.contains(group.id)
                            let fraction: Double = switch processSort {
                            case .cpu: min(group.cpuPercent / maxCPU, 1)
                            case .memory: min(Double(group.memoryBytes) / maxRAM, 1)
                            case .name: min(group.cpuPercent / maxCPU, 1)
                            }
                            MonitorAppGroupRow(
                                group: group,
                                highlight: processSort,
                                barFraction: fraction,
                                isExpanded: isExpanded,
                                onToggleExpand: {
                                    Motion.with(Motion.feedback) {
                                        if isExpanded { expandedGroups.remove(group.id) }
                                        else { expandedGroups.insert(group.id) }
                                    }
                                },
                                onInspect: { proc in
                                    inspectedDetails = monitor.inspectProcess(proc)
                                },
                                onSuspend: { proc in monitor.suspendProcess(proc) },
                                onResume: { proc in monitor.resumeProcess(proc) },
                                onQuitGroup: { monitor.terminateGroup(group, force: false) },
                                onForceQuitGroup: { pendingForceQuitGroup = group },
                                onQuitProcess: { proc in monitor.terminateProcess(proc, force: false) },
                                onForceQuitProcess: { proc in pendingForceQuitProcess = proc }
                            )
                        }
                    }
                } else {
                    let visible = Array(filteredProcesses.prefix(limit))
                    let maxCPU = max(visible.map(\.cpuPercent).max() ?? 100, 50)
                    let maxRAM = max(Double(snap.memory.total) * 0.45, Double(visible.map(\.memoryBytes).max() ?? 1), 1)
                    VStack(spacing: 2) {
                        ForEach(visible) { proc in
                            let fraction: Double = switch processSort {
                            case .cpu: min(proc.cpuPercent / maxCPU, 1)
                            case .memory: min(Double(proc.memoryBytes) / maxRAM, 1)
                            case .name: min(proc.cpuPercent / maxCPU, 1)
                            }
                            MonitorProcessRow(
                                process: proc,
                                highlight: processSort,
                                barFraction: fraction,
                                onInspect: { inspectedDetails = monitor.inspectProcess(proc) },
                                onSuspend: { monitor.suspendProcess(proc) },
                                onResume: { monitor.resumeProcess(proc) },
                                onQuit: { monitor.terminateProcess(proc, force: false) },
                                onForceQuit: { pendingForceQuitProcess = proc }
                            )
                        }
                    }
                }

                if totalCount > 15 {
                    HStack {
                        Spacer()
                        Button(showAllRows ? "Show top 15" : "Show all \(totalCount)") {
                            Motion.with(Motion.feedback) { showAllRows.toggle() }
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        Spacer()
                    }
                    .padding(.top, 4)
                }
            }
        }
    }

    private func metricPair(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(label).font(.caption).foregroundStyle(.secondary)
            Text(value).font(.callout.weight(.medium).monospacedDigit())
        }
    }
}

// MARK: - Interactive Scrubbable History Chart

private struct InteractiveHistoryChart: View {
    let points: [MonitorHistoryPoint]
    let metric: SystemMonitorView.HistoryMetric
    let range: MonitorHistoryRange

    @State private var hoverIndex: Int?

    private var primaryValues: [Double] {
        switch metric {
        case .cpu: points.map(\.cpuTotal)
        case .memory: points.map(\.memoryFraction)
        case .temp: points.map { ($0.cpuTempC ?? 0) / 105.0 }
        case .network: points.map(\.netInBytesPerSec)
        case .disk: points.map(\.diskReadBytesPerSec)
        case .battery: points.map { Double($0.batteryPercent ?? 0) / 100.0 }
        }
    }

    private var secondaryValues: [Double]? {
        switch metric {
        case .network: points.map(\.netOutBytesPerSec)
        case .disk: points.map(\.diskWriteBytesPerSec)
        default: nil
        }
    }

    private var maxValue: Double {
        switch metric {
        case .cpu, .memory, .temp, .battery: 1.0
        case .network, .disk:
            max(primaryValues.max() ?? 0, secondaryValues?.max() ?? 0, 1024)
        }
    }

    private var tint: Color {
        switch metric {
        case .cpu, .network: Theme.sea
        case .memory, .disk: Theme.depth[2]
        case .temp: Theme.verdictCaution
        case .battery: Theme.verdictSafe
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            // Live scrub readout bar
            HStack(spacing: 8) {
                if let idx = hoverIndex, points.indices.contains(idx) {
                    let pt = points[idx]
                    Text(formatTimestamp(pt.timestamp))
                        .font(.caption.weight(.semibold).monospacedDigit())
                    Text("·").foregroundStyle(.quaternary)
                    Text(readoutValue(for: pt))
                        .font(.caption.weight(.medium).monospacedDigit())
                        .foregroundStyle(tint)
                    if let app = pt.topApp {
                        Text("·").foregroundStyle(.quaternary)
                        Text("Top: \(app)")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                } else {
                    Text("Hover chart to inspect any moment")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                }
                Spacer()
                Text(peakAxisLabel)
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.tertiary)
            }
            .frame(height: 16)

            GeometryReader { geo in
                ZStack(alignment: .topLeading) {
                    if let secondary = secondaryValues {
                        DualSparklineChart(primary: primaryValues, secondary: secondary, primaryTint: tint)
                    } else {
                        SparklineChart(values: primaryValues, maxValue: maxValue, tint: tint, fillOpacity: 0.18, lineWidth: 1.8)
                    }

                    if let idx = hoverIndex, points.count > 1, points.indices.contains(idx) {
                        let x = geo.size.width * CGFloat(idx) / CGFloat(points.count - 1)
                        let norm = min(max(primaryValues[idx] / max(maxValue, 0.0001), 0), 1)
                        let y = geo.size.height - 3 - CGFloat(norm) * max(geo.size.height - 6, 1)

                        Path { path in
                            path.move(to: CGPoint(x: x, y: 0))
                            path.addLine(to: CGPoint(x: x, y: geo.size.height))
                        }
                        .stroke(Color.primary.opacity(0.22), style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                        .allowsHitTesting(false)

                        Circle()
                            .fill(tint)
                            .overlay(Circle().stroke(Color(nsColor: .windowBackgroundColor), lineWidth: 1.5))
                            .frame(width: 8, height: 8)
                            .position(x: x, y: y)
                            .allowsHitTesting(false)
                    }
                }
                .contentShape(Rectangle())
                .onContinuousHover { phase in
                    switch phase {
                    case .active(let loc):
                        guard points.count > 1, geo.size.width > 1 else {
                            hoverIndex = points.isEmpty ? nil : 0
                            return
                        }
                        let frac = min(max(loc.x / geo.size.width, 0), 1)
                        hoverIndex = Int((frac * CGFloat(points.count - 1)).rounded())
                    case .ended:
                        hoverIndex = nil
                    }
                }
            }
            .frame(height: 92)

            if let first = points.first?.timestamp, let last = points.last?.timestamp {
                let mid = points[points.count / 2].timestamp
                HStack {
                    Text(axisLabel(first))
                    Spacer()
                    if points.count >= 4 {
                        Text(axisLabel(mid))
                        Spacer()
                    }
                    Text(axisLabel(last))
                }
                .font(.caption2.monospacedDigit())
                .foregroundStyle(.tertiary)
            }
        }
    }

    private var peakAxisLabel: String {
        switch metric {
        case .cpu, .memory, .battery: "100%"
        case .temp: "105°C"
        case .network, .disk: RateText.bytesPerSecond(maxValue)
        }
    }

    private func readoutValue(for pt: MonitorHistoryPoint) -> String {
        switch metric {
        case .cpu:
            return "\(Int((pt.cpuTotal * 100).rounded()))% CPU (Usr \(Int((pt.cpuUser * 100).rounded()))% · Sys \(Int((pt.cpuSystem * 100).rounded()))%)"
        case .memory:
            return "\(Int((pt.memoryFraction * 100).rounded()))% · \(RateText.memory(pt.memoryUsedBytes))"
        case .temp:
            let tempStr = pt.cpuTempC.map { String(format: "%.1f°C", $0) } ?? "—"
            if let rpm = pt.fanRPM {
                return "\(tempStr) · Fan \(rpm.formatted()) RPM"
            }
            return tempStr
        case .network:
            return "↓ \(RateText.bytesPerSecond(pt.netInBytesPerSec)) · ↑ \(RateText.bytesPerSecond(pt.netOutBytesPerSec))"
        case .disk:
            return "R \(RateText.bytesPerSecond(pt.diskReadBytesPerSec)) · W \(RateText.bytesPerSecond(pt.diskWriteBytesPerSec))"
        case .battery:
            let pct = pt.batteryPercent.map { "\($0)%" } ?? "—"
            if let w = pt.batteryWatts {
                return "\(pct) · \(String(format: "%+.1f W", w))"
            }
            return pct
        }
    }

    private func formatTimestamp(_ date: Date) -> String {
        if range == .d7 {
            return date.formatted(.dateTime.month(.abbreviated).day().hour().minute())
        }
        return date.formatted(.dateTime.hour().minute().second())
    }

    private func axisLabel(_ date: Date) -> String {
        if range == .d7 {
            return date.formatted(.dateTime.month(.abbreviated).day().hour())
        }
        return date.formatted(.dateTime.hour().minute())
    }
}

// MARK: - Expandable App Group Row

private struct MonitorAppGroupRow: View {
    let group: AppResourceGroup
    let highlight: SystemMonitorView.ProcessSort
    let barFraction: Double
    let isExpanded: Bool
    let onToggleExpand: () -> Void
    let onInspect: (ProcessReading) -> Void
    let onSuspend: (ProcessReading) -> Void
    let onResume: (ProcessReading) -> Void
    let onQuitGroup: () -> Void
    let onForceQuitGroup: () -> Void
    let onQuitProcess: (ProcessReading) -> Void
    let onForceQuitProcess: (ProcessReading) -> Void
    @State private var hovered = false

    private var canExpand: Bool { group.processes.count > 1 }
    private var primaryProcess: ProcessReading? {
        group.processes.first(where: { $0.pid == group.primaryPID }) ?? group.processes.first
    }

    private var barTint: Color {
        if group.cpuPercent >= 80 { return Theme.hazard }
        return highlight == .memory ? Theme.depth[2] : Theme.sea
    }

    var body: some View {
        VStack(spacing: 0) {
            ZStack(alignment: .leading) {
                GeometryReader { geo in
                    RoundedRectangle(cornerRadius: 7, style: .continuous)
                        .fill(barTint.opacity(hovered ? 0.11 : 0.055))
                        .frame(width: max(geo.size.width * CGFloat(max(barFraction, 0)), 0))
                }
                .allowsHitTesting(false)

                HStack(spacing: 9) {
                    Button {
                        if canExpand {
                            onToggleExpand()
                        } else if let primary = primaryProcess {
                            onInspect(primary)
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: canExpand ? (isExpanded ? "chevron.down" : "chevron.right") : "minus")
                                .font(.system(size: 9.5, weight: .semibold))
                                .foregroundStyle(canExpand ? .secondary : .quaternary)
                                .frame(width: 12)

                            if let path = group.bundlePath {
                                Image(nsImage: Icons.icon(for: path))
                                    .resizable()
                                    .frame(width: 20, height: 20)
                            } else {
                                Image(systemName: "terminal")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .frame(width: 20, height: 20)
                            }

                            VStack(alignment: .leading, spacing: 1) {
                                HStack(spacing: 5) {
                                    Text(group.name)
                                        .fontWeight(.medium)
                                        .lineLimit(1)
                                    if group.processCount > 1 {
                                        Text("×\(group.processCount)")
                                            .font(.caption2.weight(.medium).monospacedDigit())
                                            .foregroundStyle(.secondary)
                                            .padding(.horizontal, 5)
                                            .padding(.vertical, 1)
                                            .background(Color.primary.opacity(0.06), in: .capsule)
                                    }
                                    if group.hasSuspendedProcess {
                                        Text("Paused")
                                            .font(.caption2.weight(.semibold))
                                            .foregroundStyle(Theme.verdictCaution)
                                            .padding(.horizontal, 5)
                                            .padding(.vertical, 1)
                                            .background(Theme.verdictCaution.opacity(0.14), in: .capsule)
                                    }
                                }
                                Text("PID \(group.primaryPID)")
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(.secondary)
                            }
                            Spacer(minLength: 8)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)

                    Text(String(format: "%.1f%%", group.cpuPercent))
                        .font(.callout.monospacedDigit())
                        .fontWeight(highlight == .cpu ? .semibold : .regular)
                        .foregroundStyle(
                            group.cpuPercent >= 80
                                ? AnyShapeStyle(Theme.hazard)
                                : (highlight == .cpu ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                        )
                        .frame(width: 62, alignment: .trailing)

                    Text(RateText.memory(group.memoryBytes))
                        .font(.callout.monospacedDigit())
                        .fontWeight(highlight == .memory ? .semibold : .regular)
                        .foregroundStyle(highlight == .memory ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                        .frame(width: 74, alignment: .trailing)

                    HStack(spacing: 4) {
                        if let primary = primaryProcess {
                            Button {
                                onInspect(primary)
                            } label: {
                                Image(systemName: "info.circle")
                                    .font(.callout)
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                            .help("Inspect \(group.name)")
                        }

                        Menu {
                            if let primary = primaryProcess {
                                Button("Inspect Process…") { onInspect(primary) }
                                Button("Copy PID (\(primary.pid))") {
                                    NSPasteboard.general.clearContents()
                                    NSPasteboard.general.setString("\(primary.pid)", forType: .string)
                                }
                            }
                            if let path = group.bundlePath {
                                Button("Show in Finder") { Finder.reveal(path) }
                            }
                            Divider()
                            if group.canTerminate {
                                if let primary = primaryProcess {
                                    if primary.isSuspended {
                                        Button("Resume Process (SIGCONT)") { onResume(primary) }
                                    } else {
                                        Button("Pause Process (SIGSTOP)") { onSuspend(primary) }
                                    }
                                }
                                Button("Quit \(group.name)") { onQuitGroup() }
                                Button("Force Quit \(group.name)…", role: .destructive) { onForceQuitGroup() }
                            } else {
                                Text("System process (read-only)")
                            }
                        } label: {
                            Image(systemName: "ellipsis.circle")
                                .foregroundStyle(.secondary)
                        }
                        .menuStyle(.borderlessButton)
                        .menuIndicator(.hidden)
                        .fixedSize()
                    }
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 7)
            }
            .background(Color.primary.opacity(hovered ? 0.04 : 0), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
            .onHover { hovered = $0 }

            if isExpanded && canExpand {
                VStack(spacing: 1) {
                    ForEach(group.processes) { child in
                        HStack(spacing: 8) {
                            Text(child.name)
                                .font(.caption)
                                .lineLimit(1)
                            Text("PID \(child.pid)")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.tertiary)
                            if child.threads > 0 {
                                Text("· \(child.threads) thr")
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(.tertiary)
                            }
                            if child.isSuspended {
                                Text("Paused")
                                    .font(.caption2.weight(.semibold))
                                    .foregroundStyle(Theme.verdictCaution)
                            }
                            Spacer(minLength: 6)
                            Text(String(format: "%.1f%%", child.cpuPercent))
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(child.cpuPercent >= 50 ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
                                .frame(width: 56, alignment: .trailing)
                            Text(RateText.memory(child.memoryBytes))
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                                .frame(width: 70, alignment: .trailing)
                            Button {
                                onInspect(child)
                            } label: {
                                Image(systemName: "info.circle")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                            .help("Inspect PID \(child.pid)")

                            if child.canTerminate {
                                Button {
                                    child.isSuspended ? onResume(child) : onSuspend(child)
                                } label: {
                                    Image(systemName: child.isSuspended ? "play.circle" : "pause.circle")
                                        .font(.caption)
                                        .foregroundStyle(child.isSuspended ? Theme.verdictCaution : .secondary)
                                }
                                .buttonStyle(.plain)
                                .help(child.isSuspended ? "Resume PID \(child.pid)" : "Pause PID \(child.pid) (SIGSTOP)")

                                Button {
                                    onForceQuitProcess(child)
                                } label: {
                                    Image(systemName: "xmark.circle")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                                .buttonStyle(.plain)
                                .help("Force Quit PID \(child.pid)")
                            }
                        }
                        .padding(.leading, 40)
                        .padding(.trailing, 10)
                        .padding(.vertical, 4.5)
                        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 5, style: .continuous))
                    }
                }
                .padding(.top, 2)
                .padding(.bottom, 4)
            }
        }
    }
}

// MARK: - Flat Process Row

private struct MonitorProcessRow: View {
    let process: ProcessReading
    let highlight: SystemMonitorView.ProcessSort
    let barFraction: Double
    let onInspect: () -> Void
    let onSuspend: () -> Void
    let onResume: () -> Void
    let onQuit: () -> Void
    let onForceQuit: () -> Void
    @State private var hovered = false

    private var barTint: Color {
        if process.cpuPercent >= 80 { return Theme.hazard }
        return highlight == .memory ? Theme.depth[2] : Theme.sea
    }

    var body: some View {
        ZStack(alignment: .leading) {
            GeometryReader { geo in
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .fill(barTint.opacity(hovered ? 0.11 : 0.055))
                    .frame(width: max(geo.size.width * CGFloat(max(barFraction, 0)), 0))
            }
            .allowsHitTesting(false)

            HStack(spacing: 10) {
                if let path = process.bundlePath {
                    Image(nsImage: Icons.icon(for: path))
                        .resizable()
                        .frame(width: 20, height: 20)
                } else {
                    Image(systemName: "terminal")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .frame(width: 20, height: 20)
                }
                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 6) {
                        Text(process.name)
                            .fontWeight(.medium)
                            .lineLimit(1)
                        if process.isSuspended {
                            Text("Paused")
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(Theme.verdictCaution)
                                .padding(.horizontal, 5)
                                .padding(.vertical, 1)
                                .background(Theme.verdictCaution.opacity(0.14), in: .capsule)
                        }
                    }
                    Text("PID \(process.pid)" + (process.threads > 0 ? " · \(process.threads) threads" : ""))
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 12)
                Text(String(format: "%.1f%%", process.cpuPercent))
                    .font(.callout.monospacedDigit())
                    .fontWeight(highlight == .cpu ? .semibold : .regular)
                    .foregroundStyle(process.cpuPercent >= 80 ? AnyShapeStyle(Theme.hazard) : (highlight == .cpu ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary)))
                    .frame(width: 62, alignment: .trailing)
                Text(RateText.memory(process.memoryBytes))
                    .font(.callout.monospacedDigit())
                    .fontWeight(highlight == .memory ? .semibold : .regular)
                    .foregroundStyle(highlight == .memory ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                    .frame(width: 74, alignment: .trailing)

                Button(action: onInspect) {
                    Image(systemName: "info.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .help("Inspect PID \(process.pid)")

                Menu {
                    Button("Inspect Process…") { onInspect() }
                    Button("Copy PID (\(process.pid))") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString("\(process.pid)", forType: .string)
                    }
                    if let path = process.bundlePath ?? process.executablePath {
                        Button("Show in Finder") { Finder.reveal(path) }
                    }
                    Divider()
                    if process.canTerminate {
                        if process.isSuspended {
                            Button("Resume (SIGCONT)") { onResume() }
                        } else {
                            Button("Pause (SIGSTOP)") { onSuspend() }
                        }
                        Button("Quit") { onQuit() }
                        Button("Force Quit…", role: .destructive) { onForceQuit() }
                    } else {
                        Text("System process (read-only)")
                    }
                } label: {
                    Image(systemName: "ellipsis.circle")
                        .foregroundStyle(.secondary)
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .fixedSize()
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 7)
        }
        .background(Color.primary.opacity(hovered ? 0.04 : 0), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
        .onHover { hovered = $0 }
    }
}

// MARK: - Process Inspector Sheet

private struct ProcessInspectorSheet: View {
    let details: ProcessDetails
    let onSuspend: () -> Void
    let onResume: () -> Void
    let onQuit: () -> Void
    let onForceQuit: () -> Void
    @Environment(\.dismiss) private var dismiss

    private var proc: ProcessReading { details.process }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                if let path = proc.bundlePath {
                    Image(nsImage: Icons.icon(for: path))
                        .resizable()
                        .frame(width: 36, height: 36)
                } else {
                    Image(systemName: "terminal.fill")
                        .font(.title2)
                        .foregroundStyle(.secondary)
                        .frame(width: 36, height: 36)
                }
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(proc.name)
                            .font(.headline)
                        if proc.isSuspended {
                            Text("Paused")
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(Theme.verdictCaution)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(Theme.verdictCaution.opacity(0.15), in: .capsule)
                        }
                    }
                    Text("PID \(proc.pid) · Parent PID \(proc.parentPID)")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button("Done") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }

            Divider()

            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible()), GridItem(.flexible())], spacing: 12) {
                inspectorStat("CPU", String(format: "%.1f%%", proc.cpuPercent))
                inspectorStat("Memory", RateText.memory(proc.memoryBytes))
                inspectorStat("Threads", proc.threads > 0 ? "\(proc.threads)" : "—")
                inspectorStat("Open FDs", details.openFileDescriptors.map(String.init) ?? "—")
                inspectorStat("User Time", details.userCPUTimeSeconds.map { String(format: "%.1fs", $0) } ?? "—")
                inspectorStat("System Time", details.systemCPUTimeSeconds.map { String(format: "%.1fs", $0) } ?? "—")
            }

            if let path = details.executablePath {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Executable")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Text(path)
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                        .padding(8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                }
            }

            if !details.arguments.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        Text("Command Line")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                        Spacer()
                        Button("Copy") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(details.arguments.joined(separator: " "), forType: .string)
                        }
                        .buttonStyle(.borderless)
                        .font(.caption)
                    }
                    ScrollView {
                        Text(details.arguments.joined(separator: " "))
                            .font(.caption.monospaced())
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(maxHeight: 84)
                    .padding(8)
                    .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                }
            }

            Divider()

            HStack(spacing: 8) {
                if let path = proc.bundlePath ?? details.executablePath {
                    Button {
                        Finder.reveal(path)
                    } label: {
                        Label("Show in Finder", systemImage: "folder")
                    }
                    .buttonStyle(.bordered)
                }
                Spacer()
                if proc.canTerminate {
                    if proc.isSuspended {
                        Button {
                            onResume()
                        } label: {
                            Label("Resume", systemImage: "play.fill")
                        }
                        .buttonStyle(.bordered)
                    } else {
                        Button {
                            onSuspend()
                        } label: {
                            Label("Pause", systemImage: "pause.fill")
                        }
                        .buttonStyle(.bordered)
                    }
                    Button("Quit", action: onQuit)
                        .buttonStyle(.bordered)
                    Button("Force Quit", role: .destructive, action: onForceQuit)
                        .buttonStyle(.borderedProminent)
                        .tint(.red)
                } else {
                    Text("System process (read-only)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .padding(20)
        .frame(width: 520)
    }

    private func inspectorStat(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.caption).foregroundStyle(.secondary)
            Text(value).font(.callout.weight(.semibold).monospacedDigit())
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(9)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }
}
