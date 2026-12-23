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
                ZStack(alignment: .topTrailing) {
                    Image(systemName: hasCulprit ? "bolt.circle.fill" : "internaldrive")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle((hasCulprit || model.isLowOnSpace) ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                }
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
        bytes.compactBytes.replacingOccurrences(of: " GB", with: "G").replacingOccurrences(of: " TB", with: "T").replacingOccurrences(of: " MB", with: "M")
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

/// Icon-first tabs inside the topbar hover panel.
enum MenuBarTab: String, CaseIterable, Identifiable {
    case all, cpu, ram, disk, net

    var id: Self { self }

    var symbol: String {
        switch self {
        case .all: "gauge.with.dots.needle.67percent"
        case .cpu: "cpu"
        case .ram: "memorychip"
        case .disk: "internaldrive"
        case .net: "network"
        }
    }

    var title: String {
        switch self {
        case .all: "Overview"
        case .cpu: "CPU"
        case .ram: "Memory"
        case .disk: "Storage"
        case .net: "Network & Power"
        }
    }
}

/// Minimal, icon-led topbar hover/click panel: spots which app is slowing your
/// Mac down immediately, with compact gauges, grouped apps, and one-click Quit.
struct MenuBarContent: View {
    let model: AppModel
    var monitor: SystemMonitor = SystemMonitor.shared
    var panelState: MenuBarPanelState = MenuBarPanelState()
    var onTogglePin: () -> Void = {}
    var onDismiss: () -> Void = {}
    var onResize: () -> Void = {}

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
    private var reviewIsPrimary: Bool { model.hasIndex && model.reclaimable > 0 }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            headerBar
                .padding(.horizontal, 12)
                .padding(.top, 11)
                .padding(.bottom, 8)

            iconTabStrip
                .padding(.horizontal, 12)
                .padding(.bottom, 9)

            Divider().padding(.horizontal, 12)

            ScrollView(.vertical, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 10) {
                    switch tab {
                    case .all: allOverviewContent
                    case .cpu: cpuDetailContent
                    case .ram: ramDetailContent
                    case .disk: diskDetailContent
                    case .net: netAndPowerContent
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
            }
            .frame(maxHeight: 430)

            Divider().padding(.horizontal, 12)

            footerActions
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
        }
        .frame(width: 344)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(Theme.contour.opacity(1.4), lineWidth: 0.75)
        )
        .onChange(of: model.depthKey, initial: true) { segments = model.depthSegments }
        .onChange(of: tab) { onResize() }
    }

    // MARK: Minimal Icon Header

    private var headerBar: some View {
        HStack(spacing: 8) {
            // Compact glyph telemetry badges (uptime, battery, thermal)
            HStack(spacing: 8) {
                if snap.uptime > 0 {
                    Label(RateText.uptime(snap.uptime), systemImage: "clock")
                        .font(.caption.weight(.medium).monospacedDigit())
                        .foregroundStyle(.secondary)
                        .help("Uptime")
                }
                if let battery = snap.battery {
                    Label("\(battery.percent)%",
                          systemImage: battery.isCharging ? "battery.100percent.bolt" : "battery.100percent")
                        .font(.caption.weight(.medium).monospacedDigit())
                        .foregroundStyle(battery.percent <= 15 && !battery.isCharging ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
                        .help(battery.isCharging ? "Charging" : (battery.isPluggedIn ? "Power Adapter" : "On Battery"))
                }
                if snap.thermalState != .nominal {
                    Image(systemName: snap.thermalState.rawValue >= 2 ? "thermometer.high" : "thermometer.medium")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(snap.thermalState.rawValue >= 2 ? Theme.hazard : Theme.verdictCaution)
                        .help("Thermal: \(snap.thermalState.title)")
                }
            }
            .labelStyle(TightIconLabelStyle())

            Spacer()

            HStack(spacing: 4) {
                headerIconButton(
                    symbol: panelState.isPinned ? "pin.fill" : "pin",
                    active: panelState.isPinned,
                    help: panelState.isPinned ? "Unpin panel" : "Pin panel open",
                    action: onTogglePin
                )
                headerIconButton(
                    symbol: "arrow.up.left.and.arrow.down.right",
                    active: false,
                    help: "Open full System Monitor",
                    action: { openPane(.monitor) }
                )
            }
        }
    }

    private func headerIconButton(symbol: String, active: Bool, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(active ? AnyShapeStyle(Theme.sea) : AnyShapeStyle(.secondary))
                .frame(width: 24, height: 24)
                .background(Color.primary.opacity(active ? 0.11 : 0.05), in: Circle())
        }
        .buttonStyle(.plain)
        .help(help)
    }

    private var iconTabStrip: some View {
        HStack(spacing: 4) {
            ForEach(MenuBarTab.allCases) { item in
                let selected = tab == item
                Button {
                    Motion.with(Motion.feedback) { tab = item }
                } label: {
                    Image(systemName: item.symbol)
                        .font(.system(size: 12.5, weight: selected ? .semibold : .medium))
                        .foregroundStyle(selected ? AnyShapeStyle(Theme.onInk) : AnyShapeStyle(.secondary))
                        .frame(maxWidth: .infinity)
                        .frame(height: 26)
                        .background(selected ? Theme.ink : Color.primary.opacity(0.05),
                                    in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                }
                .buttonStyle(.plain)
                .help(item.title)
                .accessibilityLabel(item.title)
            }
        }
    }

    // MARK: Overview Tab (Culprit Finder + Minimal Gauges)

    private var allOverviewContent: some View {
        VStack(alignment: .leading, spacing: 9) {
            culpritBanner

            // CPU + RAM minimal ring-gauge cards
            HStack(spacing: 8) {
                Button { tab = .cpu } label: {
                    minimalVitalTile(
                        symbol: "cpu",
                        value: "\(snap.cpu.percent)%",
                        fraction: snap.cpu.total,
                        sub: "\(Int((snap.cpu.user * 100).rounded()))u · \(Int((snap.cpu.system * 100).rounded()))s",
                        alert: snap.cpu.total >= 0.85,
                        history: monitor.cpuHistory,
                        tint: snap.cpu.total >= 0.85 ? Theme.hazard : Theme.sea
                    )
                }
                .buttonStyle(.plain)

                Button { tab = .ram } label: {
                    minimalVitalTile(
                        symbol: "memorychip",
                        value: "\(snap.memory.percent)%",
                        fraction: snap.memory.usedFraction,
                        sub: snap.memory.total > 0
                            ? "\(Int64(snap.memory.used).compactBytes)/\(Int64(snap.memory.total).compactBytes)"
                            : "—",
                        alert: snap.memory.pressure != .normal,
                        history: monitor.memoryHistory,
                        tint: snap.memory.pressure != .normal ? Theme.hazard : Theme.depth[2]
                    )
                }
                .buttonStyle(.plain)
            }

            // Ultra-compact I/O glyph bar (Network + Disk R/W)
            HStack(spacing: 6) {
                Button { tab = .net } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "network")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(Theme.sea)
                        Text("↓\(RateText.compactRate(snap.network.downloadBytesPerSec))")
                            .font(.caption.weight(.medium).monospacedDigit())
                        Text("↑\(RateText.compactRate(snap.network.uploadBytesPerSec))")
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
                    .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
                .help("Network throughput")

                Button { tab = .disk } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "internaldrive")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(Theme.depth[2])
                        Text("R \(RateText.compactRate(snap.diskIO.readBytesPerSec))")
                            .font(.caption.weight(.medium).monospacedDigit())
                        Text("W \(RateText.compactRate(snap.diskIO.writeBytesPerSec))")
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
                    .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
                .help("Disk I/O throughput")
            }

            // Apps / Processes list with icon-only toggles
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Image(systemName: groupByApp ? "square.stack.3d.up.fill" : "terminal")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Text(groupByApp ? "Apps" : "Processes")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Spacer()

                    // Group toggle (Apps vs Raw PIDs)
                    HStack(spacing: 2) {
                        miniToggleIcon(symbol: "square.stack.3d.up", active: groupByApp, help: "Group by app") {
                            groupByApp = true
                        }
                        miniToggleIcon(symbol: "terminal", active: !groupByApp, help: "Individual processes") {
                            groupByApp = false
                        }
                    }
                    .padding(2)
                    .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 6, style: .continuous))

                    // Sort toggle (CPU vs RAM)
                    HStack(spacing: 2) {
                        miniToggleIcon(symbol: "cpu", active: processSort == .cpu, help: "Sort by CPU") {
                            processSort = .cpu
                        }
                        miniToggleIcon(symbol: "memorychip", active: processSort == .ram, help: "Sort by Memory") {
                            processSort = .ram
                        }
                    }
                    .padding(2)
                    .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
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
            .padding(9)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            // Minimal storage strip
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Image(systemName: "internaldrive.fill")
                        .font(.caption)
                        .foregroundStyle(model.isLowOnSpace ? Theme.hazard : Theme.sea)
                    Text(model.freeBytes.bytes)
                        .font(.caption.weight(.semibold).monospacedDigit())
                        .foregroundStyle(model.isLowOnSpace ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                    Text("free")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer()
                    if model.reclaimable > 0 {
                        Button {
                            openPane(.cleanup)
                        } label: {
                            Label(model.reclaimable.compactBytes, systemImage: "sparkles")
                                .font(.caption2.weight(.semibold).monospacedDigit())
                                .foregroundStyle(Theme.sea)
                                .padding(.horizontal, 7)
                                .padding(.vertical, 2.5)
                                .background(Theme.sea.opacity(0.12), in: .capsule)
                        }
                        .buttonStyle(.plain)
                        .help("\(model.reclaimable.compactBytes) safe to clean — open Suggestions")
                    }
                }
                if model.hasIndex && !segments.isEmpty {
                    DepthBar(segments: segments, free: model.freeBytes, total: model.totalBytes, height: 8)
                } else {
                    SizeBar(fraction: model.totalBytes > 0 ? Double(max(model.totalBytes - model.freeBytes, 0)) / Double(model.totalBytes) : 0,
                            tint: model.isLowOnSpace ? Theme.hazard : Theme.sea)
                        .frame(height: 8)
                }
            }
            .padding(9)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
    }

    // MARK: Culprit Spotlight Banner ("What's slowing your Mac down")

    @ViewBuilder
    private var culpritBanner: some View {
        if snap.culprits.isEmpty {
            HStack(spacing: 7) {
                Image(systemName: "checkmark.circle.fill")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(Theme.verdictSafe)
                Text("Running smoothly")
                    .font(.caption.weight(.medium))
                Spacer()
                if let load1 = snap.cpu.loadAverage.first {
                    Text(String(format: "Load %.2f", load1))
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(Theme.verdictSafe.opacity(0.10), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
        } else {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(Theme.hazard)
                    Text("Heavy load right now")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(Theme.hazard)
                    Spacer()
                    if snap.memory.pressure != .normal {
                        Text(snap.memory.pressure.title)
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(Theme.hazard)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 1.5)
                            .background(Theme.hazard.opacity(0.16), in: .capsule)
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
            .padding(9)
            .background(Theme.hazard.opacity(0.10), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(Theme.hazard.opacity(0.28), lineWidth: 0.75)
            )
        }
    }

    // MARK: CPU Tab

    private var cpuDetailContent: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                MiniRingGauge(fraction: snap.cpu.total, tint: snap.cpu.total >= 0.85 ? Theme.hazard : Theme.sea, size: 36, lineWidth: 4)
                VStack(alignment: .leading, spacing: 1) {
                    Text("\(snap.cpu.percent)%")
                        .font(Theme.hero(24))
                        .foregroundStyle(snap.cpu.total >= 0.85 ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                    Text("Usr \(Int((snap.cpu.user * 100).rounded()))% · Sys \(Int((snap.cpu.system * 100).rounded()))% · Idle \(Int((snap.cpu.idle * 100).rounded()))%")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Spacer()
                if let load1 = snap.cpu.loadAverage.first {
                    VStack(alignment: .trailing, spacing: 1) {
                        Text(String(format: "%.2f", load1))
                            .font(.callout.weight(.semibold).monospacedDigit())
                        Text("load")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }
            }

            SparklineChart(values: monitor.cpuHistory, maxValue: 1.0,
                           tint: snap.cpu.total >= 0.85 ? Theme.hazard : Theme.sea, lineWidth: 1.8)
                .frame(height: 44)
                .padding(8)
                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            if !snap.cpu.perCore.isEmpty {
                VStack(alignment: .leading, spacing: 5) {
                    HStack {
                        Image(systemName: "square.grid.3x2").font(.caption2).foregroundStyle(.secondary)
                        Text(coreSubtitle).font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                    }
                    HStack(alignment: .bottom, spacing: 3) {
                        ForEach(Array(snap.cpu.perCore.enumerated()), id: \.offset) { idx, load in
                            GeometryReader { geo in
                                VStack(spacing: 0) {
                                    Spacer(minLength: 0)
                                    RoundedRectangle(cornerRadius: 2, style: .continuous)
                                        .fill(load >= 0.85 ? Theme.hazard : (load >= 0.5 ? Theme.sea : Theme.depth[2]))
                                        .frame(height: max(geo.size.height * CGFloat(load), 2))
                                }
                            }
                            .frame(height: 30)
                            .help("Core \(idx + 1): \(Int((load * 100).rounded()))%")
                        }
                    }
                }
                .padding(9)
                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }

            VStack(alignment: .leading, spacing: 6) {
                groupedAppListView(limit: 6, highlight: .cpu)
            }
            .padding(9)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
    }

    private var coreSubtitle: String {
        if snap.cpu.performanceCores > 0 && snap.cpu.efficiencyCores > 0 {
            return "\(snap.cpu.coreCount) cores (\(snap.cpu.performanceCores)P+\(snap.cpu.efficiencyCores)E)"
        }
        return "\(snap.cpu.coreCount) cores"
    }

    // MARK: RAM Tab

    private var ramDetailContent: some View {
        let mem = snap.memory
        return VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                MiniRingGauge(fraction: mem.usedFraction, tint: mem.pressure != .normal ? Theme.hazard : Theme.depth[2], size: 36, lineWidth: 4)
                VStack(alignment: .leading, spacing: 1) {
                    Text("\(mem.percent)%")
                        .font(Theme.hero(24))
                        .foregroundStyle(mem.pressure != .normal ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                    if mem.total > 0 {
                        Text("\(Int64(mem.used).bytes) / \(Int64(mem.total).bytes)")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer()
                Text(mem.pressure.title)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(mem.pressure == .normal ? Theme.verdictSafe : Theme.hazard)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2.5)
                    .background((mem.pressure == .normal ? Theme.verdictSafe : Theme.hazard).opacity(0.14), in: .capsule)
            }

            MemoryCompositionBar(memory: mem, height: 10)

            VStack(spacing: 4) {
                memRow("App", bytes: mem.app, swatch: Theme.depth[4])
                memRow("Wired", bytes: mem.wired, swatch: Theme.depth[3])
                memRow("Compressed", bytes: mem.compressed, swatch: Theme.depth[2])
                memRow("Cached", bytes: mem.cached, swatch: Theme.depth[0])
                Divider()
                HStack {
                    Text("Swap").font(.caption).foregroundStyle(.secondary)
                    Spacer()
                    Text(mem.swapTotal > 0 ? "\(Int64(mem.swapUsed).bytes) / \(Int64(mem.swapTotal).bytes)" : Int64(mem.swapUsed).bytes)
                        .font(.caption.weight(.medium).monospacedDigit())
                        .foregroundStyle(mem.swapUsed > 2_000_000_000 ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                }
            }
            .padding(9)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            VStack(alignment: .leading, spacing: 6) {
                groupedAppListView(limit: 6, highlight: .ram)
            }
            .padding(9)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
    }

    private func memRow(_ label: String, bytes: UInt64, swatch: Color) -> some View {
        HStack(spacing: 6) {
            Circle().fill(swatch).frame(width: 7, height: 7)
            Text(label).font(.caption).foregroundStyle(.secondary)
            Spacer()
            Text(Int64(bytes).bytes).font(.caption.weight(.medium).monospacedDigit())
        }
    }

    // MARK: Disk Tab

    private var diskDetailContent: some View {
        VStack(alignment: .leading, spacing: 10) {
            MenuSummary(free: model.freeBytes, total: model.totalBytes, volume: Paths.volumeName,
                        segments: model.hasIndex ? segments : nil, reclaimable: model.reclaimable,
                        grewToday: model.growth.today.flatMap { $0 >= Growth.minimum ? $0 : nil },
                        isLow: model.isLowOnSpace) {
                MenuStatus(model: model)
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Image(systemName: "waveform.path.ecg").font(.caption2).foregroundStyle(.secondary)
                    Text("R \(RateText.bytesPerSecond(snap.diskIO.readBytesPerSec)) · W \(RateText.bytesPerSecond(snap.diskIO.writeBytesPerSec))")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                DualSparklineChart(primary: monitor.diskReadHistory, secondary: monitor.diskWriteHistory)
                    .frame(height: 36)
            }
            .padding(9)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            HStack(spacing: 8) {
                Button {
                    openPane(.cleanup)
                } label: {
                    Label("Suggestions", systemImage: "sparkles").frame(maxWidth: .infinity)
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
        }
    }

    // MARK: Net & Power Tab

    private var netAndPowerContent: some View {
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Label(snap.network.interfaceName ?? "Network", systemImage: "network")
                        .font(.caption.weight(.semibold))
                    Spacer()
                    if let ip = snap.network.ipAddress {
                        Text(ip)
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    }
                }
                HStack(spacing: 14) {
                    Label(RateText.bytesPerSecond(snap.network.downloadBytesPerSec), systemImage: "arrow.down")
                        .font(.callout.weight(.semibold).monospacedDigit())
                    Label(RateText.bytesPerSecond(snap.network.uploadBytesPerSec), systemImage: "arrow.up")
                        .font(.callout.weight(.semibold).monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                .labelStyle(TightIconLabelStyle())
                DualSparklineChart(primary: monitor.netInHistory, secondary: monitor.netOutHistory)
                    .frame(height: 44)
            }
            .padding(9)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            if let battery = snap.battery {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Label("\(battery.percent)%", systemImage: battery.isCharging ? "battery.100percent.bolt" : "battery.100percent")
                            .font(.callout.weight(.semibold).monospacedDigit())
                            .foregroundStyle(battery.percent <= 15 && !battery.isCharging ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                        Spacer()
                        if let mins = battery.timeRemainingMinutes {
                            let h = mins / 60
                            let m = mins % 60
                            Text(h > 0 ? "\(h)h \(m)m" : "\(m)m")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                    SizeBar(fraction: Double(battery.percent) / 100.0,
                            tint: battery.percent <= 15 && !battery.isCharging ? Theme.hazard : Theme.verdictSafe)
                        .frame(height: 6)
                }
                .padding(9)
                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }

            HStack(spacing: 8) {
                statChip(symbol: "thermometer.medium", value: snap.thermalState.title)
                statChip(symbol: "clock", value: RateText.uptime(snap.uptime))
            }
        }
    }

    // MARK: Compact Shared Pieces

    private func minimalVitalTile(
        symbol: String,
        value: String,
        fraction: Double,
        sub: String,
        alert: Bool,
        history: [Double],
        tint: Color
    ) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                ZStack {
                    MiniRingGauge(fraction: fraction, tint: tint, size: 28, lineWidth: 3)
                    Image(systemName: symbol)
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(alert ? Theme.hazard : .secondary)
                }
                VStack(alignment: .leading, spacing: 0) {
                    Text(value)
                        .font(.title3.weight(.semibold).monospacedDigit())
                        .foregroundStyle(alert ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                    Text(sub)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            SparklineChart(values: history, maxValue: 1.0, tint: tint, lineWidth: 1.4)
                .frame(height: 20)
        }
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }

    private func miniToggleIcon(symbol: String, active: Bool, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(active ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
                .frame(width: 22, height: 18)
                .background(active ? Color.primary.opacity(0.12) : .clear,
                            in: RoundedRectangle(cornerRadius: 4, style: .continuous))
        }
        .buttonStyle(.plain)
        .help(help)
    }

    private func statChip(symbol: String, value: String) -> some View {
        HStack(spacing: 6) {
            Image(systemName: symbol).font(.caption).foregroundStyle(.secondary)
            Text(value).font(.caption.weight(.semibold).monospacedDigit())
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 7)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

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
        if sorted.isEmpty {
            Text("Sampling…")
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.vertical, 4)
        } else {
            VStack(spacing: 3) {
                ForEach(Array(sorted.prefix(limit))) { group in
                    AppGroupHoverRow(
                        group: group,
                        highlight: highlight,
                        onQuit: { monitor.terminateGroup(group, force: false) },
                        onForceQuit: { monitor.terminateGroup(group, force: true) }
                    )
                }
            }
        }
    }

    @ViewBuilder
    private func processListView(processes: [ProcessReading], highlight: ProcessSort) -> some View {
        if processes.isEmpty {
            Text("Sampling…")
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.vertical, 4)
        } else {
            VStack(spacing: 3) {
                ForEach(processes) { proc in
                    ProcessHoverRow(process: proc, highlight: highlight) {
                        monitor.terminateProcess(proc, force: false)
                    }
                }
            }
        }
    }

    // MARK: Minimal Icon Footer

    private var footerActions: some View {
        HStack(spacing: 4) {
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
                    Image(systemName: "arrow.down.circle").font(.caption)
                }
                .buttonStyle(CompactFooterButtonStyle())
                .disabled(!updater.canCheckForUpdates)
                .help("Check for Updates…")
            }
            Button {
                onDismiss()
                MainWindow.openSettings()
            } label: {
                Image(systemName: "gearshape").font(.caption)
            }
            .buttonStyle(CompactFooterButtonStyle())
            .help("Settings…")
            Button {
                NSApp.terminate(nil)
            } label: {
                Image(systemName: "power").font(.caption)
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

private struct TightIconLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 4) {
            configuration.icon
            configuration.title
        }
    }
}

/// Culprit alert row with instant Quit / Force Quit icon actions.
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
                        Text("\(culprit.group.processCount)")
                            .font(.system(size: 9, weight: .semibold).monospacedDigit())
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 4)
                            .padding(.vertical, 0.5)
                            .background(Color.primary.opacity(0.08), in: .capsule)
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
                        Image(systemName: "xmark.octagon.fill")
                            .font(.caption)
                            .foregroundStyle(.white)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 3)
                            .background(Theme.destructive, in: .capsule)
                    }
                    .buttonStyle(.plain)
                    .help("Confirm Force Quit")
                } else {
                    Button(action: onQuit) {
                        Image(systemName: "stop.circle.fill")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .help("Quit \(culprit.group.name)")

                    Button { confirmingForce = true } label: {
                        Image(systemName: "xmark.circle")
                            .font(.callout)
                            .foregroundStyle(Theme.hazard)
                    }
                    .buttonStyle(.plain)
                    .help("Force Quit \(culprit.group.name)")
                }
            }
        }
        .onHover { if !$0 { confirmingForce = false } }
    }
}

