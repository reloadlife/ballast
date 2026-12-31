import AppKit
import BallastCore
import SwiftUI

/// Ultra-minimal, icon-and-glyph topbar readout for macOS: custom CPU bar
/// glyph, circular RAM ring glyph, compact disk free, stacked micro network
/// rates, and an instant culprit dot when an app is hammering the Mac.
struct MenuBarStatusStrip: View {
    let model: AppModel
    let monitor: SystemMonitor

    private var prefs: Preferences { model.preferences }
    private var snap: SystemSnapshot { monitor.snapshot }

    private var cpuHigh: Bool { snap.cpu.total >= 0.85 }
    private var memHigh: Bool { snap.memory.pressure != .normal || snap.memory.usedFraction >= 0.88 }
    private var hasCulprit: Bool { !snap.culprits.isEmpty }
    private var showsAnyMetric: Bool {
        prefs.menuBarShowsCPU || prefs.menuBarShowsMemory || prefs.menuBarShowsFreeSpace || prefs.menuBarShowsNetwork
    }

    var body: some View {
        HStack(spacing: 6) {
            if !showsAnyMetric || hasCulprit || model.isLowOnSpace {
                Image(systemName: hasCulprit ? "bolt.circle.fill" : "internaldrive")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle((hasCulprit || model.isLowOnSpace) ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
            }

            if prefs.menuBarShowsCPU {
                HStack(spacing: 3.5) {
                    MenuBarCPUGlyph(load: snap.cpu.total, alert: cpuHigh)
                    Text("\(snap.cpu.percent)%")
                        .font(.system(size: 11, weight: .semibold).monospacedDigit())
                        .foregroundStyle(cpuHigh ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                }
            }

            if prefs.menuBarShowsMemory && snap.memory.total > 0 {
                HStack(spacing: 3.5) {
                    MenuBarRingGlyph(fraction: snap.memory.usedFraction, alert: memHigh)
                    Text("\(snap.memory.percent)%")
                        .font(.system(size: 11, weight: .semibold).monospacedDigit())
                        .foregroundStyle(memHigh ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                }
            }

            if prefs.menuBarShowsFreeSpace && model.totalBytes > 0 {
                HStack(spacing: 3) {
                    Image(systemName: "internaldrive")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(model.isLowOnSpace ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
                    Text(compactDisk(model.freeBytes))
                        .font(.system(size: 11, weight: .semibold).monospacedDigit())
                        .foregroundStyle(model.isLowOnSpace ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                }
            }

            if prefs.menuBarShowsNetwork {
                VStack(alignment: .trailing, spacing: -1) {
                    Text("↓\(RateText.compactRate(snap.network.downloadBytesPerSec))")
                    Text("↑\(RateText.compactRate(snap.network.uploadBytesPerSec))")
                }
                .font(.system(size: 8.5, weight: .semibold).monospacedDigit())
                .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 6)
        .frame(height: 22)
        .fixedSize()
        .help(tooltipText)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(tooltipText)
    }

    private func compactDisk(_ bytes: Int64) -> String {
        bytes.compactBytes
            .replacingOccurrences(of: " GB", with: "G")
            .replacingOccurrences(of: " TB", with: "T")
            .replacingOccurrences(of: " MB", with: "M")
    }

    private var tooltipText: String {
        if let top = snap.culprits.first {
            return "Ballast · Heavy load: \(top.group.name) (\(top.summary))"
        }
        return "Ballast · CPU \(snap.cpu.percent)% · RAM \(snap.memory.percent)% · \(model.freeBytes.compactBytes) free"
    }
}

/// Legacy MenuBarLabel kept for any existing tests/previews referencing it.
struct MenuBarLabel: View {
    let model: AppModel

    var body: some View {
        MenuBarStatusStrip(model: model, monitor: SystemMonitor.shared)
    }
}

/// The panel's tabs.
enum MenuBarTab: String, CaseIterable, Identifiable {
    case all, cpu, ram, disk, net

    var id: Self { self }

    var label: String {
        switch self {
        case .disk: "Disk"
        case .net: "Network"
        default: title
        }
    }

    var title: String {
        switch self {
        case .all: "Overview"
        case .cpu: "CPU"
        case .ram: "Memory"
        case .disk: "Storage"
        case .net: "Network, Power & Fans"
        }
    }
}

/// The panel under the menu bar item: free space first, then what the Mac is
/// doing and which apps do it, on one flat ground with hairlines between.
struct MenuBarContent: View {
    let model: AppModel
    var monitor: SystemMonitor = SystemMonitor.shared
    var panelState: MenuBarPanelState = MenuBarPanelState()
    var onTogglePin: () -> Void = {}
    var onDismiss: () -> Void = {}
    var onResize: () -> Void = {}
    var preview: MenuFigures?

    private let updater = AppUpdater.shared

    @State var tab: MenuBarTab = .all
    @State private var processSort: ProcessSort = .cpu
    @State private var groupByApp = true
    @State private var segments: [DepthBar.Segment] = []

    enum ProcessSort: String, CaseIterable {
        case cpu = "CPU"
        case ram = "Memory"
    }

    private var snap: SystemSnapshot { monitor.snapshot }

    private var figures: MenuFigures {
        preview ?? MenuFigures(free: model.freeBytes, total: model.totalBytes,
                               segments: model.hasIndex ? segments : nil, reclaimable: model.reclaimable,
                               grewToday: model.growth.today.flatMap { $0 >= Growth.minimum ? $0 : nil },
                               isLow: model.isLowOnSpace)
    }

    private var cpuAccent: Color {
        if snap.cpu.total >= 0.85 { return Theme.hazard }
        if snap.cpu.total >= 0.65 { return Theme.verdictCaution }
        return Theme.sea
    }

    private var memAccent: Color {
        if snap.memory.pressure == .critical || snap.memory.usedFraction >= 0.92 { return Theme.hazard }
        if snap.memory.pressure == .warning || snap.memory.usedFraction >= 0.82 { return Theme.verdictCaution }
        return Theme.depth[2]
    }

    private var healthStatus: (label: String, detail: String?, color: Color) {
        let cores = max(snap.cpu.coreCount, 1)
        let load1 = snap.cpu.loadAverage.first ?? 0
        if snap.thermalState.rawValue >= 2 {
            return (snap.thermalState.title, String(format: "Load %.1f", load1), Theme.hazard)
        }
        if snap.memory.pressure == .critical {
            return ("Memory critical", String(format: "Load %.1f", load1), Theme.hazard)
        }
        if snap.cpu.total >= 0.85 {
            return ("Heavy CPU", String(format: "Load %.1f", load1), Theme.hazard)
        }
        if snap.memory.pressure == .warning || snap.memory.usedFraction >= 0.85 {
            let note = load1 >= Double(cores) ? String(format: "Load %.1f", load1) : nil
            return ("Memory tight", note, Theme.verdictCaution)
        }
        if load1 >= Double(cores) * 1.15 {
            return ("High load", String(format: "Load %.1f", load1), Theme.verdictCaution)
        }
        if snap.cpu.total >= 0.55 || snap.thermalState == .fair {
            return ("Active", load1 > 0 ? String(format: "Load %.1f", load1) : nil, Theme.sea)
        }
        return ("All clear", nil, Theme.verdictSafe)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            topControlBar
                .padding(.leading, 14)
                .padding(.trailing, 6)

            hairlineDivider

            ScrollView(.vertical, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 0) {
                    switch tab {
                    case .all: allOverviewContent
                    case .cpu: cpuDetailContent
                    case .ram: ramDetailContent
                    case .disk: diskDetailContent
                    case .net: netAndPowerContent
                    }
                }
            }
            .frame(maxHeight: 540)

            hairlineDivider

            footerActions
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
        }
        .frame(width: 348)
        .background(Theme.water, in: .rect(cornerRadius: Theme.Radius.panel, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: Theme.Radius.panel, style: .continuous)
                .strokeBorder(Theme.contour, lineWidth: 1)
        )
        .onChange(of: model.depthKey, initial: true) { segments = model.depthSegments }
        .onChange(of: tab) { onResize() }
    }

    private var hairlineDivider: some View {
        Rectangle()
            .fill(Theme.contour)
            .frame(height: 1)
    }

    // MARK: Tabs

    private var topControlBar: some View {
        HStack(spacing: 0) {
            HStack(spacing: 14) {
                ForEach(MenuBarTab.allCases) { item in
                    Button {
                        Motion.with(Motion.feedback) { tab = item }
                    } label: {
                        // The widest weight holds the place, so nothing shifts.
                        Text(item.label).fontWeight(.bold).hidden()
                            .overlay { Text(item.label).fontWeight(tab == item ? .bold : .medium).fixedSize() }
                            .foregroundStyle(tab == item ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                            .frame(height: 38)
                            .overlay(alignment: .bottom) {
                                Rectangle().fill(tab == item ? Theme.ink : .clear).frame(height: 2)
                            }
                            .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .help(item.title)
                    .accessibilityLabel(item.title)
                    .accessibilityAddTraits(tab == item ? .isSelected : [])
                }
            }
            .font(.system(size: 12))
            Spacer(minLength: 0)
            GhostIconButton(
                symbol: panelState.isPinned ? "pin.fill" : "pin",
                active: panelState.isPinned,
                help: panelState.isPinned ? "Unpin panel" : "Pin panel open",
                action: onTogglePin
            )
            GhostIconButton(
                symbol: "arrow.up.left.and.arrow.down.right",
                active: false,
                help: "Open Performance",
                action: { openPane(.monitor) }
            )
        }
    }

    // MARK: Overview Tab (Open Hairline Instrument)

    private var allOverviewContent: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !snap.culprits.isEmpty {
                culpritSection
                hairlineDivider
            }

            MenuSummary(figures: figures, onClean: { openPane(.cleanup) }) {}
                .padding(.horizontal, 14)
                .padding(.vertical, 12)

            hairlineDivider

            // Open two-column CPU + Memory hero strip
            HStack(spacing: 0) {
                VitalHeroColumn(
                    label: "CPU",
                    value: "\(snap.cpu.percent)%",
                    detail: snap.thermals.cpuTempC.map { String(format: "%.0f°C", $0) }
                        ?? snap.cpu.loadAverage.first.map { String(format: "Load %.1f", $0) } ?? "",
                    accent: cpuAccent,
                    highlightValue: snap.cpu.total >= 0.85,
                    history: monitor.cpuHistory
                ) { tab = .cpu }

                Rectangle()
                    .fill(Theme.contour)
                    .frame(width: 1)

                VitalHeroColumn(
                    label: "Memory",
                    value: "\(snap.memory.percent)%",
                    detail: snap.memory.total > 0
                        ? "\(RateText.memory(snap.memory.used)) / \(RateText.memory(snap.memory.total))"
                        : "—",
                    accent: memAccent,
                    highlightValue: snap.memory.pressure == .critical || snap.memory.usedFraction >= 0.92,
                    history: monitor.memoryHistory
                ) { tab = .ram }
            }

            hairlineDivider

            // Clean inline I/O telemetry strip (Net + Disk with /s units)
            HStack(spacing: 0) {
                InlineIOStripButton(
                    symbol: "arrow.up.arrow.down",
                    primaryPrefix: "↓",
                    primaryValue: RateText.bytesPerSecond(snap.network.downloadBytesPerSec),
                    secondaryPrefix: "↑",
                    secondaryValue: RateText.bytesPerSecond(snap.network.uploadBytesPerSec),
                    help: "Network throughput"
                ) { tab = .net }

                Rectangle()
                    .fill(Theme.contour)
                    .frame(width: 1)

                InlineIOStripButton(
                    symbol: "internaldrive",
                    primaryPrefix: "R",
                    primaryValue: RateText.bytesPerSecond(snap.diskIO.readBytesPerSec),
                    secondaryPrefix: "W",
                    secondaryValue: RateText.bytesPerSecond(snap.diskIO.writeBytesPerSec),
                    help: "Disk read / write throughput"
                ) { tab = .disk }
            }

            hairlineDivider

            // Top Apps / Processes with clean single segmented sort + proportional heat bars
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Button {
                        Motion.with(Motion.feedback) { groupByApp.toggle() }
                    } label: {
                        HStack(spacing: 4) {
                            Text(groupByApp ? "Top apps" : "Processes")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                            Image(systemName: "chevron.up.chevron.down")
                                .font(.system(size: 8.5, weight: .semibold))
                                .foregroundStyle(.secondary)
                        }
                        .padding(.vertical, 2)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(groupByApp ? "Switch to individual processes" : "Switch to grouped apps")

                    Spacer()

                    HStack(spacing: 4) {
                        ForEach(ProcessSort.allCases, id: \.self) { sort in
                            Button(sort.rawValue) {
                                Motion.with(Motion.feedback) { processSort = sort }
                            }
                            .buttonStyle(PanelChip(look: processSort == sort ? .selected : .plain))
                            .accessibilityAddTraits(processSort == sort ? .isSelected : [])
                        }
                    }
                }

                if groupByApp {
                    groupedAppListView(limit: 5, highlight: processSort)
                } else {
                    processListView(
                        processes: Array((processSort == .cpu ? snap.topCPU : snap.topMemory).prefix(5)),
                        highlight: processSort
                    )
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)

            hairlineDivider

            statusLine
        }
    }

    // MARK: Status Line, Culprit Alert

    private var statusLine: some View {
        let status = healthStatus
        return HStack(spacing: 6) {
            RoundedRectangle(cornerRadius: 2)
                .fill(status.color)
                .frame(width: 8, height: 8)
            Text(status.label).fontWeight(.semibold)
            if let detail = status.detail {
                Text(detail).foregroundStyle(.secondary)
            }
            Spacer(minLength: 4)
            HStack(spacing: 10) {
                if snap.uptime > 0 {
                    Text("Up \(RateText.uptime(snap.uptime))")
                }
                batteryLabel
            }
            .foregroundStyle(.secondary)
        }
        .font(.caption.monospacedDigit())
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
    }

    @ViewBuilder
    private var batteryLabel: some View {
        if let battery = snap.battery {
            Label("\(battery.percent)%", systemImage: battery.isCharging ? "battery.100percent.bolt" : "battery.100percent")
                .labelStyle(TightIconLabelStyle())
                .foregroundStyle(battery.percent <= 15 && !battery.isCharging ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
                .help(battery.isCharging ? "Charging" : (battery.isPluggedIn ? "Power Adapter" : "On Battery"))
        }
    }

    private var culpritSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Heavy load right now")
                .font(.caption.weight(.semibold))
                .foregroundStyle(Theme.hazard)
            ForEach(snap.culprits) { culprit in
                CulpritRow(
                    culprit: culprit,
                    onQuit: { monitor.terminateGroup(culprit.group, force: false) },
                    onForceQuit: { monitor.terminateGroup(culprit.group, force: true) }
                )
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(Theme.hazard.opacity(0.1))
    }

    // MARK: CPU Detail Tab

    private var cpuDetailContent: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(snap.cpu.percent)%")
                            .font(Theme.hero(34))
                            .foregroundStyle(snap.cpu.total >= 0.85 ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                        Text("User \(Int((snap.cpu.user * 100).rounded()))% · System \(Int((snap.cpu.system * 100).rounded()))% · Idle \(Int((snap.cpu.idle * 100).rounded()))%")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    if let load1 = snap.cpu.loadAverage.first {
                        VStack(alignment: .trailing, spacing: 1) {
                            Text(String(format: "%.2f", load1))
                                .font(.callout.weight(.semibold).monospacedDigit())
                            Text("1m load")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                    }
                }

                SparklineChart(
                    values: monitor.cpuHistory,
                    maxValue: 1.0,
                    tint: cpuAccent,
                    fillOpacity: 0.20,
                    lineWidth: 1.7,
                    showEndDot: true
                )
                .frame(height: 52)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)

            if !snap.cpu.perCore.isEmpty {
                hairlineDivider
                VStack(alignment: .leading, spacing: 6) {
                    Text(coreSubtitle)
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.secondary)
                    HStack(alignment: .bottom, spacing: 3) {
                        ForEach(Array(snap.cpu.perCore.enumerated()), id: \.offset) { idx, load in
                            GeometryReader { geo in
                                VStack(spacing: 0) {
                                    Spacer(minLength: 0)
                                    RoundedRectangle(cornerRadius: 2, style: .continuous)
                                        .fill(load >= 0.85 ? Theme.hazard : (load >= 0.55 ? Theme.sea : Theme.depth[2].opacity(0.75)))
                                        .frame(height: max(geo.size.height * CGFloat(load), 2.5))
                                }
                            }
                            .frame(height: 32)
                            .help("Core \(idx + 1): \(Int((load * 100).rounded()))%")
                        }
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
            }

            hairlineDivider

            VStack(alignment: .leading, spacing: 6) {
                Text("Using the most CPU")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                groupedAppListView(limit: 6, highlight: .cpu)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
    }

    private var coreSubtitle: String {
        if snap.cpu.performanceCores > 0 && snap.cpu.efficiencyCores > 0 {
            return "\(snap.cpu.coreCount) Cores · \(snap.cpu.performanceCores)P + \(snap.cpu.efficiencyCores)E"
        }
        return "\(snap.cpu.coreCount) Cores"
    }

    // MARK: RAM Detail Tab

    private var ramDetailContent: some View {
        let mem = snap.memory
        return VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(mem.percent)%")
                            .font(Theme.hero(34))
                            .foregroundStyle(mem.pressure == .critical ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                        if mem.total > 0 {
                            Text("\(RateText.memory(mem.used)) used of \(RateText.memory(mem.total))")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    Text(mem.pressure.title)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(mem.pressure == .normal ? Theme.verdictSafe : memAccent)
                }

                MemoryCompositionBar(memory: mem, height: 7)

                VStack(spacing: 4.5) {
                    memRow("App Memory", bytes: mem.app, swatch: Theme.depth[4])
                    memRow("Wired", bytes: mem.wired, swatch: Theme.depth[3])
                    memRow("Compressed", bytes: mem.compressed, swatch: Theme.depth[2])
                    memRow("Cached Files", bytes: mem.cached, swatch: Theme.depth[0])
                    HStack {
                        Text("Swap Used")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Spacer()
                        Text(mem.swapTotal > 0
                             ? "\(RateText.memory(mem.swapUsed)) / \(RateText.memory(mem.swapTotal))"
                             : RateText.memory(mem.swapUsed))
                            .font(.caption.weight(.medium).monospacedDigit())
                            .foregroundStyle(mem.swapUsed > 2_000_000_000 ? AnyShapeStyle(Theme.verdictCaution) : AnyShapeStyle(.primary))
                    }
                    .padding(.top, 2)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)

            hairlineDivider

            VStack(alignment: .leading, spacing: 6) {
                Text("Using the most memory")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                groupedAppListView(limit: 6, highlight: .ram)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
    }

    private func memRow(_ label: String, bytes: UInt64, swatch: Color) -> some View {
        HStack(spacing: 7) {
            RoundedRectangle(cornerRadius: 2).fill(swatch).frame(width: 8, height: 8)
            Text(label).font(.caption).foregroundStyle(.secondary)
            Spacer()
            Text(RateText.memory(bytes)).font(.caption.weight(.medium).monospacedDigit())
        }
    }

    // MARK: Disk Detail Tab

    private var diskDetailContent: some View {
        VStack(alignment: .leading, spacing: 0) {
            MenuSummary(figures: figures, showsBlock: true) { MenuStatus(model: model) }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)

            hairlineDivider

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Disk activity")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text("R \(RateText.bytesPerSecond(snap.diskIO.readBytesPerSec)) · W \(RateText.bytesPerSecond(snap.diskIO.writeBytesPerSec))")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                DualSparklineChart(primary: monitor.diskReadHistory, secondary: monitor.diskWriteHistory)
                    .frame(height: 40)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)

            hairlineDivider

            HStack(spacing: 8) {
                Button {
                    openPane(.cleanup)
                } label: {
                    Text(figures.reclaimable > 0 ? "Clean \(figures.reclaimable.compactBytes)" : "Open Clean Up")
                        .monospacedDigit()
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.ink)
                .disabled(figures.segments == nil)

                Button {
                    Task { await model.update() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.bordered)
                .disabled(model.isBusyWithUserWork || !model.hasIndex)
                .help("Refresh disk index")
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
    }

    // MARK: Net & Power Tab

    private var netAndPowerContent: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text(snap.network.interfaceName ?? "Network")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Spacer()
                    if let ip = snap.network.ipAddress {
                        Text(ip)
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    }
                }
                HStack(spacing: 16) {
                    HStack(spacing: 4) {
                        Text("↓").foregroundStyle(Theme.sea)
                        Text(RateText.bytesPerSecond(snap.network.downloadBytesPerSec))
                    }
                    .font(.callout.weight(.semibold).monospacedDigit())

                    HStack(spacing: 4) {
                        Text("↑").foregroundStyle(.secondary)
                        Text(RateText.bytesPerSecond(snap.network.uploadBytesPerSec))
                    }
                    .font(.callout.weight(.medium).monospacedDigit())
                    .foregroundStyle(.secondary)
                }
                DualSparklineChart(primary: monitor.netInHistory, secondary: monitor.netOutHistory)
                    .frame(height: 48)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)

            if let battery = snap.battery {
                hairlineDivider
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Label("\(battery.percent)%",
                              systemImage: battery.isCharging ? "battery.100percent.bolt" : "battery.100percent")
                            .font(.callout.weight(.semibold).monospacedDigit())
                            .foregroundStyle(battery.percent <= 15 && !battery.isCharging ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                        Text(battery.isCharging ? "Charging" : (battery.isPluggedIn ? "Plugged in" : "On battery"))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Spacer()
                        if let mins = battery.timeRemainingMinutes {
                            let h = mins / 60
                            let m = mins % 60
                            Text(h > 0 ? "\(h)h \(m)m" : "\(m)m")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                    SizeBar(
                        fraction: Double(battery.percent) / 100.0,
                        tint: battery.percent <= 15 && !battery.isCharging ? Theme.hazard : Theme.verdictSafe
                    )
                    .frame(height: 5)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
            }

            if !snap.thermals.sensors.isEmpty || !snap.thermals.fans.isEmpty {
                hairlineDivider
                VStack(alignment: .leading, spacing: 7) {
                    HStack {
                        Text("Heat and fans")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                        Spacer()
                        HStack(spacing: 8) {
                            if let cpuC = snap.thermals.cpuTempC {
                                Text(String(format: "CPU %.0f°C", cpuC))
                                    .foregroundStyle(cpuC >= 85 ? Theme.hazard : (cpuC >= 68 ? Theme.verdictCaution : .primary))
                            }
                            if let gpuC = snap.thermals.gpuTempC {
                                Text(String(format: "GPU %.0f°C", gpuC))
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .font(.caption2.weight(.medium).monospacedDigit())
                    }

                    if !snap.thermals.fans.isEmpty {
                        ForEach(snap.thermals.fans) { fan in
                            HStack(spacing: 6) {
                                Image(systemName: "fan.fill")
                                    .font(.system(size: 10))
                                    .foregroundStyle(fan.isManual ? Theme.verdictCaution : Theme.sea)
                                Text(fan.name)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                Spacer()
                                Text("\(fan.actualRPM.formatted()) RPM")
                                    .font(.caption.weight(.medium).monospacedDigit())
                                Text(fan.isManual ? "Manual" : "Auto")
                                    .font(.caption2)
                                    .foregroundStyle(fan.isManual ? AnyShapeStyle(Theme.verdictCaution) : AnyShapeStyle(.secondary))
                            }
                        }

                        HStack(spacing: 5) {
                            ForEach([FanPreset.auto, .balanced, .cool, .fullBlast]) { preset in
                                Button {
                                    monitor.applyFanPreset(preset)
                                } label: {
                                    Text(preset == .fullBlast ? "Max" : preset.rawValue).frame(maxWidth: .infinity)
                                }
                                .buttonStyle(PanelChip(look: preset == .auto && !snap.thermals.anyManualFan ? .selected : .plain))
                                .disabled(monitor.isUpdatingFans)
                            }
                        }
                        .padding(.top, 2)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
            }

            hairlineDivider

            HStack {
                Label(snap.thermalState.title, systemImage: "thermometer.medium")
                    .foregroundStyle(snap.thermalState.rawValue >= 2 ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
                Spacer()
                Label("Up \(RateText.uptime(snap.uptime))", systemImage: "clock")
                    .foregroundStyle(.secondary)
            }
            .font(.caption.weight(.medium).monospacedDigit())
            .labelStyle(TightIconLabelStyle())
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
    }

    // MARK: Process Lists

    @ViewBuilder
    private func groupedAppListView(limit: Int, highlight: ProcessSort) -> some View {
        let sorted: [AppResourceGroup] = {
            switch highlight {
            case .cpu:
                snap.appGroups.sorted { ($0.cpuPercent, $0.memoryBytes) > ($1.cpuPercent, $1.memoryBytes) }
            case .ram:
                snap.appGroups.sorted { ($0.memoryBytes, $0.cpuPercent) > ($1.memoryBytes, $1.cpuPercent) }
            }
        }()
        let maxCPU = max(sorted.first?.cpuPercent ?? 100, 50)
        let maxRAM = max(Double(snap.memory.total), Double(sorted.first?.memoryBytes ?? 1), 1)
        if sorted.isEmpty {
            Text("Sampling…")
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.vertical, 4)
                .padding(.horizontal, 4)
        } else {
            VStack(spacing: 2) {
                ForEach(Array(sorted.prefix(limit))) { group in
                    let barFraction: Double = switch highlight {
                    case .cpu: min(group.cpuPercent / maxCPU, 1)
                    case .ram: min(Double(group.memoryBytes) / (maxRAM * 0.45), 1)
                    }
                    LoadRow(
                        name: group.name, bundlePath: group.bundlePath, count: group.processCount,
                        cpuPercent: group.cpuPercent, memoryBytes: group.memoryBytes,
                        highlight: highlight, share: barFraction,
                        canStop: group.canTerminate, isApp: group.isGUIApp,
                        onQuit: { monitor.terminateGroup(group, force: false) },
                        onForceQuit: { monitor.terminateGroup(group, force: true) }
                    )
                }
            }
        }
    }

    @ViewBuilder
    private func processListView(processes: [ProcessReading], highlight: ProcessSort) -> some View {
        let maxCPU = max(processes.first?.cpuPercent ?? 100, 50)
        let maxRAM = max(Double(snap.memory.total), Double(processes.first?.memoryBytes ?? 1), 1)
        if processes.isEmpty {
            Text("Sampling…")
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.vertical, 4)
                .padding(.horizontal, 4)
        } else {
            VStack(spacing: 2) {
                ForEach(processes) { proc in
                    let barFraction: Double = switch highlight {
                    case .cpu: min(proc.cpuPercent / maxCPU, 1)
                    case .ram: min(Double(proc.memoryBytes) / (maxRAM * 0.45), 1)
                    }
                    LoadRow(
                        name: proc.name, bundlePath: proc.bundlePath,
                        cpuPercent: proc.cpuPercent, memoryBytes: proc.memoryBytes,
                        highlight: highlight, share: barFraction,
                        canStop: proc.canTerminate, isApp: proc.bundlePath != nil,
                        onQuit: { monitor.terminateProcess(proc, force: false) }
                    )
                }
            }
        }
    }

    // MARK: Whisper-Quiet Footer

    private var footerActions: some View {
        HStack(spacing: 3) {
            footerIconButton(symbol: "macwindow", label: "Ballast", help: "Open Ballast") {
                openPane(.overview)
            }
            footerIconButton(symbol: "waveform.path.ecg", label: "Performance", help: "Open Performance") {
                openPane(.monitor)
            }
            Spacer()
            if updater.isAvailable {
                Button {
                    onDismiss()
                    updater.checkForUpdates()
                } label: {
                    Image(systemName: "arrow.down.circle").font(.system(size: 12))
                }
                .buttonStyle(CompactFooterButtonStyle())
                .disabled(!updater.canCheckForUpdates)
                .help("Check for Updates…")
            }
            Button {
                onDismiss()
                MainWindow.openSettings()
            } label: {
                Image(systemName: "gearshape").font(.system(size: 12))
            }
            .buttonStyle(CompactFooterButtonStyle())
            .help("Settings…")
            Button {
                NSApp.terminate(nil)
            } label: {
                Image(systemName: "power").font(.system(size: 12))
            }
            .buttonStyle(CompactFooterButtonStyle())
            .help("Quit Ballast")
        }
    }

    private func footerIconButton(symbol: String, label: String, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(label, systemImage: symbol)
                .font(.caption.weight(.medium))
                .labelStyle(TightIconLabelStyle())
        }
        .buttonStyle(CompactFooterButtonStyle())
        .help(help)
    }

    private func openPane(_ pane: Pane) {
        onDismiss()
        model.requestedPane = pane
        MainWindow.show()
    }
}

// MARK: - Supporting Controls

private struct VitalHeroColumn: View {
    let label: String
    let value: String
    let detail: String
    let accent: Color
    let highlightValue: Bool
    let history: [Double]
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(label)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 2)
                    Text(detail)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Text(value)
                    .font(Theme.hero(30))
                    .foregroundStyle(highlightValue ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                    .lineLimit(1)
                SparklineChart(
                    values: history,
                    maxValue: 1.0,
                    tint: accent,
                    fillOpacity: 0.16,
                    lineWidth: 1.5,
                    showEndDot: true
                )
                .frame(height: 24)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 11)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(hovered ? Theme.shoal : .clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
    }
}

private struct InlineIOStripButton: View {
    let symbol: String
    let primaryPrefix: String
    let primaryValue: String
    let secondaryPrefix: String
    let secondaryValue: String
    let help: String
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: symbol)
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(.secondary)
                HStack(spacing: 6) {
                    HStack(spacing: 2) {
                        Text(primaryPrefix).foregroundStyle(.secondary)
                        Text(primaryValue).foregroundStyle(.primary)
                    }
                    HStack(spacing: 2) {
                        Text(secondaryPrefix).foregroundStyle(.secondary)
                        Text(secondaryValue).foregroundStyle(.secondary)
                    }
                }
                .font(.system(size: 10.5, weight: .medium).monospacedDigit())
                .lineLimit(1)
                .minimumScaleFactor(0.85)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7.5)
            .frame(maxWidth: .infinity)
            .background(hovered ? Theme.shoal : .clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(help)
        .onHover { hovered = $0 }
    }
}

private struct GhostIconButton: View {
    let symbol: String
    let active: Bool
    let help: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(active ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
        }
        .buttonStyle(CompactFooterButtonStyle())
        .help(help)
        .accessibilityLabel(help)
        .accessibilityAddTraits(active ? .isSelected : [])
    }
}

private struct TightIconLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 4) {
            configuration.icon
            configuration.title
        }
    }
}

/// Button styles can't hold hover state themselves; a view inside can.
private struct Hovering<Content: View>: View {
    @ViewBuilder let content: (Bool) -> Content
    @State private var hovered = false

    var body: some View {
        content(hovered).contentShape(.rect).onHover { hovered = $0 }
    }
}

/// The panel's small buttons, all one flat plate.
private struct PanelChip: ButtonStyle {
    enum Look { case plain, selected, accent, destructive }
    var look = Look.plain

    func makeBody(configuration: Configuration) -> some View {
        Hovering { hovered in plate(configuration, hovered: hovered) }
    }

    private func plate(_ configuration: Configuration, hovered: Bool) -> some View {
        let (ink, plate): (Color, Color) = switch look {
        case .plain: (.primary, hovered ? Theme.depth[1] : Theme.depth[0])
        case .selected: (Theme.onInk, Theme.ink)
        case .accent: (Theme.onAccent, Theme.accent)
        case .destructive: (.white, Theme.destructive)
        }
        return configuration.label
            .font(.caption.weight(.semibold))
            .foregroundStyle(ink)
            .padding(.horizontal, 8)
            .padding(.vertical, look == .accent ? 5 : 2.5)
            .background(plate, in: .rect(cornerRadius: Theme.Radius.bar))
            .opacity(configuration.isPressed ? 0.75 : 1)
    }
}

/// Quit, and Force Quit or Stop behind one more click.
private struct StopButtons: View {
    let name: String
    /// An app is asked to quit; a bare process is stopped, once confirmed.
    let isApp: Bool
    let onQuit: () -> Void
    var onForceQuit: (() -> Void)?
    @State private var confirming = false

    var body: some View {
        HStack(spacing: 4) {
            if confirming {
                Button(isApp ? "Force Quit" : "Stop") {
                    confirming = false
                    if isApp { onForceQuit?() } else { onQuit() }
                }
                .buttonStyle(PanelChip(look: .destructive))
                .help(isApp ? "Confirm Force Quit" : "Confirm Stop")
            } else if isApp {
                Button("Quit", action: onQuit)
                    .buttonStyle(PanelChip())
                    .help("Quit \(name)")
                if onForceQuit != nil {
                    Button { confirming = true } label: { Image(systemName: "xmark") }
                        .buttonStyle(PanelChip())
                        .help("Force Quit \(name)")
                        .accessibilityLabel("Force Quit \(name)")
                }
            } else {
                Button("Stop") { confirming = true }
                    .buttonStyle(PanelChip())
                    .help("Stop \(name)")
            }
        }
    }
}

private struct LoadIcon: View {
    let bundlePath: String?
    var fallback = "terminal"

    var body: some View {
        if let bundlePath {
            Image(nsImage: Icons.icon(for: bundlePath)).resizable().frame(width: 16, height: 16)
        } else {
            Image(systemName: fallback)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(.secondary)
                .frame(width: 16, height: 16)
        }
    }
}

/// An app that is loading the Mac right now, with its way out always shown.
private struct CulpritRow: View {
    let culprit: SystemCulprit
    let onQuit: () -> Void
    let onForceQuit: () -> Void
    /// Leaving the row takes an open Force Quit back.
    @State private var visit = 0

    var body: some View {
        HStack(spacing: 7) {
            LoadIcon(bundlePath: culprit.group.bundlePath, fallback: culprit.kind.symbol)
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 4) {
                    Text(culprit.group.name).font(.caption.weight(.semibold)).lineLimit(1)
                    if culprit.group.processCount > 1 {
                        Text("×\(culprit.group.processCount)")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
                Text(culprit.summary)
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(Theme.hazard)
            }
            Spacer(minLength: 4)
            if culprit.group.canTerminate {
                StopButtons(name: culprit.group.name, isApp: true, onQuit: onQuit, onForceQuit: onForceQuit).id(visit)
            }
        }
        .onHover { if !$0 { visit += 1 } }
    }
}

/// One app or process: its share as a flat block behind the row, processor
/// and memory at the end, and Quit or Stop in their place under the pointer.
private struct LoadRow: View {
    let name: String
    let bundlePath: String?
    var count = 1
    let cpuPercent: Double
    let memoryBytes: UInt64
    let highlight: MenuBarContent.ProcessSort
    let share: Double
    let canStop: Bool
    let isApp: Bool
    let onQuit: () -> Void
    var onForceQuit: (() -> Void)?
    @State private var hovered = false

    private var isHeavy: Bool { cpuPercent >= 70 }

    var body: some View {
        HStack(spacing: 7) {
            LoadIcon(bundlePath: bundlePath)
            Text(name).fontWeight(.medium).lineLimit(1)
            if count > 1 {
                Text("×\(count)").font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
            }
            Spacer(minLength: 4)
            if hovered && canStop {
                StopButtons(name: name, isApp: isApp, onQuit: onQuit, onForceQuit: onForceQuit)
            } else {
                Text(String(format: "%.1f%%", cpuPercent))
                    .fontWeight(highlight == .cpu ? .semibold : .regular)
                    .foregroundStyle(isHeavy ? AnyShapeStyle(Theme.hazard) : highlight == .cpu ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                    .frame(width: 48, alignment: .trailing)
                Text(RateText.memory(memoryBytes))
                    .fontWeight(highlight == .ram ? .semibold : .regular)
                    .foregroundStyle(highlight == .ram ? .primary : .secondary)
                    .frame(width: 54, alignment: .trailing)
            }
        }
        .font(.caption.monospacedDigit())
        .padding(.horizontal, 6)
        .frame(height: 25)
        .background(alignment: .leading) {
            GeometryReader { geo in
                Rectangle()
                    .fill(isHeavy ? Theme.hazard.opacity(0.18) : Theme.depth[0])
                    .frame(width: geo.size.width * min(max(share, 0), 1))
            }
            .background(hovered ? Theme.shoal : .clear)
            .clipShape(.rect(cornerRadius: Theme.Radius.bar))
        }
        .onHover { hovered = $0 }
    }
}

private struct CompactFooterButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        Hovering { hovered in
            configuration.label
                .foregroundStyle(hovered ? .primary : .secondary)
                .padding(.horizontal, 7)
                .padding(.vertical, 5)
                .background(configuration.isPressed ? Theme.depth[0] : hovered ? Theme.shoal : .clear,
                            in: .rect(cornerRadius: Theme.Radius.bar))
        }
    }
}

/// The disk's figures as plain values, so the panel previews and
/// snapshots without the model.
struct MenuFigures {
    var free: Int64
    var total: Int64
    var volume = Paths.volumeName
    /// Nil before the first scan: a plain used-space bar instead.
    var segments: [DepthBar.Segment]?
    var reclaimable: Int64 = 0
    var grewToday: Int64?
    var isLow = false
}

/// Free space as the panel's one big figure, and what fills the disk: a
/// flat bar on the Overview, the turning block on the Disk tab.
struct MenuSummary<Status: View>: View {
    let figures: MenuFigures
    var showsBlock = false
    /// Opens Clean Up; the panel's only orange.
    var onClean: (() -> Void)?
    @ViewBuilder var status: Status

    @State private var focused: DepthBar.Category?

    private var tone: AnyShapeStyle { figures.isLow ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary) }

    /// The block under the pointer, or what the figure above means.
    private var caption: String {
        if let focused, focused != .free, let segments = figures.segments {
            let bytes = segments.filter { $0.category == focused }.reduce(0) { $0 + $1.bytes }
            return "\(focused.title), \(bytes.bytes)"
        }
        return "free of \(figures.total.compactBytes) on \(figures.volume)\(figures.isLow ? ", running low" : "")"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center, spacing: 8) {
                VStack(alignment: .leading, spacing: 0) {
                    Sounding(bytes: figures.free, font: Theme.hero(34), style: tone)
                    Text(caption)
                        .font(.caption)
                        .foregroundStyle(focused == nil && figures.isLow ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
                        .monospacedDigit()
                        .lineLimit(1)
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(figures.free.bytes) free of \(figures.total.bytes) on \(figures.volume)")
                Spacer(minLength: 4)
                if let onClean, figures.reclaimable > 0 {
                    Button(action: onClean) {
                        Text("Clean \(figures.reclaimable.compactBytes)").monospacedDigit().fixedSize()
                    }
                    .buttonStyle(PanelChip(look: .accent))
                    .help("\(figures.reclaimable.compactBytes) safe to clean. Opens Clean Up.")
                }
            }

            if let segments = figures.segments, !segments.isEmpty {
                if showsBlock {
                    DiskBlock(segments: segments, free: figures.free, focusedCategory: $focused)
                        .frame(height: 156)
                } else {
                    DepthBar(segments: segments, free: figures.free, total: figures.total, height: 14)
                }
            } else {
                SizeBar(fraction: figures.total > 0 ? Double(max(figures.total - figures.free, 0)) / Double(figures.total) : 0,
                        tint: figures.isLow ? Theme.hazard : Theme.sea)
                    .frame(height: 8)
            }

            VStack(alignment: .leading, spacing: 3) {
                if let grewToday = figures.grewToday {
                    Text("Folders grew \(grewToday.bytes) today").monospacedDigit()
                }
                status
            }
            .font(.caption)
            .foregroundStyle(.secondary)
        }
    }
}

/// What Ballast is doing; a leaf, so progress ticks redraw only this line.
private struct MenuStatus: View {
    let model: AppModel

    var body: some View {
        if let status = model.status {
            HStack(spacing: 6) {
                DepthProgress(fraction: model.progress)
                    .frame(width: 40)
                Text(status.title).lineLimit(1)
            }
        } else if model.overview?.scannedAt != nil {
            TimelineView(.everyMinute) { _ in Text(model.statusLine) }
        } else {
            Text(model.statusLine)
        }
    }
}
