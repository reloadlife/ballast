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

/// Distinct icon-first tabs inside the topbar hover panel.
enum MenuBarTab: String, CaseIterable, Identifiable {
    case all, cpu, ram, disk, net

    var id: Self { self }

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

/// Precision frosted-glass topbar hover/click panel: open hairline layout
/// without nested card clutter, truthful load/memory readouts, proportional
/// per-app heat bars, and instant culprit detection with Quit / Force Quit.
struct MenuBarContent: View {
    let model: AppModel
    var monitor: SystemMonitor = SystemMonitor.shared
    var panelState: MenuBarPanelState = MenuBarPanelState()
    var onTogglePin: () -> Void = {}
    var onDismiss: () -> Void = {}
    var onResize: () -> Void = {}

    @Environment(\.colorScheme) private var colorScheme
    private let updater = AppUpdater.shared

    @State private var tab: MenuBarTab = .all
    @State private var processSort: ProcessSort = .cpu
    @State private var groupByApp = true
    @State private var segments: [DepthBar.Segment] = []

    enum ProcessSort: String, CaseIterable {
        case cpu = "CPU"
        case ram = "RAM"
    }

    private var snap: SystemSnapshot { monitor.snapshot }

    private var hairline: Color {
        Color.primary.opacity(colorScheme == .dark ? 0.11 : 0.08)
    }

