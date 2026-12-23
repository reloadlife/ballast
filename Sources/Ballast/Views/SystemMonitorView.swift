import AppKit
import BallastCore
import SwiftUI

/// Full-window live System Monitor screen: CPU (aggregate + per-core P/E bars +
/// load averages), Memory (stacked composition + swap + pressure), Network &
/// Disk I/O throughput sparklines, Battery & Thermals, and interactive Top
/// Processes with Quit / Force Quit / Reveal.
struct SystemMonitorView: View {
    let model: AppModel
    @State private var monitor = SystemMonitor.shared
    @State private var processSort: ProcessSort = .cpu
    @State private var processSearch = ""
    @FocusState private var searchFocused: Bool
    @State private var pendingForceQuit: ProcessReading?

    enum ProcessSort: String, CaseIterable, Identifiable {
        case cpu = "CPU"
        case memory = "Memory"
        var id: Self { self }
    }

    private var snap: SystemSnapshot { monitor.snapshot }

    private var displayedProcesses: [ProcessReading] {
        let query = processSearch.trimmingCharacters(in: .whitespacesAndNewlines)
        if query.isEmpty {
            return processSort == .cpu ? snap.topCPU : snap.topMemory
        }
        let source = snap.allProcesses.isEmpty
            ? (processSort == .cpu ? snap.topCPU : snap.topMemory)
            : snap.allProcesses
        let matches = source.filter {
            $0.name.localizedCaseInsensitiveContains(query) || String($0.pid).contains(query)
        }
        switch processSort {
        case .cpu:
            return matches.sorted { ($0.cpuPercent, $0.memoryBytes) > ($1.cpuPercent, $1.memoryBytes) }
        case .memory:
            return matches.sorted { ($0.memoryBytes, $0.cpuPercent) > ($1.memoryBytes, $1.cpuPercent) }
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.section) {
                if !snap.culprits.isEmpty {
                    culpritsSection
                }
                vitalsHeroStrip
                cpuSection
                memorySection
                ioAndPowerGrid
                processesSection
            }
            .frame(maxWidth: Theme.Space.contentMax, alignment: .leading)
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
        .confirmationDialog(
            "Force quit \(pendingForceQuit?.name ?? "process")?",
            isPresented: Binding(get: { pendingForceQuit != nil }, set: { if !$0 { pendingForceQuit = nil } }),
            presenting: pendingForceQuit
        ) { process in
            Button("Force Quit", role: .destructive) {
                monitor.terminateProcess(process, force: true)
                pendingForceQuit = nil
            }
            Button("Cancel", role: .cancel) { pendingForceQuit = nil }
        } message: { process in
            Text("Unsaved changes in \(process.name) (PID \(process.pid)) may be lost.")
        }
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
                            Button("Force Quit") { monitor.terminateGroup(culprit.group, force: true) }
                                .buttonStyle(.bordered)
                                .tint(Theme.destructive)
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
                    ? "\(Int64(snap.memory.used).compactBytes) of \(Int64(snap.memory.total).compactBytes) · \(snap.memory.pressure.title)"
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
                SparklineChart(values: history, maxValue: maxValue, tint: tint, lineWidth: 1.6)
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

    // MARK: CPU

    private var cpuSection: some View {
        ChartSection(
            title: "Processor",
            note: cpuNote
        ) {
            VStack(alignment: .leading, spacing: 14) {
                SparklineChart(values: monitor.cpuHistory, maxValue: 1.0,
                               tint: snap.cpu.total >= 0.85 ? Theme.hazard : Theme.sea, lineWidth: 2)
                    .frame(height: 64)

                HStack(spacing: 20) {
                    metricPair("User", "\(Int((snap.cpu.user * 100).rounded()))%")
                    metricPair("System", "\(Int((snap.cpu.system * 100).rounded()))%")
                    metricPair("Idle", "\(Int((snap.cpu.idle * 100).rounded()))%")
                    if snap.cpu.loadAverage.count == 3 {
                        metricPair("Load avg", snap.cpu.loadAverage.map { String(format: "%.2f", $0) }.joined(separator: "  "))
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
            note: "Pressure: \(mem.pressure.title) · Swap: \(Int64(mem.swapUsed).bytes)"
                + (mem.swapTotal > 0 ? " of \(Int64(mem.swapTotal).bytes)" : "")
        ) {
            VStack(alignment: .leading, spacing: 14) {
                MemoryCompositionBar(memory: mem, height: 14)

                SparklineChart(values: monitor.memoryHistory, maxValue: 1.0,
                               tint: mem.pressure != .normal ? Theme.hazard : Theme.depth[2], lineWidth: 1.8)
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
                Text(Int64(bytes).bytes).font(.callout.weight(.medium).monospacedDigit())
            }
            Spacer(minLength: 0)
        }
    }

    // MARK: Network, Disk I/O & Power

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
                title: "Power & Thermals",
                note: "Live battery and system thermal status."
            ) {
                VStack(alignment: .leading, spacing: 12) {
                    if let battery = snap.battery {
                        HStack(alignment: .firstTextBaseline) {
                            Label(battery.isCharging ? "Charging" : (battery.isPluggedIn ? "Power Adapter" : "Battery"),
                                  systemImage: battery.isCharging ? "battery.100percent.bolt" : "battery.100percent")
                                .font(.subheadline.weight(.medium))
                            Spacer()
                            Text("\(battery.percent)%")
                                .font(.title3.weight(.semibold).monospacedDigit())
                                .foregroundStyle(battery.percent <= 15 && !battery.isCharging ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                        }
                        SizeBar(fraction: Double(battery.percent) / 100.0,
                                tint: battery.percent <= 15 && !battery.isCharging ? Theme.hazard : Theme.verdictSafe)
                            .frame(height: 8)
                        if let mins = battery.timeRemainingMinutes {
                            let h = mins / 60
                            let m = mins % 60
                            Text(h > 0 ? "\(h)h \(m)m remaining" : "\(m)m remaining")
                                .font(.callout.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        ChartDivider()
                    }
                    HStack {
                        Text("Thermal State").font(.subheadline.weight(.medium))
                        Spacer()
                        Text(snap.thermalState.title)
                            .font(.callout.weight(.medium))
                            .foregroundStyle(snap.thermalState.rawValue >= 2 ? Theme.hazard : (snap.thermalState == .fair ? Theme.verdictCaution : Theme.verdictSafe))
                    }
                    HStack {
                        Text("System Uptime").font(.subheadline.weight(.medium))
                        Spacer()
                        Text(RateText.uptime(snap.uptime))
                            .font(.callout.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .frame(maxWidth: 320)
        }
    }

    // MARK: Top Processes

    private var processesSection: some View {
        ChartSection(title: "Top Processes", note: "Sorted live by resource usage. Quit only affects your own user processes.") {
            HStack(spacing: 10) {
                TextField("Filter", text: $processSearch)
                    .textFieldStyle(.roundedBorder)
                    .focused($searchFocused)
                    .frame(width: 150)
                Picker("Sort by", selection: $processSort) {
                    ForEach(ProcessSort.allCases) { sort in
                        Text(sort.rawValue).tag(sort)
                    }
                }
                .pickerStyle(.segmented)
                .tint(Theme.control)
                .frame(width: 150)
                .labelsHidden()
            }
        } content: {
            if displayedProcesses.isEmpty {
                Text(processSearch.isEmpty ? "Sampling processes…" : "No matching processes.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 8)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(displayedProcesses.enumerated()), id: \.element.id) { index, proc in
                        if index > 0 { ChartDivider(leading: 32) }
                        MonitorProcessRow(
                            process: proc,
                            highlight: processSort,
                            onQuit: { monitor.terminateProcess(proc, force: false) },
                            onForceQuit: { pendingForceQuit = proc }
                        )
                    }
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

private struct MonitorProcessRow: View {
    let process: ProcessReading
    let highlight: SystemMonitorView.ProcessSort
    let onQuit: () -> Void
    let onForceQuit: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            if let path = process.bundlePath {
                Image(nsImage: Icons.icon(for: path))
                    .resizable()
                    .frame(width: 22, height: 22)
            } else {
                Image(systemName: "gearshape.fill")
                    .foregroundStyle(.secondary)
                    .frame(width: 22, height: 22)
            }
            VStack(alignment: .leading, spacing: 1) {
                Text(process.name)
                    .fontWeight(.medium)
                    .lineLimit(1)
                Text("PID \(process.pid)")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
            Spacer(minLength: 12)
            Text(String(format: "%.1f%%", process.cpuPercent))
                .font(.callout.monospacedDigit())
                .fontWeight(highlight == .cpu ? .semibold : .regular)
                .foregroundStyle(process.cpuPercent >= 80 ? AnyShapeStyle(Theme.hazard) : (highlight == .cpu ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary)))
                .frame(width: 66, alignment: .trailing)
            Text(Int64(process.memoryBytes).bytes)
                .font(.callout.monospacedDigit())
                .fontWeight(highlight == .memory ? .semibold : .regular)
                .foregroundStyle(highlight == .memory ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                .frame(width: 84, alignment: .trailing)
            Menu {
                if let path = process.bundlePath {
                    Button("Show in Finder") { Finder.reveal(path) }
                }
                if process.canTerminate {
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
        .padding(.vertical, Theme.Space.rowY)
    }
}
