import SwiftUI
import Testing
@testable import Ballast

/// The menu bar panel's tabs, with made-up readings.
/// `BALLAST_SNAPSHOTS=/tmp/shots swift test --filter PanelSnapshots`
@MainActor @Suite(.enabled(if: ComponentSnapshots.folder != nil)) struct PanelSnapshots {
    private static let gb: UInt64 = 1_000_000_000

    private static func app(_ name: String, _ cpu: Double, _ memory: Double, path: String? = nil, count: Int = 1) -> AppResourceGroup {
        AppResourceGroup(id: name, name: name, bundlePath: path, primaryPID: 1, pids: Array(repeating: 1, count: count),
                         cpuPercent: cpu, memoryBytes: UInt64(memory * 1e9), canTerminate: true, isGUIApp: path != nil)
    }

    private static func snapshot(busy: Bool) -> SystemSnapshot {
        var s = SystemSnapshot()
        s.cpu = CPUSnapshot(total: busy ? 0.91 : 0.24, user: busy ? 0.7 : 0.17, system: busy ? 0.21 : 0.07, idle: busy ? 0.09 : 0.76,
                            perCore: [0.62, 0.48, 0.2, 0.12, 0.9, 0.34, 0.1, 0.05], loadAverage: [busy ? 11.2 : 2.41, 2, 2],
                            performanceCores: 4, efficiencyCores: 4)
        s.memory = MemorySnapshot(total: 16 * gb, used: 11 * gb, app: 7 * gb, wired: 2 * gb, compressed: 2 * gb, cached: 3 * gb,
                                  swapUsed: gb, swapTotal: 2 * gb, pressure: .normal)
        s.network = NetworkSnapshot(downloadBytesPerSec: 2_400_000, uploadBytesPerSec: 180_000, interfaceName: "Wi-Fi", ipAddress: "192.168.1.20")
        s.diskIO = DiskIOSnapshot(readBytesPerSec: 12_000_000, writeBytesPerSec: 3_100_000)
        s.battery = BatterySnapshot(percent: 82, isCharging: false, isPluggedIn: false, timeRemainingMinutes: 312)
        s.uptime = 3 * 86_400 + 7_200
        s.thermals = ThermalSnapshot(sensors: [.init(key: "c", label: "CPU", group: .cpu, celsius: 58)],
                                     fans: [.init(index: 0, name: "Left fan", actualRPM: 2_310, minRPM: 1_200, maxRPM: 5_800, targetRPM: 0, isManual: false)])
        s.appGroups = [app("Safari", busy ? 148 : 18.2, 2.4, path: "/Applications/Safari.app", count: 9), app("node", 9.4, 0.6),
                       app("Mail", 3.1, 0.5, path: "/System/Applications/Mail.app"), app("Music", 1.2, 0.3, path: "/System/Applications/Music.app"),
                       app("WindowServer", 0.8, 0.9)]
        if busy { s.culprits = [SystemCulprit(group: s.appGroups[0], severity: .critical, kind: .cpuHog, summary: "148% CPU, 2.4 GB")] }
        return s
    }

    private static func panel(_ tab: MenuBarTab, busy: Bool = false, figures: MenuFigures? = nil) -> some View {
        let wave: [Double] = (0..<60).map { (i: Int) -> Double in
            let x = Double(i)
            return 0.25 + 0.14 * sin(x / 4) + 0.06 * sin(x * 1.7)
        }
        let monitor = SystemMonitor.preview(snapshot(busy: busy), cpu: wave, memory: wave.map { 0.6 + $0 / 4 },
                                            down: wave.map { $0 * 4e6 }, up: wave.reversed().map { $0 * 1e6 })
        let normal = MenuFigures(free: OverviewSnapshots.free, total: OverviewSnapshots.total, volume: "Macintosh HD",
                                 segments: OverviewSnapshots.segments, reclaimable: 18_400_000_000, grewToday: 2_100_000_000)
        return MenuBarContent(model: AppModel(), monitor: monitor, preview: figures ?? normal, tab: tab)
    }

    @Test func render() throws {
        for tab in MenuBarTab.allCases { try HomeSnapshots.window(Self.panel(tab), name: "panel-\(tab.rawValue)") }
        try HomeSnapshots.window(Self.panel(.all, busy: true, figures: MenuFigures(free: 6_200_000_000, total: OverviewSnapshots.total, volume: "Macintosh HD",
                                                                                   segments: OverviewSnapshots.segments, isLow: true)), name: "panel-busy")
        try HomeSnapshots.window(Self.panel(.disk, figures: MenuFigures(free: 90_000_000_000, total: OverviewSnapshots.total, volume: "Macintosh HD")), name: "panel-unscanned")
    }
}