    private var activeSegmentFill: Color {
        colorScheme == .dark ? Color.white.opacity(0.14) : Color.white.opacity(0.92)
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
                .padding(.horizontal, 12)
                .padding(.top, 10)
                .padding(.bottom, 9)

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
            .frame(maxHeight: 456)

            hairlineDivider

            footerActions
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
        }
        .frame(width: 348)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 15, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 15, style: .continuous)
                .strokeBorder(
                    LinearGradient(
                        colors: [
                            Color.white.opacity(colorScheme == .dark ? 0.16 : 0.65),
                            Color.primary.opacity(colorScheme == .dark ? 0.12 : 0.10),
                        ],
                        startPoint: .top,
                        endPoint: .bottom
                    ),
                    lineWidth: 0.75
                )
        )
        .onChange(of: model.depthKey, initial: true) { segments = model.depthSegments }
        .onChange(of: tab) { onResize() }
    }

    private var hairlineDivider: some View {
        Rectangle()
            .fill(hairline)
            .frame(height: 0.5)
    }

    // MARK: Unified Top Control Bar (Segmented Icon Switcher + Ghost Actions)

    private var topControlBar: some View {
        HStack(spacing: 8) {
            // Single sleek native-feel segmented pill strip
            HStack(spacing: 2) {
                ForEach(MenuBarTab.allCases) { item in
                    let selected = tab == item
                    Button {
                        Motion.with(Motion.feedback) { tab = item }
                    } label: {
                        tabGlyph(for: item, selected: selected)
                            .foregroundStyle(selected ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                            .frame(maxWidth: .infinity)
                            .frame(height: 24)
                            .background {
                                if selected {
                                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                                        .fill(activeSegmentFill)
                                        .shadow(color: .black.opacity(colorScheme == .dark ? 0.25 : 0.08),
                                                radius: 1.5, y: 0.5)
                                }
                            }
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(item.title)
                    .accessibilityLabel(item.title)
                }
            }
            .padding(2.5)
            .background(Color.primary.opacity(colorScheme == .dark ? 0.08 : 0.055),
                        in: RoundedRectangle(cornerRadius: 8.5, style: .continuous))

            HStack(spacing: 2) {
                GhostIconButton(
                    symbol: panelState.isPinned ? "pin.fill" : "pin",
                    active: panelState.isPinned,
                    help: panelState.isPinned ? "Unpin panel" : "Pin panel open",
                    action: onTogglePin
                )
                GhostIconButton(
                    symbol: "arrow.up.left.and.arrow.down.right",
                    active: false,
                    help: "Open full System Monitor",
                    action: { openPane(.monitor) }
                )
            }
        }
    }

    @ViewBuilder
    private func tabGlyph(for item: MenuBarTab, selected: Bool) -> some View {
        let weight: Font.Weight = selected ? .semibold : .medium
        switch item {
        case .all:
            Image(systemName: "square.grid.2x2")
                .font(.system(size: 11.5, weight: weight))
        case .cpu:
            Image(systemName: "cpu")
                .font(.system(size: 12, weight: weight))
        case .ram:
            MemoryBarsGlyph(size: 12)
        case .disk:
            Image(systemName: "internaldrive")
                .font(.system(size: 11.5, weight: weight))
        case .net:
            Image(systemName: "arrow.up.arrow.down")
                .font(.system(size: 11, weight: weight))
        }
    }

    // MARK: Overview Tab (Open Hairline Instrument)

    private var allOverviewContent: some View {
        VStack(alignment: .leading, spacing: 0) {
            statusAndCulpritSection

            hairlineDivider

            // Open two-column CPU + Memory hero strip
            HStack(spacing: 0) {
                VitalHeroColumn(
                    label: "CPU",
                    value: "\(snap.cpu.percent)%",
                    detail: snap.thermals.cpuTempC.map {
                        String(format: "%.0f°C · %du/%ds", $0, Int((snap.cpu.user * 100).rounded()), Int((snap.cpu.system * 100).rounded()))
                    } ?? "\(Int((snap.cpu.user * 100).rounded()))u · \(Int((snap.cpu.system * 100).rounded()))s",
                    accent: cpuAccent,
                    highlightValue: snap.cpu.total >= 0.85,
                    history: monitor.cpuHistory
                ) { tab = .cpu }

                Rectangle()
                    .fill(hairline)
                    .frame(width: 0.5)
                    .padding(.vertical, 10)

                VitalHeroColumn(
                    label: "RAM",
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
                    .fill(hairline)
                    .frame(width: 0.5)
                    .padding(.vertical, 6)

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
                            Text(groupByApp ? "Top Apps" : "Processes")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                            Image(systemName: "chevron.up.chevron.down")
                                .font(.system(size: 8.5, weight: .semibold))
                                .foregroundStyle(.tertiary)
                        }
                        .padding(.horizontal, 4)
                        .padding(.vertical, 2)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(groupByApp ? "Switch to individual processes" : "Switch to grouped apps")

                    Spacer()

                    HStack(spacing: 1) {
                        ForEach(ProcessSort.allCases, id: \.self) { sort in
                            let active = processSort == sort
                            Button {
                                Motion.with(Motion.feedback) { processSort = sort }
                            } label: {
                                Text(sort.rawValue)
                                    .font(.system(size: 10, weight: active ? .semibold : .medium))
                                    .foregroundStyle(active ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                                    .padding(.horizontal, 8)
                                    .padding(.vertical, 2.5)
                                    .background {
                                        if active {
                                            RoundedRectangle(cornerRadius: 4.5, style: .continuous)
                                                .fill(activeSegmentFill)
                                                .shadow(color: .black.opacity(colorScheme == .dark ? 0.2 : 0.07),
                                                        radius: 1, y: 0.5)
                                        }
                                    }
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(2)
                    .background(Color.primary.opacity(colorScheme == .dark ? 0.08 : 0.055),
                                in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                }
                .padding(.horizontal, 2)

                if groupByApp {
                    groupedAppListView(limit: 5, highlight: processSort)
                } else {
                    processListView(
                        processes: Array((processSort == .cpu ? snap.topCPU : snap.topMemory).prefix(5)),
                        highlight: processSort
                    )
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)

            hairlineDivider

            // Minimal storage row (no nested card)
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 5) {
                    Text(model.freeBytes.bytes)
                        .font(.caption.weight(.semibold).monospacedDigit())
                        .foregroundStyle(model.isLowOnSpace ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                    Text("free")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    if model.totalBytes > 0 {
                        Text("· \(model.totalBytes.compactBytes)")
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.tertiary)
                    }
                    Spacer()
                    if model.reclaimable > 0 {
                        Button {
                            openPane(.cleanup)
                        } label: {
                            HStack(spacing: 3) {
                                Image(systemName: "sparkles")
                                    .font(.system(size: 9.5, weight: .semibold))
                                Text("Clean \(model.reclaimable.compactBytes)")
                                    .font(.caption2.weight(.semibold).monospacedDigit())
                            }
                            .foregroundStyle(Theme.sea)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2.5)
                            .background(Theme.sea.opacity(0.11), in: .capsule)
                        }
                        .buttonStyle(.plain)
                        .help("\(model.reclaimable.compactBytes) safe to clean — open Suggestions")
                    }
                }
                if model.hasIndex && !segments.isEmpty {
                    DepthBar(segments: segments, free: model.freeBytes, total: model.totalBytes, height: 6)
                } else {
                    SizeBar(
                        fraction: model.totalBytes > 0
                            ? Double(max(model.totalBytes - model.freeBytes, 0)) / Double(model.totalBytes)
                            : 0,
                        tint: model.isLowOnSpace ? Theme.hazard : Theme.sea
                    )
                    .frame(height: 6)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
    }

    // MARK: Quiet Status Strip / Elevated Culprit Alert

    @ViewBuilder
    private var statusAndCulpritSection: some View {
        if snap.culprits.isEmpty {
            let status = healthStatus
            HStack(spacing: 6) {
                Circle()
                    .fill(status.color)
                    .frame(width: 6.5, height: 6.5)
                Text(status.label)
                    .font(.caption.weight(.medium))
                if let detail = status.detail {
                    Text("· \(detail)")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 4)
                HStack(spacing: 8) {
                    if snap.uptime > 0 {
                        Label(RateText.uptime(snap.uptime), systemImage: "clock")
                            .help("Uptime")
                    }
                    if let battery = snap.battery {
                        Label("\(battery.percent)%",
                              systemImage: battery.isCharging ? "battery.100percent.bolt" : "battery.100percent")
                            .foregroundStyle(battery.percent <= 15 && !battery.isCharging ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
                            .help(battery.isCharging ? "Charging" : (battery.isPluggedIn ? "Power Adapter" : "On Battery"))
                    }
                }
                .font(.caption2.weight(.medium).monospacedDigit())
                .foregroundStyle(.secondary)
                .labelStyle(TightIconLabelStyle())
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8.5)
        } else {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Circle()
                        .fill(Theme.hazard)
                        .frame(width: 6.5, height: 6.5)
                    Text("Heavy load right now")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(Theme.hazard)
                    Spacer()
                    if let battery = snap.battery {
                        Label("\(battery.percent)%",
                              systemImage: battery.isCharging ? "battery.100percent.bolt" : "battery.100percent")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                            .labelStyle(TightIconLabelStyle())
                    }
                }
                ForEach(snap.culprits) { culprit in
                    CulpritRow(
                        culprit: culprit,
                        onQuit: { monitor.terminateGroup(culprit.group, force: false) },
                        onForceQuit: { monitor.terminateGroup(culprit.group, force: true) }
                    )
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .background(Theme.hazard.opacity(colorScheme == .dark ? 0.14 : 0.08))
        }
    }

    // MARK: CPU Detail Tab

    private var cpuDetailContent: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(snap.cpu.percent)%")
                            .font(.system(size: 28, weight: .semibold).monospacedDigit())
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
                Text("Top CPU Consumers")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 2)
                groupedAppListView(limit: 6, highlight: .cpu)
            }
            .padding(.horizontal, 12)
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
                            .font(.system(size: 28, weight: .semibold).monospacedDigit())
                            .foregroundStyle(mem.pressure == .critical ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                        if mem.total > 0 {
                            Text("\(RateText.memory(mem.used)) used of \(RateText.memory(mem.total))")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    Text(mem.pressure.title)
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(mem.pressure == .normal ? Theme.verdictSafe : memAccent)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background((mem.pressure == .normal ? Theme.verdictSafe : memAccent).opacity(0.12), in: .capsule)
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
                Text("Top Memory Consumers")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 2)
                groupedAppListView(limit: 6, highlight: .ram)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
        }
    }

    private func memRow(_ label: String, bytes: UInt64, swatch: Color) -> some View {
        HStack(spacing: 7) {
            Circle().fill(swatch).frame(width: 6.5, height: 6.5)
            Text(label).font(.caption).foregroundStyle(.secondary)
            Spacer()
            Text(RateText.memory(bytes)).font(.caption.weight(.medium).monospacedDigit())
        }
    }

    // MARK: Disk Detail Tab

    private var diskDetailContent: some View {
        VStack(alignment: .leading, spacing: 0) {
            MenuSummary(free: model.freeBytes, total: model.totalBytes, volume: Paths.volumeName,
                        segments: model.hasIndex ? segments : nil, reclaimable: model.reclaimable,
                        grewToday: model.growth.today.flatMap { $0 >= Growth.minimum ? $0 : nil },
                        isLow: model.isLowOnSpace) {
                MenuStatus(model: model)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)

            hairlineDivider

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Disk Activity")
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
                    Label("Review Suggestions", systemImage: "sparkles")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.ink)
                .disabled(!model.hasIndex)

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
                        Text("Thermals & Fans")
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
                                    .foregroundStyle(fan.isManual ? AnyShapeStyle(Theme.verdictCaution) : AnyShapeStyle(.tertiary))
                            }
                        }

                        HStack(spacing: 5) {
                            ForEach([FanPreset.auto, .balanced, .cool, .fullBlast]) { preset in
                                Button {
                                    monitor.applyFanPreset(preset)
                                } label: {
                                    Text(preset == .fullBlast ? "Max" : preset.rawValue)
                                        .font(.system(size: 10, weight: .medium))
                                        .frame(maxWidth: .infinity)
                                        .padding(.vertical, 3.5)
                                        .background(
                                            (preset == .auto && !snap.thermals.anyManualFan)
                                                ? Theme.sea.opacity(0.14)
                                                : Color.primary.opacity(0.055),
                                            in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                                        )
                                }
                                .buttonStyle(.plain)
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
                    AppGroupHoverRow(
                        group: group,
                        highlight: highlight,
                        barFraction: barFraction,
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
                    ProcessHoverRow(process: proc, highlight: highlight, barFraction: barFraction) {
                        monitor.terminateProcess(proc, force: false)
                    }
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
            footerIconButton(symbol: "waveform.path.ecg", label: "Monitor", help: "Open System Monitor") {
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
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .tracking(0.4)
                    Spacer(minLength: 2)
                    Text(detail)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Text(value)
                    .font(.system(size: 26, weight: .semibold).monospacedDigit())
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
            .background(Color.primary.opacity(hovered ? 0.035 : 0))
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
                    .foregroundStyle(.tertiary)
                HStack(spacing: 6) {
                    HStack(spacing: 2) {
                        Text(primaryPrefix).foregroundStyle(.secondary)
                        Text(primaryValue).foregroundStyle(.primary)
                    }
                    HStack(spacing: 2) {
                        Text(secondaryPrefix).foregroundStyle(.tertiary)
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
            .background(Color.primary.opacity(hovered ? 0.035 : 0))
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
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(active ? AnyShapeStyle(Theme.sea) : (hovered ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary)))
                .frame(width: 24, height: 24)
                .background(
                    Color.primary.opacity(active ? 0.10 : (hovered ? 0.06 : 0)),
                    in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                )
        }
        .buttonStyle(.plain)
        .help(help)
        .onHover { hovered = $0 }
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

/// Culprit alert row with instant Quit / Force Quit actions.
private struct CulpritRow: View {
    let culprit: SystemCulprit
    let onQuit: () -> Void
    let onForceQuit: () -> Void
    @State private var confirmingForce = false

    var body: some View {
        HStack(spacing: 7) {
            if let path = culprit.group.bundlePath {
                Image(nsImage: Icons.icon(for: path))
                    .resizable()
                    .frame(width: 17, height: 17)
            } else {
                Image(systemName: culprit.kind.symbol)
                    .font(.caption)
                    .foregroundStyle(Theme.hazard)
                    .frame(width: 17, height: 17)
            }
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 4) {
                    Text(culprit.group.name)
                        .font(.caption.weight(.semibold))
                        .lineLimit(1)
                    if culprit.group.processCount > 1 {
                        Text("×\(culprit.group.processCount)")
                            .font(.system(size: 9.5, weight: .medium).monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
                Text(culprit.summary)
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(Theme.hazard)
            }
            Spacer(minLength: 4)
            if culprit.group.canTerminate {
                if confirmingForce {
                    Button {
                        confirmingForce = false
                        onForceQuit()
                    } label: {
                        Text("Force Quit")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 3)
                            .background(Theme.destructive, in: .capsule)
                    }
                    .buttonStyle(.plain)
                    .help("Confirm Force Quit")
                } else {
                    Button(action: onQuit) {
                        Text("Quit")
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(.primary)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2.5)
                            .background(Color.primary.opacity(0.08), in: .capsule)
                    }
                    .buttonStyle(.plain)
                    .help("Quit \(culprit.group.name)")

                    Button { confirmingForce = true } label: {
                        Image(systemName: "xmark")
                            .font(.system(size: 9, weight: .bold))
                            .foregroundStyle(Theme.hazard)
                            .frame(width: 20, height: 20)
                            .background(Theme.hazard.opacity(0.14), in: Circle())
                    }
                    .buttonStyle(.plain)
                    .help("Force Quit \(culprit.group.name)")
                }
            }
        }
        .onHover { if !$0 { confirmingForce = false } }
    }
}

/// Grouped-app row showing proportional heat bar, combined CPU/RAM, and hover Quit.
private struct AppGroupHoverRow: View {
    let group: AppResourceGroup
    let highlight: MenuBarContent.ProcessSort
    let barFraction: Double
    let onQuit: () -> Void
    let onForceQuit: () -> Void
    @State private var hovered = false
    @State private var confirmingStop = false

    private var barTint: Color {
        if group.cpuPercent >= 75 { return Theme.hazard }
        return highlight == .cpu ? Theme.sea : Theme.depth[2]
    }

    var body: some View {
        ZStack(alignment: .leading) {
            GeometryReader { geo in
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(barTint.opacity(hovered ? 0.13 : 0.065))
                    .frame(width: max(geo.size.width * CGFloat(max(barFraction, 0)), 0))
            }
            .allowsHitTesting(false)

            HStack(spacing: 7) {
                if let path = group.bundlePath {
                    Image(nsImage: Icons.icon(for: path))
                        .resizable()
                        .frame(width: 16, height: 16)
                } else {
                    Image(systemName: "terminal")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(.secondary)
                        .frame(width: 16, height: 16)
                }
                Text(group.name)
                    .font(.caption.weight(.medium))
                    .lineLimit(1)
                    .truncationMode(.tail)
                if group.processCount > 1 {
                    Text("×\(group.processCount)")
                        .font(.system(size: 9.5, weight: .medium).monospacedDigit())
                        .foregroundStyle(.tertiary)
                }
                Spacer(minLength: 4)
                if hovered && group.canTerminate {
                    hoverActionButtons
                } else {
                    HStack(spacing: 8) {
                        Text(String(format: "%.1f%%", group.cpuPercent))
                            .font(.caption.monospacedDigit())
                            .fontWeight(highlight == .cpu ? .semibold : .regular)
                            .foregroundStyle(
                                group.cpuPercent >= 70
                                    ? AnyShapeStyle(Theme.hazard)
                                    : (highlight == .cpu ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                            )
                            .frame(width: 44, alignment: .trailing)
                        Text(RateText.memory(group.memoryBytes))
                            .font(.caption.monospacedDigit())
                            .fontWeight(highlight == .ram ? .semibold : .regular)
                            .foregroundStyle(highlight == .ram ? .primary : .secondary)
                            .frame(width: 52, alignment: .trailing)
                    }
                }
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 4.5)
        }
        .background(Color.primary.opacity(hovered ? 0.05 : 0), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
        .onHover { inside in
            hovered = inside
            if !inside { confirmingStop = false }
        }
    }

    @ViewBuilder
    private var hoverActionButtons: some View {
        if group.isGUIApp {
            HStack(spacing: 4) {
                if confirmingStop {
                    Button {
                        confirmingStop = false
                        onForceQuit()
                    } label: {
                        Text("Force Quit")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(Theme.destructive, in: .capsule)
                    }
                    .buttonStyle(.plain)
                } else {
                    Button(action: onQuit) {
                        Text("Quit")
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(.primary)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(Color.primary.opacity(0.09), in: .capsule)
                    }
                    .buttonStyle(.plain)
                    .help("Quit \(group.name)")

                    Button { confirmingStop = true } label: {
                        Image(systemName: "xmark")
                            .font(.system(size: 8.5, weight: .bold))
                            .foregroundStyle(.secondary)
                            .frame(width: 18, height: 18)
                            .background(Color.primary.opacity(0.08), in: Circle())
                    }
                    .buttonStyle(.plain)
                    .help("Force Quit \(group.name)")
                }
            }
        } else if confirmingStop {
            Button {
                confirmingStop = false
                onQuit()
            } label: {
                Text("Stop")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(Theme.destructive, in: .capsule)
            }
            .buttonStyle(.plain)
        } else {
            Button { confirmingStop = true } label: {
                Text("Stop")
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(.primary)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(Color.primary.opacity(0.09), in: .capsule)
            }
            .buttonStyle(.plain)
            .help("Stop \(group.name)")
        }
    }
}

/// One compact row inside the hover panel's raw PID list.
private struct ProcessHoverRow: View {
    let process: ProcessReading
    let highlight: MenuBarContent.ProcessSort
    let barFraction: Double
    let onQuit: () -> Void
    @State private var hovered = false
    @State private var confirmingStop = false

    private var isGUIApp: Bool { process.bundlePath != nil }

    var body: some View {
        ZStack(alignment: .leading) {
            GeometryReader { geo in
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill((highlight == .cpu ? Theme.sea : Theme.depth[2]).opacity(hovered ? 0.12 : 0.06))
                    .frame(width: max(geo.size.width * CGFloat(max(barFraction, 0)), 0))
            }
            .allowsHitTesting(false)

            HStack(spacing: 7) {
                if let bundlePath = process.bundlePath {
                    Image(nsImage: Icons.icon(for: bundlePath))
                        .resizable()
                        .frame(width: 16, height: 16)
                } else {
                    Image(systemName: "terminal")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(.secondary)
                        .frame(width: 16, height: 16)
                }
                Text(process.name)
                    .font(.caption.weight(.medium))
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 4)
                if hovered && process.canTerminate {
                    if isGUIApp {
                        Button(action: onQuit) {
                            Text("Quit")
                                .font(.caption2.weight(.medium))
                                .foregroundStyle(.primary)
                                .padding(.horizontal, 7)
                                .padding(.vertical, 2)
                                .background(Color.primary.opacity(0.09), in: .capsule)
                        }
                        .buttonStyle(.plain)
                    } else if confirmingStop {
                        Button {
                            confirmingStop = false
                            onQuit()
                        } label: {
                            Text("Stop")
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(.white)
                                .padding(.horizontal, 7)
                                .padding(.vertical, 2)
                                .background(Theme.destructive, in: .capsule)
                        }
                        .buttonStyle(.plain)
                    } else {
                        Button { confirmingStop = true } label: {
                            Text("Stop")
                                .font(.caption2.weight(.medium))
                                .foregroundStyle(.primary)
                                .padding(.horizontal, 7)
                                .padding(.vertical, 2)
                                .background(Color.primary.opacity(0.09), in: .capsule)
                        }
                        .buttonStyle(.plain)
                    }
                } else {
                    HStack(spacing: 8) {
                        Text(String(format: "%.1f%%", process.cpuPercent))
                            .font(.caption.monospacedDigit())
                            .fontWeight(highlight == .cpu ? .semibold : .regular)
                            .foregroundStyle(highlight == .cpu ? .primary : .secondary)
                            .frame(width: 44, alignment: .trailing)
                        Text(RateText.memory(process.memoryBytes))
                            .font(.caption.monospacedDigit())
                            .fontWeight(highlight == .ram ? .semibold : .regular)
                            .foregroundStyle(highlight == .ram ? .primary : .secondary)
                            .frame(width: 52, alignment: .trailing)
                    }
                }
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 4.5)
        }
        .background(Color.primary.opacity(hovered ? 0.05 : 0), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
        .onHover { inside in
            hovered = inside
            if !inside { confirmingStop = false }
        }
    }
}

private struct CompactFooterButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        Inner(configuration: configuration)
    }

    private struct Inner: View {
        let configuration: ButtonStyleConfiguration
        @State private var hovered = false

        var body: some View {
            configuration.label
                .foregroundStyle(hovered ? .primary : .secondary)
                .padding(.horizontal, 7)
                .padding(.vertical, 4.5)
                .background(Color.primary.opacity(configuration.isPressed ? 0.12 : hovered ? 0.065 : 0),
                            in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                .onHover { hovered = $0 }
        }
    }
}

/// The panel's figures as plain values, so it previews and snapshots
/// without the model.
struct MenuSummary<Status: View>: View {
    let free: Int64
    let total: Int64
    let volume: String
    /// Nil before the first scan: a plain used-space bar instead.
    let segments: [DepthBar.Segment]?
    let reclaimable: Int64
    let grewToday: Int64?
    let isLow: Bool
    @ViewBuilder var status: Status

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Sounding(bytes: free, font: Theme.hero(28),
                             style: isLow ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                    Text(isLow ? "available, running low" : "available")
                        .foregroundStyle(isLow ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
                }
                Text("of \(total.bytes) on \(volume)")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                    .lineLimit(1)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(free.bytes) available of \(total.bytes) on \(volume)")

            if let segments {
                DepthBar(segments: segments, free: free, total: total, height: 8)
            } else {
                SizeBar(fraction: total > 0 ? Double(max(total - free, 0)) / Double(total) : 0,
                        tint: isLow ? Theme.hazard : Theme.sea)
                    .frame(height: 8)
            }

            VStack(alignment: .leading, spacing: 3) {
                if reclaimable > 0 {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Sounding(bytes: reclaimable, font: Theme.soundingSmall)
                        Text("can be cleaned safely")
                    }
                    .accessibilityElement(children: .combine)
                }
                if let grewToday {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Text("Folders grew")
                        Sounding(bytes: grewToday, font: Theme.soundingSmall)
                        Text("today")
                    }
                    .accessibilityElement(children: .combine)
                }
                status
                    .foregroundStyle(.secondary)
            }
            .font(.callout)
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
