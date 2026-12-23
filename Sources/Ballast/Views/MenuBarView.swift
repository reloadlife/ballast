import AppKit
import BallastCore
import SwiftUI

/// Compact live strip rendered directly inside the macOS top menu bar:
/// icon plus any enabled metrics (CPU %, RAM %, Storage free, Network ↓/↑).
struct MenuBarStatusStrip: View {
    let model: AppModel
    let monitor: SystemMonitor

    private var prefs: Preferences { model.preferences }
    private var snap: SystemSnapshot { monitor.snapshot }

    private var cpuHigh: Bool { snap.cpu.total >= 0.85 }
    private var memHigh: Bool { snap.memory.pressure != .normal || snap.memory.usedFraction >= 0.88 }

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "internaldrive")
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(model.isLowOnSpace ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))

            if prefs.menuBarShowsCPU {
                metricPill("CPU", "\(snap.cpu.percent)%", alert: cpuHigh)
            }
            if prefs.menuBarShowsMemory && snap.memory.total > 0 {
                metricPill("RAM", "\(snap.memory.percent)%", alert: memHigh)
            }
            if prefs.menuBarShowsFreeSpace && model.totalBytes > 0 {
                Text(model.freeBytes.compactBytes)
                    .font(.system(size: 11, weight: .medium).monospacedDigit())
                    .foregroundStyle(model.isLowOnSpace ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
            }
            if prefs.menuBarShowsNetwork {
                Text("↓\(RateText.compactRate(snap.network.downloadBytesPerSec)) ↑\(RateText.compactRate(snap.network.uploadBytesPerSec))")
                    .font(.system(size: 10.5, weight: .medium).monospacedDigit())
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 6)
        .frame(height: 22)
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Ballast System Monitor: CPU \(snap.cpu.percent)%, RAM \(snap.memory.percent)%, \(model.freeBytes.compactBytes) free")
    }

    private func metricPill(_ label: String, _ value: String, alert: Bool) -> some View {
        HStack(spacing: 2.5) {
            Text(label)
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(alert ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
            Text(value)
                .font(.system(size: 11, weight: .semibold).monospacedDigit())
                .foregroundStyle(alert ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
        }
    }
}

/// Legacy MenuBarLabel kept for any existing tests/previews referencing it.
struct MenuBarLabel: View {
    let model: AppModel

    var body: some View {
        MenuBarStatusStrip(model: model, monitor: SystemMonitor.shared)
    }
}

/// Tabs inside the topbar hover panel.
enum MenuBarTab: String, CaseIterable, Identifiable {
    case all = "All"
    case cpu = "CPU"
    case ram = "RAM"
    case disk = "Disk"
    case net = "Net"

    var id: Self { self }
}

/// Topbar hover/click floating panel: monitors CPU, RAM, Top Processes,
/// Network, Disk I/O, Battery/Thermals, and Storage in one unified view.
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
                .padding(.horizontal, 14)
                .padding(.top, 12)
                .padding(.bottom, 8)

            tabStrip
                .padding(.horizontal, 14)
                .padding(.bottom, 10)

            Divider().padding(.horizontal, 14)

            ScrollView(.vertical, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 12) {
                    switch tab {
                    case .all: allOverviewContent
                    case .cpu: cpuDetailContent
                    case .ram: ramDetailContent
                    case .disk: diskDetailContent
                    case .net: netAndPowerContent
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
            }
            .frame(maxHeight: 430)

            Divider().padding(.horizontal, 14)

            footerActions
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
        }
        .frame(width: 360)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(Theme.contour.opacity(1.4), lineWidth: 0.75)
        )
        .onChange(of: model.depthKey, initial: true) { segments = model.depthSegments }
        .onChange(of: tab) { onResize() }
    }

    // MARK: Header

    private var headerBar: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 6) {
                    Text("Ballast")
                        .font(.headline)
                    if snap.thermalState != .nominal {
                        Text(snap.thermalState.title)
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(snap.thermalState.rawValue >= 2 ? Theme.hazard : Theme.verdictCaution)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 1.5)
                            .background((snap.thermalState.rawValue >= 2 ? Theme.hazard : Theme.verdictCaution).opacity(0.14), in: .capsule)
                    }
                }
                Text(subtitleLine)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                    .lineLimit(1)
            }
            Spacer()
            Button {
                onTogglePin()
            } label: {
                Image(systemName: panelState.isPinned ? "pin.fill" : "pin")
                    .font(.caption)
                    .foregroundStyle(panelState.isPinned ? AnyShapeStyle(Theme.sea) : AnyShapeStyle(.secondary))
                    .frame(width: 24, height: 24)
                    .background(Color.primary.opacity(panelState.isPinned ? 0.1 : 0.04), in: Circle())
            }
            .buttonStyle(.plain)
            .help(panelState.isPinned ? "Unpin panel" : "Pin panel open")

            Button {
                openPane(.monitor)
            } label: {
                Image(systemName: "arrow.up.left.and.arrow.down.right")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .frame(width: 24, height: 24)
                    .background(Color.primary.opacity(0.04), in: Circle())
            }
            .buttonStyle(.plain)
            .help("Open full System Monitor in Ballast")
        }
    }

    private var subtitleLine: String {
        var parts: [String] = []
        if snap.uptime > 0 { parts.append("Up \(RateText.uptime(snap.uptime))") }
        if let battery = snap.battery {
            let icon = battery.isCharging ? "⚡" : ""
            parts.append("\(icon)\(battery.percent)%")
        }
        if let iface = snap.network.interfaceName, let ip = snap.network.ipAddress {
            parts.append("\(iface) \(ip)")
        }
        return parts.isEmpty ? Paths.volumeName : parts.joined(separator: " · ")
    }

    private var tabStrip: some View {
        HStack(spacing: 4) {
            ForEach(MenuBarTab.allCases) { item in
                let selected = tab == item
                Button {
                    Motion.with(Motion.feedback) { tab = item }
                } label: {
                    Text(item.rawValue)
                        .font(.caption.weight(selected ? .semibold : .medium))
                        .foregroundStyle(selected ? AnyShapeStyle(Theme.onInk) : AnyShapeStyle(.secondary))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 5)
                        .background(selected ? Theme.ink : Color.primary.opacity(0.05),
                                    in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                }
                .buttonStyle(.plain)
            }
        }
    }

    // MARK: All-in-one Overview Tab

    private var allOverviewContent: some View {
        VStack(alignment: .leading, spacing: 11) {
            // CPU + RAM side-by-side live cards
            HStack(spacing: 8) {
                Button { tab = .cpu } label: {
                    vitalCard(
                        title: "CPU",
                        value: "\(snap.cpu.percent)%",
                        detail: "Usr \(Int((snap.cpu.user * 100).rounded()))% · Sys \(Int((snap.cpu.system * 100).rounded()))%",
                        alert: snap.cpu.total >= 0.85,
                        history: monitor.cpuHistory,
                        tint: snap.cpu.total >= 0.85 ? Theme.hazard : Theme.sea
                    )
                }
                .buttonStyle(.plain)

                Button { tab = .ram } label: {
                    vitalCard(
                        title: "Memory",
                        value: "\(snap.memory.percent)%",
                        detail: snap.memory.total > 0
                            ? "\(Int64(snap.memory.used).compactBytes) / \(Int64(snap.memory.total).compactBytes)"
                            : "—",
                        alert: snap.memory.pressure != .normal,
                        history: monitor.memoryHistory,
                        tint: snap.memory.pressure != .normal ? Theme.hazard : Theme.depth[2]
                    )
                }
                .buttonStyle(.plain)
            }

            // Network & Disk I/O compact bar
            HStack(spacing: 8) {
                Button { tab = .net } label: {
                    ioCompactCard(
                        title: "Network",
                        symbol: "network",
                        firstLabel: "↓", firstValue: RateText.bytesPerSecond(snap.network.downloadBytesPerSec),
                        secondLabel: "↑", secondValue: RateText.bytesPerSecond(snap.network.uploadBytesPerSec)
                    )
                }
                .buttonStyle(.plain)

                Button { tab = .disk } label: {
                    ioCompactCard(
                        title: "Disk I/O",
                        symbol: "internaldrive",
                        firstLabel: "R", firstValue: RateText.bytesPerSecond(snap.diskIO.readBytesPerSec),
                        secondLabel: "W", secondValue: RateText.bytesPerSecond(snap.diskIO.writeBytesPerSec)
                    )
                }
                .buttonStyle(.plain)
            }

            // Top Processes (inline CPU / RAM toggle)
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Top Processes")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Spacer()
                    Picker("", selection: $processSort) {
                        ForEach(ProcessSort.allCases, id: \.self) { sort in
                            Text(sort.rawValue).tag(sort)
                        }
                    }
                    .pickerStyle(.segmented)
                    .controlSize(.mini)
                    .frame(width: 94)
                    .labelsHidden()
                }
                processListView(
                    processes: Array((processSort == .cpu ? snap.topCPU : snap.topMemory).prefix(5)),
                    highlight: processSort
                )
            }
            .padding(10)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            // Storage summary card (preserves Ballast's signature storage depth bar)
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .firstTextBaseline) {
                    Text("Storage")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text("\(model.freeBytes.bytes) available")
                        .font(.caption.weight(.semibold).monospacedDigit())
                        .foregroundStyle(model.isLowOnSpace ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                }
                if model.hasIndex && !segments.isEmpty {
                    DepthBar(segments: segments, free: model.freeBytes, total: model.totalBytes, height: 9)
                } else {
                    SizeBar(fraction: model.totalBytes > 0 ? Double(max(model.totalBytes - model.freeBytes, 0)) / Double(model.totalBytes) : 0,
                            tint: model.isLowOnSpace ? Theme.hazard : Theme.sea)
                        .frame(height: 9)
                }
                HStack(spacing: 6) {
                    if model.reclaimable > 0 {
                        Text("\(model.reclaimable.compactBytes) safe to clean")
                            .font(.caption)
                            .foregroundStyle(Theme.sea)
                            .monospacedDigit()
                    } else {
                        MenuStatus(model: model)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    if reviewIsPrimary {
                        Button("Suggestions") { openPane(.cleanup) }
                            .buttonStyle(.link)
                            .font(.caption)
                    }
                }
            }
            .padding(10)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
    }

    // MARK: CPU Tab

    private var cpuDetailContent: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                Text("\(snap.cpu.percent)%")
                    .font(Theme.hero(28))
                    .foregroundStyle(snap.cpu.total >= 0.85 ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                Text("CPU usage")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                Spacer()
                if snap.cpu.loadAverage.count == 3 {
                    Text("Load \(snap.cpu.loadAverage.map { String(format: "%.2f", $0) }.joined(separator: " "))")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }

            SparklineChart(values: monitor.cpuHistory, maxValue: 1.0,
                           tint: snap.cpu.total >= 0.85 ? Theme.hazard : Theme.sea, lineWidth: 1.8)
                .frame(height: 44)
                .padding(8)
                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            HStack(spacing: 12) {
                statChip("User", "\(Int((snap.cpu.user * 100).rounded()))%")
                statChip("System", "\(Int((snap.cpu.system * 100).rounded()))%")
                statChip("Idle", "\(Int((snap.cpu.idle * 100).rounded()))%")
                if snap.cpu.coreCount > 0 {
                    statChip("Cores", "\(snap.cpu.coreCount)")
                }
            }

            if !snap.cpu.perCore.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text(coreSubtitle)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    HStack(alignment: .bottom, spacing: 3) {
                        ForEach(Array(snap.cpu.perCore.enumerated()), id: \.offset) { idx, load in
                            VStack(spacing: 2) {
                                GeometryReader { geo in
                                    VStack(spacing: 0) {
                                        Spacer(minLength: 0)
                                        RoundedRectangle(cornerRadius: 2, style: .continuous)
                                            .fill(load >= 0.85 ? Theme.hazard : (load >= 0.5 ? Theme.sea : Theme.depth[2]))
                                            .frame(height: max(geo.size.height * CGFloat(load), 2))
                                    }
                                }
                                .frame(height: 30)
                            }
                            .help("Core \(idx + 1): \(Int((load * 100).rounded()))%")
                        }
                    }
                }
                .padding(10)
                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Top CPU Processes")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                processListView(processes: snap.topCPU, highlight: .cpu)
            }
            .padding(10)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
    }

    private var coreSubtitle: String {
        if snap.cpu.performanceCores > 0 && snap.cpu.efficiencyCores > 0 {
            return "Per-core (\(snap.cpu.performanceCores)P + \(snap.cpu.efficiencyCores)E)"
        }
        return "Per-core (\(snap.cpu.coreCount))"
    }

    // MARK: RAM Tab

    private var ramDetailContent: some View {
        let mem = snap.memory
        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                Text("\(mem.percent)%")
                    .font(Theme.hero(28))
                    .foregroundStyle(mem.pressure != .normal ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                if mem.total > 0 {
                    Text("\(Int64(mem.used).bytes) of \(Int64(mem.total).bytes)")
                        .font(.callout.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Text(mem.pressure.title)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(mem.pressure == .normal ? Theme.verdictSafe : Theme.hazard)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background((mem.pressure == .normal ? Theme.verdictSafe : Theme.hazard).opacity(0.14), in: .capsule)
            }

            MemoryCompositionBar(memory: mem, height: 10)

            SparklineChart(values: monitor.memoryHistory, maxValue: 1.0,
                           tint: mem.pressure != .normal ? Theme.hazard : Theme.depth[2], lineWidth: 1.8)
                .frame(height: 36)
                .padding(8)
                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            VStack(spacing: 5) {
                memRow("App Memory", bytes: mem.app, swatch: Theme.depth[4])
                memRow("Wired Memory", bytes: mem.wired, swatch: Theme.depth[3])
                memRow("Compressed", bytes: mem.compressed, swatch: Theme.depth[2])
                memRow("Cached Files", bytes: mem.cached, swatch: Theme.depth[0])
                Divider()
                HStack {
                    Text("Swap Used")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text(mem.swapTotal > 0 ? "\(Int64(mem.swapUsed).bytes) / \(Int64(mem.swapTotal).bytes)" : Int64(mem.swapUsed).bytes)
                        .font(.caption.weight(.medium).monospacedDigit())
                }
            }
            .padding(10)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            VStack(alignment: .leading, spacing: 6) {
                Text("Top Memory Processes")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                processListView(processes: snap.topMemory, highlight: .ram)
            }
            .padding(10)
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
        VStack(alignment: .leading, spacing: 12) {
            MenuSummary(free: model.freeBytes, total: model.totalBytes, volume: Paths.volumeName,
                        segments: model.hasIndex ? segments : nil, reclaimable: model.reclaimable,
                        grewToday: model.growth.today.flatMap { $0 >= Growth.minimum ? $0 : nil },
                        isLow: model.isLowOnSpace) {
                MenuStatus(model: model)
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Disk Activity").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    Spacer()
                    Text("R \(RateText.bytesPerSecond(snap.diskIO.readBytesPerSec)) · W \(RateText.bytesPerSecond(snap.diskIO.writeBytesPerSec))")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                DualSparklineChart(primary: monitor.diskReadHistory, secondary: monitor.diskWriteHistory)
                    .frame(height: 36)
            }
            .padding(10)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            HStack(spacing: 8) {
                Button {
                    openPane(.cleanup)
                } label: {
                    Text("Browse Suggestions").frame(maxWidth: .infinity)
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
                    VStack(alignment: .leading, spacing: 1) {
                        Text("Download").font(.caption2).foregroundStyle(.secondary)
                        Text(RateText.bytesPerSecond(snap.network.downloadBytesPerSec))
                            .font(.callout.weight(.semibold).monospacedDigit())
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        Text("Upload").font(.caption2).foregroundStyle(.secondary)
                        Text(RateText.bytesPerSecond(snap.network.uploadBytesPerSec))
                            .font(.callout.weight(.semibold).monospacedDigit())
                    }
                }
                DualSparklineChart(primary: monitor.netInHistory, secondary: monitor.netOutHistory)
                    .frame(height: 44)
            }
            .padding(10)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            if let battery = snap.battery {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Label("Battery", systemImage: battery.isCharging ? "battery.100percent.bolt" : "battery.100percent")
                            .font(.caption.weight(.semibold))
                        Spacer()
                        Text("\(battery.percent)%")
                            .font(.callout.weight(.semibold).monospacedDigit())
                            .foregroundStyle(battery.percent <= 15 && !battery.isCharging ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                    }
                    SizeBar(fraction: Double(battery.percent) / 100.0,
                            tint: battery.percent <= 15 && !battery.isCharging ? Theme.hazard : Theme.verdictSafe)
                        .frame(height: 6)
                    HStack {
                        Text(battery.isCharging ? "Charging" : (battery.isPluggedIn ? "Power Adapter" : "On Battery"))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Spacer()
                        if let mins = battery.timeRemainingMinutes {
                            let h = mins / 60
                            let m = mins % 60
                            Text(h > 0 ? "\(h)h \(m)m remaining" : "\(m)m remaining")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                }
                .padding(10)
                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }

            HStack(spacing: 8) {
                statChip("Thermal", snap.thermalState.title)
                statChip("Uptime", RateText.uptime(snap.uptime))
            }
        }
    }

    // MARK: Shared compact pieces

    private func vitalCard(title: String, value: String, detail: String, alert: Bool, history: [Double], tint: Color) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .firstTextBaseline) {
                Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                Spacer()
                Text(value)
                    .font(.title3.weight(.semibold).monospacedDigit())
                    .foregroundStyle(alert ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
            }
            SparklineChart(values: history, maxValue: 1.0, tint: tint, lineWidth: 1.5)
                .frame(height: 24)
            Text(detail)
                .font(.caption2.monospacedDigit())
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }

    private func ioCompactCard(title: String, symbol: String, firstLabel: String, firstValue: String,
                               secondLabel: String, secondValue: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Label(title, systemImage: symbol)
                .font(.caption2.weight(.semibold))
                .foregroundStyle(.secondary)
            HStack {
                Text(firstLabel).font(.caption2).foregroundStyle(.secondary)
                Spacer()
                Text(firstValue).font(.caption.weight(.medium).monospacedDigit())
            }
            HStack {
                Text(secondLabel).font(.caption2).foregroundStyle(.secondary)
                Spacer()
                Text(secondValue).font(.caption.weight(.medium).monospacedDigit())
            }
        }
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }

    private func statChip(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title).font(.caption2).foregroundStyle(.secondary)
            Text(value).font(.caption.weight(.semibold).monospacedDigit())
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 9)
        .padding(.vertical, 6)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    @ViewBuilder
    private func processListView(processes: [ProcessReading], highlight: ProcessSort) -> some View {
        if processes.isEmpty {
            Text("Sampling processes…")
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.vertical, 4)
        } else {
            VStack(spacing: 4) {
                ForEach(processes) { proc in
                    ProcessHoverRow(process: proc, highlight: highlight) {
                        monitor.terminateProcess(proc, force: false)
                    }
                }
            }
        }
    }

    // MARK: Footer

    private var footerActions: some View {
        HStack(spacing: 4) {
            Button {
                openPane(.overview)
            } label: {
                Label("Ballast", systemImage: "macwindow")
                    .font(.caption.weight(.medium))
            }
            .buttonStyle(CompactFooterButtonStyle())

            Button {
                openPane(.monitor)
            } label: {
                Label("Monitor", systemImage: "waveform.path.ecg")
                    .font(.caption.weight(.medium))
            }
            .buttonStyle(CompactFooterButtonStyle())

            Spacer()

            if updater.isAvailable {
                Button {
                    onDismiss()
                    updater.checkForUpdates()
                } label: {
                    Image(systemName: "arrow.down.circle")
                        .font(.caption)
                }
                .buttonStyle(CompactFooterButtonStyle())
                .disabled(!updater.canCheckForUpdates)
                .help("Check for Updates…")
            }

            Button {
                onDismiss()
                MainWindow.openSettings()
            } label: {
                Image(systemName: "gearshape")
                    .font(.caption)
            }
            .buttonStyle(CompactFooterButtonStyle())
            .help("Settings…")

            Button {
                NSApp.terminate(nil)
            } label: {
                Image(systemName: "power")
                    .font(.caption)
            }
            .buttonStyle(CompactFooterButtonStyle())
            .help("Quit Ballast")
        }
    }

    private func openPane(_ pane: Pane) {
        onDismiss()
        model.requestedPane = pane
        MainWindow.show()
    }
}

/// One compact row inside the hover panel's Top Processes list, revealing a
/// Quit button on hover for user-owned processes. Non-GUI processes require a
/// second click ("Confirm?") so an accidental hover click never stops a build.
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
                Image(systemName: "gearshape.fill")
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
                    Button("Quit", action: onQuit)
                        .buttonStyle(.bordered)
                        .controlSize(.mini)
                        .font(.caption2)
                } else if confirmingStop {
                    Button("Confirm Stop") {
                        confirmingStop = false
                        onQuit()
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(Theme.destructive)
                    .controlSize(.mini)
                    .font(.caption2)
                } else {
                    Button("Stop") { confirmingStop = true }
                        .buttonStyle(.bordered)
                        .controlSize(.mini)
                        .font(.caption2)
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