/// Grouped-app row showing combined CPU/RAM across all helper processes.
private struct AppGroupHoverRow: View {
    let group: AppResourceGroup
    let highlight: MenuBarContent.ProcessSort
    let onQuit: () -> Void
    let onForceQuit: () -> Void
    @State private var hovered = false
    @State private var confirmingStop = false

    var body: some View {
        HStack(spacing: 7) {
            if let path = group.bundlePath {
                Image(nsImage: Icons.icon(for: path))
                    .resizable()
                    .frame(width: 15, height: 15)
            } else {
                Image(systemName: "terminal.fill")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .frame(width: 15, height: 15)
            }
            Text(group.name)
                .font(.caption)
                .lineLimit(1)
                .truncationMode(.tail)
            if group.processCount > 1 {
                Text("\(group.processCount)")
                    .font(.system(size: 9, weight: .medium).monospacedDigit())
                    .foregroundStyle(.tertiary)
            }
            Spacer(minLength: 4)
            if hovered && group.canTerminate {
                if group.isGUIApp {
                    HStack(spacing: 4) {
                        Button(action: onQuit) {
                            Image(systemName: "stop.circle")
                                .font(.caption)
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.mini)
                        .help("Quit \(group.name)")

                        if confirmingStop {
                            Button {
                                confirmingStop = false
                                onForceQuit()
                            } label: {
                                Image(systemName: "xmark.octagon.fill")
                                    .font(.caption)
                            }
                            .buttonStyle(.borderedProminent)
                            .tint(Theme.destructive)
                            .controlSize(.mini)
                            .help("Confirm Force Quit")
                        } else {
                            Button { confirmingStop = true } label: {
                                Image(systemName: "xmark")
                                    .font(.system(size: 9, weight: .bold))
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.mini)
                            .help("Force Quit \(group.name)")
                        }
                    }
                } else if confirmingStop {
                    Button {
                        confirmingStop = false
                        onQuit()
                    } label: {
                        Image(systemName: "stop.fill").font(.caption2)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(Theme.destructive)
                    .controlSize(.mini)
                    .help("Confirm Stop \(group.name)")
                } else {
                    Button { confirmingStop = true } label: {
                        Image(systemName: "stop.circle").font(.caption)
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.mini)
                    .help("Stop \(group.name)")
                }
            } else {
                HStack(spacing: 8) {
                    Text(String(format: "%.1f%%", group.cpuPercent))
                        .font(.caption.monospacedDigit())
                        .fontWeight(highlight == .cpu ? .semibold : .regular)
                        .foregroundStyle(group.cpuPercent >= 70 ? AnyShapeStyle(Theme.hazard) : (highlight == .cpu ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary)))
                        .frame(width: 46, alignment: .trailing)
                    Text(Int64(group.memoryBytes).compactBytes)
                        .font(.caption.monospacedDigit())
                        .fontWeight(highlight == .ram ? .semibold : .regular)
                        .foregroundStyle(highlight == .ram ? .primary : .secondary)
                        .frame(width: 50, alignment: .trailing)
                }
            }
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 2.5)
        .background(Color.primary.opacity(hovered ? 0.06 : 0), in: RoundedRectangle(cornerRadius: 5, style: .continuous))
        .onHover { inside in
            hovered = inside
            if !inside { confirmingStop = false }
        }
    }
}

/// One compact row inside the hover panel's raw PID list.
private struct ProcessHoverRow: View {
    let process: ProcessReading
    let highlight: MenuBarContent.ProcessSort
    let onQuit: () -> Void
    @State private var hovered = false
    @State private var confirmingStop = false

    private var isGUIApp: Bool { process.bundlePath != nil }

    var body: some View {
        HStack(spacing: 7) {
            if let bundlePath = process.bundlePath {
                Image(nsImage: Icons.icon(for: bundlePath))
                    .resizable()
                    .frame(width: 15, height: 15)
            } else {
                Image(systemName: "terminal")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .frame(width: 15, height: 15)
            }
            Text(process.name)
                .font(.caption)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 4)
            if hovered && process.canTerminate {
                if isGUIApp {
                    Button(action: onQuit) {
                        Image(systemName: "stop.circle").font(.caption)
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.mini)
                    .help("Quit \(process.name)")
                } else if confirmingStop {
                    Button {
                        confirmingStop = false
                        onQuit()
                    } label: {
                        Image(systemName: "stop.fill").font(.caption2)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(Theme.destructive)
                    .controlSize(.mini)
                    .help("Confirm Stop \(process.name)")
                } else {
                    Button { confirmingStop = true } label: {
                        Image(systemName: "stop.circle").font(.caption)
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.mini)
                    .help("Stop \(process.name)")
                }
            } else {
                HStack(spacing: 8) {
                    Text(String(format: "%.1f%%", process.cpuPercent))
                        .font(.caption.monospacedDigit())
                        .fontWeight(highlight == .cpu ? .semibold : .regular)
                        .foregroundStyle(highlight == .cpu ? .primary : .secondary)
                        .frame(width: 44, alignment: .trailing)
                    Text(Int64(process.memoryBytes).compactBytes)
                        .font(.caption.monospacedDigit())
                        .fontWeight(highlight == .ram ? .semibold : .regular)
                        .foregroundStyle(highlight == .ram ? .primary : .secondary)
                        .frame(width: 50, alignment: .trailing)
                }
            }
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 2.5)
        .background(Color.primary.opacity(hovered ? 0.06 : 0), in: RoundedRectangle(cornerRadius: 5, style: .continuous))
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
                .foregroundStyle(.primary)
                .padding(.horizontal, 7)
                .padding(.vertical, 5)
                .background(Color.primary.opacity(configuration.isPressed ? 0.14 : hovered ? 0.08 : 0),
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
                    Sounding(bytes: free, font: Theme.hero(30),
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
                DepthBar(segments: segments, free: free, total: total, height: 10)
            } else {
                SizeBar(fraction: total > 0 ? Double(max(total - free, 0)) / Double(total) : 0,
                        tint: isLow ? Theme.hazard : Theme.sea)
                    .frame(height: 10)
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
