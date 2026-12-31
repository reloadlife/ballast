import AppKit
import Darwin
import Foundation
import IOKit
import IOKit.ps
import IOKit.pwr_mgt
import Observation

// MARK: - Snapshots

/// Live system telemetry snapshot: CPU, memory, network, disk I/O, battery,
/// thermal state, and top resource-consuming processes.
struct SystemSnapshot: Sendable, Equatable {
    var timestamp: Date = .now
    var cpu: CPUSnapshot = .empty
    var memory: MemorySnapshot = .empty
    var network: NetworkSnapshot = .empty
    var diskIO: DiskIOSnapshot = .empty
    var battery: BatterySnapshot?
    var thermalState: ThermalLevel = .nominal
    /// Live AppleSMC temperature sensors & hardware fans.
    var thermals: ThermalSnapshot = .empty
    var uptime: TimeInterval = 0
    var topCPU: [ProcessReading] = []
    var topMemory: [ProcessReading] = []
    /// Full active process list (up to 150 entries) for live search/filtering.
    var allProcesses: [ProcessReading] = []
    /// Processes aggregated by owning app bundle (e.g. Chrome + all Renderer helpers).
    var appGroups: [AppResourceGroup] = []
    /// Apps/processes currently causing heavy CPU, RAM, swap, or thermal load.
    var culprits: [SystemCulprit] = []

    var hasAlert: Bool {
        !culprits.isEmpty || cpu.total >= 0.85 || memory.pressure != .normal || thermalState.rawValue >= 2
    }

    static let empty = SystemSnapshot()
}

struct CPUSnapshot: Sendable, Equatable {
    /// Total utilization in 0...1 across all logical cores.
    var total: Double
    /// User-space utilization in 0...1.
    var user: Double
    /// Kernel/system utilization in 0...1.
    var system: Double
    /// Idle share in 0...1.
    var idle: Double
    /// Per-logical-core utilization in 0...1.
    var perCore: [Double]
    /// 1-, 5-, and 15-minute load averages.
    var loadAverage: [Double]
    /// Performance vs efficiency core split on Apple Silicon (0 if uniform).
    var performanceCores: Int
    var efficiencyCores: Int

    var coreCount: Int { perCore.count }
    var percent: Int { Int((min(max(total, 0), 1) * 100).rounded()) }

    static let empty = CPUSnapshot(
        total: 0, user: 0, system: 0, idle: 1,
        perCore: [], loadAverage: [], performanceCores: 0, efficiencyCores: 0
    )
}

enum MemoryPressureLevel: Int, Sendable, Equatable {
    case normal = 1
    case warning = 2
    case critical = 4

    var title: String {
        switch self {
        case .normal: "Normal"
        case .warning: "Warning"
        case .critical: "Critical"
        }
    }

    init(rawLevel: Int32) {
        switch rawLevel {
        case 4...: self = .critical
        case 2...3: self = .warning
        default: self = .normal
        }
    }
}

struct MemorySnapshot: Sendable, Equatable {
    var total: UInt64
    /// Activity Monitor's "Memory Used": app + wired + compressed.
    var used: UInt64
    var app: UInt64
    var wired: UInt64
    var compressed: UInt64
    var cached: UInt64
    var swapUsed: UInt64
    var swapTotal: UInt64
    var pressure: MemoryPressureLevel

    var free: UInt64 { total > used ? total - used : 0 }
    var usedFraction: Double { total > 0 ? min(max(Double(used) / Double(total), 0), 1) : 0 }
    var percent: Int { Int((usedFraction * 100).rounded()) }

    static let empty = MemorySnapshot(
        total: 0, used: 0, app: 0, wired: 0, compressed: 0, cached: 0,
        swapUsed: 0, swapTotal: 0, pressure: .normal
    )
}

struct NetworkSnapshot: Sendable, Equatable {
    var downloadBytesPerSec: Double
    var uploadBytesPerSec: Double
    var interfaceName: String?
    var ipAddress: String?

    static let empty = NetworkSnapshot(downloadBytesPerSec: 0, uploadBytesPerSec: 0, interfaceName: nil, ipAddress: nil)
}

struct DiskIOSnapshot: Sendable, Equatable {
    var readBytesPerSec: Double
    var writeBytesPerSec: Double

    static let empty = DiskIOSnapshot(readBytesPerSec: 0, writeBytesPerSec: 0)
}

struct BatterySnapshot: Sendable, Equatable {
    /// 0...100
    var percent: Int
    var isCharging: Bool
    var isPluggedIn: Bool
    /// Minutes remaining (charging or discharging), nil if calculating or full.
    var timeRemainingMinutes: Int?
    /// Battery charge cycles from `AppleSmartBattery`.
    var cycleCount: Int? = nil
    /// Maximum capacity relative to design capacity (0...100).
    var healthPercent: Int? = nil
    /// Battery temperature in Celsius.
    var temperatureC: Double? = nil
    /// Instantaneous power draw (+W charging, -W discharging).
    var watts: Double? = nil
    /// Connected USB-C / MagSafe adapter rating in Watts, if plugged in.
    var adapterWatts: Int? = nil
}

enum ThermalLevel: Int, Sendable, Equatable {
    case nominal = 0
    case fair = 1
    case serious = 2
    case critical = 3

    init(_ state: ProcessInfo.ThermalState) {
        switch state {
        case .nominal: self = .nominal
        case .fair: self = .fair
        case .serious: self = .serious
        case .critical: self = .critical
        @unknown default: self = .nominal
        }
    }

    var title: String {
        switch self {
        case .nominal: "Nominal"
        case .fair: "Warm"
        case .serious: "Hot"
        case .critical: "Throttling"
        }
    }
}

struct ProcessReading: Identifiable, Sendable, Equatable {
    let pid: pid_t
    let name: String
    /// Real-time CPU usage percentage (can exceed 100% on multi-core).
    let cpuPercent: Double
    /// Physical memory footprint in bytes (matches Activity Monitor).
    let memoryBytes: UInt64
    let bundlePath: String?
    let canTerminate: Bool
    var parentPID: pid_t = 0
    var threads: Int32 = 0
    var isSuspended: Bool = false
    var executablePath: String? = nil

    var id: pid_t { pid }
}

/// On-demand deep inspection snapshot for a single process.
struct ProcessDetails: Identifiable, Sendable, Equatable {
    let process: ProcessReading
    let executablePath: String?
    let arguments: [String]
    let openFileDescriptors: Int?
    let userCPUTimeSeconds: Double?
    let systemCPUTimeSeconds: Double?

    var id: pid_t { process.pid }
}

/// Processes rolled up under their owning `.app` bundle (so Chrome, Cursor,
/// Electron apps, and Xcode show their true combined CPU and memory impact).
struct AppResourceGroup: Identifiable, Sendable, Equatable {
    let id: String
    let name: String
    let bundlePath: String?
    let primaryPID: pid_t
    let pids: [pid_t]
    let cpuPercent: Double
    let memoryBytes: UInt64
    let canTerminate: Bool
    let isGUIApp: Bool
    var processes: [ProcessReading] = []

    var processCount: Int { pids.count }
    var hasSuspendedProcess: Bool { processes.contains(where: \.isSuspended) }
}

/// An app or process actively degrading Mac performance right now.
struct SystemCulprit: Identifiable, Sendable, Equatable {
    enum Severity: Int, Sendable, Comparable {
        case elevated = 1
        case critical = 2
        static func < (lhs: Severity, rhs: Severity) -> Bool { lhs.rawValue < rhs.rawValue }
    }

    enum Kind: Sendable, Equatable {
        case cpuHog
        case memoryHog
        case cpuAndMemory
        case pressureDriver
        case thermalDriver

        var symbol: String {
            switch self {
            case .cpuHog: "flame.fill"
            case .memoryHog: "memorychip.fill"
            case .cpuAndMemory: "bolt.trianglebadge.exclamationmark.fill"
            case .pressureDriver: "exclamationmark.triangle.fill"
            case .thermalDriver: "thermometer.high"
            }
        }
    }

    let group: AppResourceGroup
    let severity: Severity
    let kind: Kind
    let summary: String

    var id: String { group.id }
}

// MARK: - Formatting helpers

enum RateText {
    /// Compact throughput string: "0 B/s", "420 KB/s", "14.2 MB/s", "1.1 GB/s".
    static func bytesPerSecond(_ value: Double) -> String {
        let clamped = max(value, 0)
        if clamped < 1_000 { return "\(Int(clamped.rounded())) B/s" }
        if clamped < 1_000_000 {
            let kb = clamped / 1_000
            return kb >= 100 ? "\(Int(kb.rounded())) KB/s" : String(format: "%.1f KB/s", kb)
        }
        if clamped < 1_000_000_000 {
            let mb = clamped / 1_000_000
            return mb >= 100 ? "\(Int(mb.rounded())) MB/s" : String(format: "%.1f MB/s", mb)
        }
        return String(format: "%.2f GB/s", clamped / 1_000_000_000)
    }

    /// Ultra-short throughput for the menu bar: "0K", "12K", "4.2M", "1.1G".
    static func compactRate(_ value: Double) -> String {
        let clamped = max(value, 0)
        if clamped < 1_000 { return "0K" }
        if clamped < 1_000_000 {
            return "\(Int((clamped / 1_000).rounded()))K"
        }
        if clamped < 1_000_000_000 {
            let mb = clamped / 1_000_000
            return mb >= 10 ? "\(Int(mb.rounded()))M" : String(format: "%.1fM", mb)
        }
        return String(format: "%.1fG", clamped / 1_000_000_000)
    }

    /// Binary RAM formatting matching macOS Activity Monitor (1 GB = 1024^3 bytes),
    /// so a 16 GB Mac reads "13.4 / 16 GB" instead of decimal "14 / 17 GB".
    static func memory(_ bytes: UInt64) -> String {
        let kb: Double = 1024
        let mb = kb * 1024
        let gb = mb * 1024
        let value = Double(bytes)
        if value >= gb {
            let g = value / gb
            if abs(g - g.rounded()) < 0.04 && g >= 8 {
                return "\(Int(g.rounded())) GB"
            }
            return g >= 100 ? "\(Int(g.rounded())) GB" : String(format: "%.1f GB", g)
        }
        if value >= mb {
            let m = value / mb
            return m >= 10 ? "\(Int(m.rounded())) MB" : String(format: "%.1f MB", m)
        }
        if value >= kb {
            return "\(Int((value / kb).rounded())) KB"
        }
        return "0 MB"
    }

    /// Compact uptime: "3d 14h", "5h 22m", "41m".
    static func uptime(_ seconds: TimeInterval) -> String {
        let totalMinutes = max(Int(seconds / 60), 0)
        let days = totalMinutes / (60 * 24)
        let hours = (totalMinutes % (60 * 24)) / 60
        let minutes = totalMinutes % 60
        if days > 0 { return "\(days)d \(hours)h" }
        if hours > 0 { return "\(hours)h \(minutes)m" }
        return "\(minutes)m"
    }
}

// MARK: - Pure delta calculations (unit-tested)

enum SystemMath {
    struct CoreTicks: Sendable, Equatable {
        var user: UInt32
        var system: UInt32
        var idle: UInt32
        var nice: UInt32
    }

    struct CPUDelta: Sendable, Equatable {
        var total: Double
        var user: Double
        var system: Double
        var idle: Double
        var perCore: [Double]
    }

    /// Computes CPU utilization deltas from two per-core tick samples.
    static func cpuDelta(previous: [CoreTicks], current: [CoreTicks]) -> CPUDelta {
        let count = min(previous.count, current.count)
        guard count > 0 else {
            return CPUDelta(total: 0, user: 0, system: 0, idle: 1, perCore: [])
        }
        var sumUser: UInt64 = 0
        var sumSystem: UInt64 = 0
        var sumIdle: UInt64 = 0
        var perCore: [Double] = []
        perCore.reserveCapacity(count)

        for i in 0..<count {
            let p = previous[i]
            let c = current[i]
            let du = UInt64(c.user &- p.user) &+ UInt64(c.nice &- p.nice)
            let ds = UInt64(c.system &- p.system)
            let di = UInt64(c.idle &- p.idle)
            let dt = du &+ ds &+ di
            sumUser &+= du
            sumSystem &+= ds
            sumIdle &+= di
            let coreUsage = dt > 0 ? Double(du + ds) / Double(dt) : 0
            perCore.append(min(max(coreUsage, 0), 1))
        }

        let totalTicks = sumUser &+ sumSystem &+ sumIdle
        guard totalTicks > 0 else {
            return CPUDelta(total: 0, user: 0, system: 0, idle: 1, perCore: perCore)
        }
        let user = min(max(Double(sumUser) / Double(totalTicks), 0), 1)
        let system = min(max(Double(sumSystem) / Double(totalTicks), 0), 1)
        let idle = min(max(Double(sumIdle) / Double(totalTicks), 0), 1)
        let total = min(max(user + system, 0), 1)
        return CPUDelta(total: total, user: user, system: system, idle: idle, perCore: perCore)
    }

    /// Counter-wrap-safe byte rate calculation.
    static func rate(previous: UInt64, current: UInt64, elapsed: TimeInterval) -> Double {
        guard elapsed > 0.05, current >= previous else { return 0 }
        return Double(current - previous) / elapsed
    }

    /// Extracts the enclosing `.app` bundle path from an executable path
    /// (e.g. `.../Google Chrome.app/Contents/Frameworks/.../Helper` -> `.../Google Chrome.app`).
    static func enclosingAppBundle(for executablePath: String) -> String? {
        guard let range = executablePath.range(of: ".app/") else {
            return executablePath.hasSuffix(".app") ? executablePath : nil
        }
        return String(executablePath[..<range.upperBound].dropLast())
    }

    /// Rolls raw processes into app-level resource groups (bundling helpers with
    /// their parent app) and sorts by combined impact.
    static func groupProcesses(_ readings: [ProcessReading], guiAppPIDs: Set<pid_t> = []) -> [AppResourceGroup] {
        struct Acc {
            var id: String
            var name: String
            var bundlePath: String?
            var primaryPID: pid_t
            var primaryIsGUI: Bool
            var highestCPU: Double
            var pids: [pid_t]
            var processes: [ProcessReading]
            var cpu: Double
            var memory: UInt64
            var canTerminate: Bool
            var isGUIApp: Bool
        }

        var buckets: [String: Acc] = [:]
        for p in readings {
            let key = p.bundlePath ?? "proc:\(p.name):\(p.pid)"
            let isGUI = p.bundlePath != nil && guiAppPIDs.contains(p.pid)
            let groupName: String
            if let bp = p.bundlePath {
                let base = (bp as NSString).lastPathComponent
                groupName = base.hasSuffix(".app") ? String(base.dropLast(4)) : p.name
            } else {
                groupName = p.name
            }

            if var existing = buckets[key] {
                existing.pids.append(p.pid)
                existing.processes.append(p)
                existing.cpu += p.cpuPercent
                existing.memory &+= p.memoryBytes
                existing.canTerminate = existing.canTerminate || p.canTerminate
                existing.isGUIApp = existing.isGUIApp || isGUI
                if (isGUI && !existing.primaryIsGUI) || (isGUI == existing.primaryIsGUI && p.cpuPercent > existing.highestCPU) {
                    existing.primaryPID = p.pid
                    existing.primaryIsGUI = isGUI
                    existing.highestCPU = p.cpuPercent
                }
                buckets[key] = existing
            } else {
                buckets[key] = Acc(
                    id: key,
                    name: groupName,
                    bundlePath: p.bundlePath,
                    primaryPID: p.pid,
                    primaryIsGUI: isGUI,
                    highestCPU: p.cpuPercent,
                    pids: [p.pid],
                    processes: [p],
                    cpu: p.cpuPercent,
                    memory: p.memoryBytes,
                    canTerminate: p.canTerminate,
                    isGUIApp: isGUI || p.bundlePath != nil
                )
            }
        }

        return buckets.values
            .map {
                AppResourceGroup(
                    id: $0.id,
                    name: $0.name,
                    bundlePath: $0.bundlePath,
                    primaryPID: $0.primaryPID,
                    pids: $0.pids,
                    cpuPercent: $0.cpu,
                    memoryBytes: $0.memory,
                    canTerminate: $0.canTerminate,
                    isGUIApp: $0.isGUIApp,
                    processes: $0.processes.sorted { ($0.cpuPercent, $0.memoryBytes) > ($1.cpuPercent, $1.memoryBytes) }
                )
            }
            .sorted { ($0.cpuPercent, $0.memoryBytes) > ($1.cpuPercent, $1.memoryBytes) }
    }

    /// Identifies the top 1–3 apps or processes actively slowing the Mac down.
    static func detectCulprits(
        groups: [AppResourceGroup],
        memory: MemorySnapshot,
        cpu: CPUSnapshot,
        thermal: ThermalLevel
    ) -> [SystemCulprit] {
        let totalRAM = max(memory.total, 1)
        let ramPressureHigh = memory.pressure != .normal
        let hot = thermal.rawValue >= 2

        var found: [SystemCulprit] = []
        for g in groups {
            let ramFraction = Double(g.memoryBytes) / Double(totalRAM)
            let isHeavyCPU = g.cpuPercent >= 70.0
            let isCriticalCPU = g.cpuPercent >= 140.0
            let isHeavyRAM = ramFraction >= 0.22 || (ramPressureHigh && ramFraction >= 0.12 && g.memoryBytes >= 1_500_000_000)
            let isCriticalRAM = ramFraction >= 0.35 || (memory.pressure == .critical && ramFraction >= 0.15)

            if isHeavyCPU && isHeavyRAM {
                found.append(SystemCulprit(
                    group: g,
                    severity: (isCriticalCPU || isCriticalRAM) ? .critical : .elevated,
                    kind: .cpuAndMemory,
                    summary: "\(Int(g.cpuPercent.rounded()))% · \(RateText.memory(g.memoryBytes))"
                ))
            } else if isHeavyCPU {
                found.append(SystemCulprit(
                    group: g,
                    severity: (isCriticalCPU || hot) ? .critical : .elevated,
                    kind: hot ? .thermalDriver : .cpuHog,
                    summary: "\(Int(g.cpuPercent.rounded()))% CPU"
                ))
            } else if isHeavyRAM {
                let pct = Int((ramFraction * 100).rounded())
                found.append(SystemCulprit(
                    group: g,
                    severity: isCriticalRAM ? .critical : .elevated,
                    kind: ramPressureHigh ? .pressureDriver : .memoryHog,
                    summary: "\(RateText.memory(g.memoryBytes)) (\(pct)%)"
                ))
            }
        }

        // If the Mac is under overall pressure/heat/high CPU/saturated load but
        // no single app crossed the solo threshold, surface the #1 driver anyway.
        let load1 = cpu.loadAverage.first ?? 0
        let loadHigh = cpu.coreCount > 0 && load1 >= Double(cpu.coreCount) * 1.35
        if found.isEmpty {
            if (hot || cpu.total >= 0.80 || loadHigh), let top = groups.first, top.cpuPercent >= 25 {
                found.append(SystemCulprit(
                    group: top,
                    severity: (hot || cpu.total >= 0.90) ? .critical : .elevated,
                    kind: hot ? .thermalDriver : .cpuHog,
                    summary: "\(Int(top.cpuPercent.rounded()))% CPU"
                ))
            } else if (ramPressureHigh || memory.usedFraction >= 0.86),
                      let topMem = groups.max(by: { $0.memoryBytes < $1.memoryBytes }),
                      topMem.memoryBytes >= (ramPressureHigh ? 500_000_000 : 1_500_000_000) {
                let pct = Int((Double(topMem.memoryBytes) / Double(totalRAM) * 100).rounded())
                found.append(SystemCulprit(
                    group: topMem,
                    severity: memory.pressure == .critical ? .critical : .elevated,
                    kind: .pressureDriver,
                    summary: "\(RateText.memory(topMem.memoryBytes)) (\(pct)%)"
                ))
            }
        }

        return found
            .sorted { ($0.severity, $0.group.cpuPercent, $0.group.memoryBytes) > ($1.severity, $1.group.cpuPercent, $1.group.memoryBytes) }
            .prefix(3)
            .map { $0 }
    }
}

// MARK: - Low-level sampler (actor-isolated so concurrent ticks never race)

private actor SystemSampler {
    private var previousCores: [SystemMath.CoreTicks] = []
    private var previousNet: (rx: UInt64, tx: UInt64, time: TimeInterval)?
    private var previousDisk: (read: UInt64, write: UInt64, time: TimeInterval)?
    private var previousProcCPU: [pid_t: UInt64] = [:]
    private var previousProcTime: TimeInterval?
    private let smc: SMCClient? = try? SMCClient()

    private let perfCores: Int
    private let effCores: Int
    private let timebaseNumer: UInt64
    private let timebaseDenom: UInt64
    private let ownPID: pid_t = getpid()
    private let ownUID: uid_t = getuid()

    init() {
        perfCores = Int(Self.sysctlInt("hw.perflevel0.logicalcpu") ?? 0)
        effCores = Int(Self.sysctlInt("hw.perflevel1.logicalcpu") ?? 0)
        var info = mach_timebase_info_data_t()
        mach_timebase_info(&info)
        timebaseNumer = UInt64(max(info.numer, 1))
        timebaseDenom = UInt64(max(info.denom, 1))
    }

    func sample(includeProcesses: Bool, runningApps: [pid_t: (name: String, bundlePath: String?)]) -> SystemSnapshot {
        let now = ProcessInfo.processInfo.systemUptime
        let cpu = readCPU()
        let memory = readMemory()
        let network = readNetwork(now: now)
        let diskIO = readDiskIO(now: now)
        let battery = readBattery()
        let thermal = ThermalLevel(ProcessInfo.processInfo.thermalState)
        let thermals = smc?.readSnapshot() ?? .empty
        let uptime = readUptime()

        let (topCPU, topMemory, allProcesses, appGroups): ([ProcessReading], [ProcessReading], [ProcessReading], [AppResourceGroup])
        if includeProcesses {
            (topCPU, topMemory, allProcesses, appGroups) = readTopProcesses(now: now, runningApps: runningApps)
        } else {
            // Reset process delta baseline so when the panel opens again the
            // first sample doesn't compute stale averages over minutes.
            previousProcCPU.removeAll(keepingCapacity: true)
            previousProcTime = nil
            (topCPU, topMemory, allProcesses, appGroups) = ([], [], [], [])
        }
        let culprits = includeProcesses
            ? SystemMath.detectCulprits(groups: appGroups, memory: memory, cpu: cpu, thermal: thermal)
            : []

        return SystemSnapshot(
            timestamp: .now,
            cpu: cpu,
            memory: memory,
            network: network,
            diskIO: diskIO,
            battery: battery,
            thermalState: thermal,
            thermals: thermals,
            uptime: uptime,
            topCPU: topCPU,
            topMemory: topMemory,
            allProcesses: allProcesses,
            appGroups: appGroups,
            culprits: culprits
        )
    }

    // MARK: CPU

    private func readCPU() -> CPUSnapshot {
        var numCPUs: natural_t = 0
        var cpuInfo: processor_info_array_t?
        var numCPUInfo: mach_msg_type_number_t = 0
        let result = host_processor_info(mach_host_self(), PROCESSOR_CPU_LOAD_INFO, &numCPUs, &cpuInfo, &numCPUInfo)
        guard result == KERN_SUCCESS, let info = cpuInfo else { return .empty }
        defer {
            let size = vm_size_t(numCPUInfo) * vm_size_t(MemoryLayout<integer_t>.stride)
            vm_deallocate(mach_task_self_, vm_address_t(bitPattern: info), size)
        }

        var current: [SystemMath.CoreTicks] = []
        current.reserveCapacity(Int(numCPUs))
        for i in 0..<Int(numCPUs) {
            let base = i * Int(CPU_STATE_MAX)
            current.append(SystemMath.CoreTicks(
                user: UInt32(bitPattern: info[base + Int(CPU_STATE_USER)]),
                system: UInt32(bitPattern: info[base + Int(CPU_STATE_SYSTEM)]),
                idle: UInt32(bitPattern: info[base + Int(CPU_STATE_IDLE)]),
                nice: UInt32(bitPattern: info[base + Int(CPU_STATE_NICE)])
            ))
        }

        let delta: SystemMath.CPUDelta
        if previousCores.count == current.count {
            delta = SystemMath.cpuDelta(previous: previousCores, current: current)
        } else {
            delta = SystemMath.CPUDelta(total: 0, user: 0, system: 0, idle: 1, perCore: Array(repeating: 0, count: current.count))
        }
        previousCores = current

        var loads = [Double](repeating: 0, count: 3)
        let loadCount = getloadavg(&loads, 3)
        let loadAverage = loadCount == 3 ? loads : []

        return CPUSnapshot(
            total: delta.total,
            user: delta.user,
            system: delta.system,
            idle: delta.idle,
            perCore: delta.perCore,
            loadAverage: loadAverage,
            performanceCores: perfCores,
            efficiencyCores: effCores
        )
    }

    // MARK: Memory

    private func readMemory() -> MemorySnapshot {
        let total = ProcessInfo.processInfo.physicalMemory
        var pageSize: vm_size_t = 0
        host_page_size(mach_host_self(), &pageSize)
        let page = UInt64(pageSize > 0 ? pageSize : 16_384)

        var stats = vm_statistics64()
        var count = mach_msg_type_number_t(MemoryLayout<vm_statistics64_data_t>.stride / MemoryLayout<integer_t>.stride)
        let kr = withUnsafeMutablePointer(to: &stats) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                host_statistics64(mach_host_self(), HOST_VM_INFO64, $0, &count)
            }
        }
        guard kr == KERN_SUCCESS else {
            return MemorySnapshot(total: total, used: 0, app: 0, wired: 0, compressed: 0, cached: 0,
                                  swapUsed: 0, swapTotal: 0, pressure: .normal)
        }

        let internalPages = UInt64(stats.internal_page_count)
        let purgeablePages = UInt64(stats.purgeable_count)
        let appPages = internalPages > purgeablePages ? internalPages - purgeablePages : 0
        let app = appPages * page
        let wired = UInt64(stats.wire_count) * page
        let compressed = UInt64(stats.compressor_page_count) * page
        let cached = (UInt64(stats.external_page_count) + purgeablePages) * page
        let used = min(app + wired + compressed, total)

        var swap = xsw_usage()
        var swapSize = MemoryLayout<xsw_usage>.size
        let swapOK = sysctlbyname("vm.swapusage", &swap, &swapSize, nil, 0) == 0

        var pressureRaw: Int32 = 1
        var pressureSize = MemoryLayout<Int32>.size
        _ = sysctlbyname("kern.memorystatus_vm_pressure_level", &pressureRaw, &pressureSize, nil, 0)

        return MemorySnapshot(
            total: total,
            used: used,
            app: app,
            wired: wired,
            compressed: compressed,
            cached: cached,
            swapUsed: swapOK ? swap.xsu_used : 0,
            swapTotal: swapOK ? swap.xsu_total : 0,
            pressure: MemoryPressureLevel(rawLevel: pressureRaw)
        )
    }

    // MARK: Network

    private func readNetwork(now: TimeInterval) -> NetworkSnapshot {
        // Read 64-bit interface byte counters via NET_RT_IFLIST2 (never wraps at 4 GB),
        // paired with getifaddrs for active interface names and IPv4 addresses.
        var activeNames = Set<String>()
        var ipv4ByName: [String: String] = [:]
        var ifaddr: UnsafeMutablePointer<ifaddrs>?
        if getifaddrs(&ifaddr) == 0, let first = ifaddr {
            defer { freeifaddrs(first) }
            var cursor: UnsafeMutablePointer<ifaddrs>? = first
            while let current = cursor {
                defer { cursor = current.pointee.ifa_next }
                let flags = Int32(current.pointee.ifa_flags)
                guard (flags & IFF_UP) != 0, (flags & IFF_RUNNING) != 0, (flags & IFF_LOOPBACK) == 0 else { continue }
                guard let cName = current.pointee.ifa_name, let addr = current.pointee.ifa_addr else { continue }
                let name = String(cString: cName)
                guard name.hasPrefix("en") || name.hasPrefix("pdp_ip") else { continue }
                activeNames.insert(name)
                if Int32(addr.pointee.sa_family) == AF_INET {
                    var hostname = [CChar](repeating: 0, count: Int(NI_MAXHOST))
                    if getnameinfo(addr, socklen_t(addr.pointee.sa_len), &hostname, socklen_t(hostname.count),
                                   nil, 0, NI_NUMERICHOST) == 0 {
                        let bytes = hostname.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }
                        ipv4ByName[name] = String(decoding: bytes, as: UTF8.self)
                    }
                }
            }
        }

        var rx: UInt64 = 0
        var tx: UInt64 = 0
        var primaryName: String?
        var bestTraffic: UInt64 = 0

        var mib: [Int32] = [CTL_NET, PF_ROUTE, 0, 0, NET_RT_IFLIST2, 0]
        var length = 0
        if sysctl(&mib, u_int(mib.count), nil, &length, nil, 0) == 0, length > 0 {
            var buffer = [UInt8](repeating: 0, count: length)
            if sysctl(&mib, u_int(mib.count), &buffer, &length, nil, 0) == 0 {
                buffer.withUnsafeBytes { raw in
                    guard let base = raw.baseAddress else { return }
                    var offset = 0
                    while offset + MemoryLayout<if_msghdr>.size <= length {
                        let msg = base.advanced(by: offset).assumingMemoryBound(to: if_msghdr.self).pointee
                        let msgLen = Int(msg.ifm_msglen)
                        guard msgLen > 0, offset + msgLen <= length else { break }
                        if Int32(msg.ifm_type) == RTM_IFINFO2, offset + MemoryLayout<if_msghdr2>.size <= length {
                            let msg2 = base.advanced(by: offset).assumingMemoryBound(to: if_msghdr2.self).pointee
                            var nameBuf = [CChar](repeating: 0, count: Int(IF_NAMESIZE))
                            if let ptr = if_indextoname(UInt32(msg2.ifm_index), &nameBuf) {
                                let name = String(cString: ptr)
                                if activeNames.contains(name) {
                                    let inBytes = msg2.ifm_data.ifi_ibytes
                                    let outBytes = msg2.ifm_data.ifi_obytes
                                    rx &+= inBytes
                                    tx &+= outBytes
                                    let totalTraffic = inBytes &+ outBytes
                                    if totalTraffic > bestTraffic || primaryName == nil {
                                        bestTraffic = totalTraffic
                                        primaryName = name
                                    }
                                }
                            }
                        }
                        offset += msgLen
                    }
                }
            }
        }

        let dl: Double
        let ul: Double
        if let prev = previousNet {
            let elapsed = now - prev.time
            dl = SystemMath.rate(previous: prev.rx, current: rx, elapsed: elapsed)
            ul = SystemMath.rate(previous: prev.tx, current: tx, elapsed: elapsed)
        } else {
            dl = 0
            ul = 0
        }
        previousNet = (rx, tx, now)

        let resolvedName = (primaryName.flatMap { ipv4ByName[$0] != nil ? $0 : nil }) ?? ipv4ByName.keys.sorted().first ?? primaryName
        let ip = resolvedName.flatMap { ipv4ByName[$0] }
        return NetworkSnapshot(downloadBytesPerSec: dl, uploadBytesPerSec: ul, interfaceName: resolvedName, ipAddress: ip)
    }

    // MARK: Disk I/O

    private func readDiskIO(now: TimeInterval) -> DiskIOSnapshot {
        var iterator: io_iterator_t = 0
        guard let matching = IOServiceMatching("IOBlockStorageDriver"),
              IOServiceGetMatchingServices(kIOMainPortDefault, matching, &iterator) == KERN_SUCCESS else {
            return .empty
        }
        defer { IOObjectRelease(iterator) }

        var totalRead: UInt64 = 0
        var totalWrite: UInt64 = 0
        while case let service = IOIteratorNext(iterator), service != 0 {
            defer { IOObjectRelease(service) }
            var props: Unmanaged<CFMutableDictionary>?
            guard IORegistryEntryCreateCFProperties(service, &props, kCFAllocatorDefault, 0) == KERN_SUCCESS,
                  let dict = props?.takeRetainedValue() as? [String: Any],
                  let stats = dict["Statistics"] as? [String: Any] else { continue }
            if let r = stats["Bytes (Read)"] as? NSNumber { totalRead &+= r.uint64Value }
            if let w = stats["Bytes (Write)"] as? NSNumber { totalWrite &+= w.uint64Value }
        }

        let readRate: Double
        let writeRate: Double
        if let prev = previousDisk {
            let elapsed = now - prev.time
            readRate = SystemMath.rate(previous: prev.read, current: totalRead, elapsed: elapsed)
            writeRate = SystemMath.rate(previous: prev.write, current: totalWrite, elapsed: elapsed)
        } else {
            readRate = 0
            writeRate = 0
        }
        previousDisk = (totalRead, totalWrite, now)
        return DiskIOSnapshot(readBytesPerSec: readRate, writeBytesPerSec: writeRate)
    }

    // MARK: Battery

    private func readBattery() -> BatterySnapshot? {
        guard let blob = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
              let list = IOPSCopyPowerSourcesList(blob)?.takeRetainedValue() as? [CFTypeRef] else { return nil }
        for source in list {
            guard let desc = IOPSGetPowerSourceDescription(blob, source)?.takeUnretainedValue() as? [String: Any] else { continue }
            guard (desc[kIOPSTypeKey as String] as? String) == (kIOPSInternalBatteryType as String) else { continue }
            guard let capacity = desc[kIOPSCurrentCapacityKey as String] as? Int,
                  let maxCap = desc[kIOPSMaxCapacityKey as String] as? Int, maxCap > 0 else { continue }
            let pct = min(max(Int((Double(capacity) / Double(maxCap) * 100).rounded()), 0), 100)
            let isCharging = (desc[kIOPSIsChargingKey as String] as? Bool) ?? false
            let powerState = (desc[kIOPSPowerSourceStateKey as String] as? String) ?? ""
            let isPluggedIn = powerState == (kIOPSACPowerValue as String)
            let minutes: Int?
            if isCharging {
                let t = (desc[kIOPSTimeToFullChargeKey as String] as? Int) ?? -1
                minutes = t > 0 ? t : nil
            } else if !isPluggedIn {
                let t = (desc[kIOPSTimeToEmptyKey as String] as? Int) ?? -1
                minutes = t > 0 ? t : nil
            } else {
                minutes = nil
            }
            let hw = Self.readSmartBatteryDetails()
            return BatterySnapshot(
                percent: pct,
                isCharging: isCharging,
                isPluggedIn: isPluggedIn,
                timeRemainingMinutes: minutes,
                cycleCount: hw.cycles,
                healthPercent: hw.healthPercent,
                temperatureC: hw.tempC,
                watts: hw.watts,
                adapterWatts: hw.adapterWatts
            )
        }
        return nil
    }

    private static func readSmartBatteryDetails() -> (cycles: Int?, healthPercent: Int?, tempC: Double?, watts: Double?, adapterWatts: Int?) {
        let service = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleSmartBattery"))
        guard service != 0 else { return (nil, nil, nil, nil, nil) }
        defer { IOObjectRelease(service) }
        var props: Unmanaged<CFMutableDictionary>?
        guard IORegistryEntryCreateCFProperties(service, &props, kCFAllocatorDefault, 0) == KERN_SUCCESS,
              let dict = props?.takeRetainedValue() as? [String: Any] else {
            return (nil, nil, nil, nil, nil)
        }
        let cycles = (dict["CycleCount"] as? NSNumber)?.intValue
        let design = (dict["DesignCapacity"] as? NSNumber)?.doubleValue ?? 0
        let rawMax = (dict["AppleRawMaxCapacity"] as? NSNumber)?.doubleValue
            ?? (dict["NominalChargeCapacity"] as? NSNumber)?.doubleValue
            ?? 0
        let health: Int? = (design > 0 && rawMax > 0)
            ? min(max(Int(((rawMax / design) * 100.0).rounded()), 1), 100)
            : nil
        let tempC: Double? = (dict["Temperature"] as? NSNumber).map { Double($0.intValue) / 100.0 }
        let voltageMV = (dict["Voltage"] as? NSNumber)?.doubleValue
        let amperageMA = (dict["InstantAmperage"] as? NSNumber)?.int64Value ?? (dict["Amperage"] as? NSNumber)?.int64Value
        let watts: Double? = if let v = voltageMV, let a = amperageMA {
            (v / 1000.0) * (Double(a) / 1000.0)
        } else {
            nil
        }
        let adapterWatts = (dict["AdapterDetails"] as? [String: Any])?["Watts"] as? Int
        return (cycles, health, tempC, watts, adapterWatts)
    }

    // MARK: Top Processes

    private func readTopProcesses(
        now: TimeInterval,
        runningApps: [pid_t: (name: String, bundlePath: String?)]
    ) -> (cpu: [ProcessReading], memory: [ProcessReading], all: [ProcessReading], groups: [AppResourceGroup]) {
        let estimated = proc_listallpids(nil, 0)
        guard estimated > 0 else { return ([], [], [], []) }
        let capacity = Int(estimated) + 64
        var pids = [pid_t](repeating: 0, count: capacity)
        let bytesReturned = proc_listallpids(&pids, Int32(capacity * MemoryLayout<pid_t>.stride))
        guard bytesReturned > 0 else { return ([], [], [], []) }
        let count = Int(bytesReturned) / MemoryLayout<pid_t>.stride

        let elapsed = previousProcTime.map { now - $0 }
        var nextCPUTime: [pid_t: UInt64] = [:]
        nextCPUTime.reserveCapacity(count)

        var readings: [ProcessReading] = []
        readings.reserveCapacity(count)

        let taskInfoSize = Int32(MemoryLayout<proc_taskallinfo>.stride)
        var taskInfo = proc_taskallinfo()
        var rusage = rusage_info_v4()
        var pathBuf = [CChar](repeating: 0, count: Int(MAXPATHLEN) * 4)

        for i in 0..<count {
            let pid = pids[i]
            guard pid > 0 else { continue }
            let got = proc_pidinfo(pid, PROC_PIDTASKALLINFO, 0, &taskInfo, taskInfoSize)
            guard got == taskInfoSize else { continue }

            let totalMach = taskInfo.ptinfo.pti_total_user &+ taskInfo.ptinfo.pti_total_system
            let totalNs = (totalMach / timebaseDenom) &* timebaseNumer
            nextCPUTime[pid] = totalNs

            let cpuPercent: Double
            if let elapsed, elapsed > 0.05, let prev = previousProcCPU[pid], totalNs >= prev {
                cpuPercent = (Double(totalNs - prev) / 1_000_000_000.0) / elapsed * 100.0
            } else {
                cpuPercent = 0
            }

            let memBytes: UInt64
            let rusageOK = withUnsafeMutablePointer(to: &rusage) { ptr in
                ptr.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { rebound in
                    proc_pid_rusage(pid, RUSAGE_INFO_V4, rebound) == 0
                }
            }
            if rusageOK && rusage.ri_phys_footprint > 0 {
                memBytes = rusage.ri_phys_footprint
            } else {
                memBytes = taskInfo.ptinfo.pti_resident_size
            }

            guard cpuPercent >= 0.05 || memBytes >= 8_000_000 else { continue }

            let appInfo = runningApps[pid]
            var bundlePath = appInfo?.bundlePath
            var execPath: String?
            let len = proc_pidpath(pid, &pathBuf, UInt32(pathBuf.count))
            if len > 0 {
                let rawPath = String(decoding: pathBuf.prefix(Int(len)).map { UInt8(bitPattern: $0) }, as: UTF8.self)
                execPath = rawPath
                if bundlePath == nil {
                    bundlePath = SystemMath.enclosingAppBundle(for: rawPath)
                }
            }
            let rawName = appInfo?.name ?? Self.processName(from: taskInfo.pbsd)
            guard !rawName.isEmpty else { continue }
            let canTerminate = pid != ownPID && pid > 1 && taskInfo.pbsd.pbi_uid == ownUID
            let isSuspended = taskInfo.pbsd.pbi_status == UInt32(SSTOP)

            readings.append(ProcessReading(
                pid: pid,
                name: rawName,
                cpuPercent: cpuPercent,
                memoryBytes: memBytes,
                bundlePath: bundlePath,
                canTerminate: canTerminate,
                parentPID: pid_t(taskInfo.pbsd.pbi_ppid),
                threads: taskInfo.ptinfo.pti_threadnum,
                isSuspended: isSuspended,
                executablePath: execPath
            ))
        }

        previousProcCPU = nextCPUTime
        previousProcTime = now

        let byCPU = readings.sorted { ($0.cpuPercent, $0.memoryBytes) > ($1.cpuPercent, $1.memoryBytes) }
        let byMemory = readings.sorted { ($0.memoryBytes, $0.cpuPercent) > ($1.memoryBytes, $1.cpuPercent) }
        let groups = SystemMath.groupProcesses(readings, guiAppPIDs: Set(runningApps.keys))
        return (Array(byCPU.prefix(8)), Array(byMemory.prefix(8)), Array(byCPU.prefix(150)), groups)
    }

    private static func processName(from bsd: proc_bsdinfo) -> String {
        withUnsafeBytes(of: bsd.pbi_name) { raw -> String in
            let bytes = raw.prefix { $0 != 0 }
            return String(decoding: bytes, as: UTF8.self)
        }
    }

    private func readUptime() -> TimeInterval {
        var tv = timeval()
        var size = MemoryLayout<timeval>.size
        guard sysctlbyname("kern.boottime", &tv, &size, nil, 0) == 0 else { return ProcessInfo.processInfo.systemUptime }
        let boot = TimeInterval(tv.tv_sec) + TimeInterval(tv.tv_usec) / 1_000_000
        return max(Date.now.timeIntervalSince1970 - boot, 0)
    }

    private static func sysctlInt(_ name: String) -> Int64? {
        var value: Int64 = 0
        var size = MemoryLayout<Int64>.size
        guard sysctlbyname(name, &value, &size, nil, 0) == 0 else { return nil }
        return value
    }
}

// MARK: - Observable System Monitor

/// Live system monitor feeding both the top menu bar hover panel and the
/// main window's Monitor pane. Adapts sampling cadence to what's visible so
/// it stays quiet when idle.
@MainActor
@Observable
final class SystemMonitor {
    static let shared = SystemMonitor()

    static let historyLimit = 60

    enum SampleCadence: String, CaseIterable, Identifiable {
        case fast = "1s"
        case normal = "1.5s"
        case relaxed = "3s"
        case slow = "5s"

        var id: Self { self }

        var duration: Duration {
            switch self {
            case .fast: .seconds(1)
            case .normal: .milliseconds(1500)
            case .relaxed: .seconds(3)
            case .slow: .seconds(5)
            }
        }
    }

    private(set) var snapshot: SystemSnapshot = .empty
    private(set) var cpuHistory: [Double] = []
    private(set) var memoryHistory: [Double] = []
    private(set) var netInHistory: [Double] = []
    private(set) var netOutHistory: [Double] = []
    private(set) var diskReadHistory: [Double] = []
    private(set) var diskWriteHistory: [Double] = []
    private(set) var cpuTempHistory: [Double] = []
    private(set) var fanRPMHistory: [Double] = []

    /// True while a privileged SMC fan control write is in flight.
    private(set) var isUpdatingFans = false
    /// Last non-cancelled fan control error, cleared on next attempt.
    private(set) var fanControlError: String?

    /// Persisted timeline points & spike log for the selected history window.
    private(set) var historyPoints: [MonitorHistoryPoint] = []
    private(set) var spikeEvents: [MonitorSpikeEvent] = []
    var historyRange: MonitorHistoryRange = .h1 {
        didSet {
            if oldValue != historyRange {
                Task { await refreshHistory() }
            }
        }
    }
    @ObservationIgnored let historyStore = MonitorHistoryStore()
    @ObservationIgnored private var historyRefreshCounter = 0
    @ObservationIgnored private var alertEngine = SystemAlertEngine()
    /// Load that has lasted, for Home. Changes only when an app joins or
    /// leaves it, not with every sample.
    private(set) var heavy = SustainedLoad.Heavy()
    @ObservationIgnored private var sustained = SustainedLoad()

    /// Pauses live sampling updates in detailed views so spikes can be inspected calmly.
    var isPaused = false {
        didSet {
            if !isPaused && oldValue {
                sampleNow()
            }
        }
    }

    /// Detailed refresh cadence in the System Monitor view.
    var sampleCadence: SampleCadence = .normal {
        didSet {
            if oldValue != sampleCadence { syncLoop(immediate: false) }
        }
    }

    /// Prevents macOS idle display/system sleep via IOKit power assertion.
    private(set) var keepAwake = false
    @ObservationIgnored private var sleepAssertionID: IOPMAssertionID = 0

    /// Cached processor brand string (e.g. "Apple M3 Pro").
    let chipName: String = {
        var size = 0
        guard sysctlbyname("machdep.cpu.brand_string", nil, &size, nil, 0) == 0, size > 1 else {
            return "Apple Silicon"
        }
        var buf = [CChar](repeating: 0, count: size)
        guard sysctlbyname("machdep.cpu.brand_string", &buf, &size, nil, 0) == 0 else {
            return "Apple Silicon"
        }
        return String(decoding: buf.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }()

    /// Number of active detailed viewers (hover panel, Monitor pane).
    /// When > 0, samples faster and includes full process lists.
    @ObservationIgnored private var detailedViewers = 0
    /// Whether the menu bar strip needs lightweight background polling (3 s).
    @ObservationIgnored private var menuBarActive = false
    /// Home is on screen: the same light polling, menu bar item or not.
    @ObservationIgnored private var homeViewers = 0
    @ObservationIgnored private var loopTask: Task<Void, Never>?
    @ObservationIgnored private let sampler = SystemSampler()

    func setKeepAwake(_ enabled: Bool) {
        guard enabled != keepAwake else { return }
        if enabled {
            var id: IOPMAssertionID = 0
            let result = IOPMAssertionCreateWithName(
                kIOPMAssertionTypePreventUserIdleDisplaySleep as CFString,
                IOPMAssertionLevel(kIOPMAssertionLevelOn),
                "Ballast Keep Awake" as CFString,
                &id
            )
            if result == kIOReturnSuccess {
                sleepAssertionID = id
                keepAwake = true
            }
        } else {
            if sleepAssertionID != 0 {
                IOPMAssertionRelease(sleepAssertionID)
                sleepAssertionID = 0
            }
            keepAwake = false
        }
    }

    func setFansAuto() {
        runFanCommand(.auto)
    }

    func setFan(_ index: Int, rpm: Int) {
        runFanCommand(.set(fanIndex: index, rpm: rpm))
    }

    func setAllFans(rpm: Int) {
        runFanCommand(.setAll(rpm: rpm))
    }

    func applyFanPreset(_ preset: FanPreset) {
        guard let first = snapshot.thermals.fans.first else { return }
        guard let target = preset.targetRPM(for: first) else {
            runFanCommand(.auto)
            return
        }
        runFanCommand(.setAll(rpm: target))
    }

    private func runFanCommand(_ command: FanController.Command) {
        guard !isUpdatingFans else { return }
        isUpdatingFans = true
        fanControlError = nil
        Task {
            do {
                try await Task.detached(priority: .userInitiated) {
                    try FanController.apply(command)
                }.value
                try? await Task.sleep(for: .milliseconds(350))
                await performSample(includeProcesses: detailedViewers > 0)
            } catch is CancellationError {
                // User cancelled Touch ID / admin prompt — stay quiet.
            } catch {
                fanControlError = error.localizedDescription
            }
            isUpdatingFans = false
        }
    }

    func suspendProcess(_ process: ProcessReading) {
        guard process.canTerminate else { return }
        kill(process.pid, SIGSTOP)
        Task {
            try? await Task.sleep(for: .milliseconds(250))
            await performSample(includeProcesses: true)
        }
    }

    func resumeProcess(_ process: ProcessReading) {
        guard process.canTerminate else { return }
        kill(process.pid, SIGCONT)
        Task {
            try? await Task.sleep(for: .milliseconds(250))
            await performSample(includeProcesses: true)
        }
    }

    func inspectProcess(_ process: ProcessReading) -> ProcessDetails {
        let pid = process.pid
        var pathBuf = [CChar](repeating: 0, count: Int(MAXPATHLEN) * 4)
        let pathLen = proc_pidpath(pid, &pathBuf, UInt32(pathBuf.count))
        let execPath: String? = pathLen > 0
            ? String(decoding: pathBuf.prefix(Int(pathLen)).map { UInt8(bitPattern: $0) }, as: UTF8.self)
            : process.executablePath

        let args = Self.readProcessArguments(pid: pid)

        let fdBytes = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, nil, 0)
        let openFDs: Int? = fdBytes > 0 ? Int(fdBytes) / MemoryLayout<proc_fdinfo>.stride : nil

        var taskInfo = proc_taskallinfo()
        let taskSize = Int32(MemoryLayout<proc_taskallinfo>.stride)
        var userSec: Double?
        var sysSec: Double?
        if proc_pidinfo(pid, PROC_PIDTASKALLINFO, 0, &taskInfo, taskSize) == taskSize {
            var tb = mach_timebase_info_data_t()
            mach_timebase_info(&tb)
            let numer = Double(max(tb.numer, 1))
            let denom = Double(max(tb.denom, 1))
            userSec = (Double(taskInfo.ptinfo.pti_total_user) * numer / denom) / 1_000_000_000.0
            sysSec = (Double(taskInfo.ptinfo.pti_total_system) * numer / denom) / 1_000_000_000.0
        }

        return ProcessDetails(
            process: process,
            executablePath: execPath,
            arguments: args,
            openFileDescriptors: openFDs,
            userCPUTimeSeconds: userSec,
            systemCPUTimeSeconds: sysSec
        )
    }

    private static func readProcessArguments(pid: pid_t) -> [String] {
        var argmax: Int32 = 0
        var argmaxSize = MemoryLayout<Int32>.size
        var mibMax: [Int32] = [CTL_KERN, KERN_ARGMAX]
        guard sysctl(&mibMax, 2, &argmax, &argmaxSize, nil, 0) == 0, argmax > 0 else { return [] }

        var buffer = [UInt8](repeating: 0, count: min(Int(argmax), 65_536))
        var size = buffer.count
        var mib: [Int32] = [CTL_KERN, KERN_PROCARGS2, pid]
        guard sysctl(&mib, 3, &buffer, &size, nil, 0) == 0, size > MemoryLayout<Int32>.size else { return [] }

        let argc = buffer.withUnsafeBytes { $0.load(as: Int32.self) }
        guard argc > 0 else { return [] }

        var idx = MemoryLayout<Int32>.size
        // Skip exec_path C-string
        while idx < size && buffer[idx] != 0 { idx += 1 }
        // Skip trailing NUL padding after exec_path
        while idx < size && buffer[idx] == 0 { idx += 1 }

        var args: [String] = []
        args.reserveCapacity(Int(min(argc, 64)))
        while idx < size && args.count < Int(min(argc, 64)) {
            let start = idx
            while idx < size && buffer[idx] != 0 { idx += 1 }
            if idx > start {
                args.append(String(decoding: buffer[start..<idx], as: UTF8.self))
            }
            idx += 1
        }
        return args
    }

    func diagnosticsSummary(model: AppModel) -> String {
        let s = snapshot
        let load = s.cpu.loadAverage.map { String(format: "%.2f", $0) }.joined(separator: ", ")
        var lines: [String] = [
            "Ballast System Snapshot (\(s.timestamp.formatted(date: .abbreviated, time: .standard)))",
            "Hardware: \(chipName) · \(s.cpu.coreCount) cores · \(RateText.memory(s.memory.total)) RAM",
            "CPU: \(s.cpu.percent)% (User \(Int((s.cpu.user * 100).rounded()))%, Sys \(Int((s.cpu.system * 100).rounded()))%) · Load: \(load)",
            "Memory: \(s.memory.percent)% (\(RateText.memory(s.memory.used)) / \(RateText.memory(s.memory.total))) · Pressure: \(s.memory.pressure.title) · Swap: \(RateText.memory(s.memory.swapUsed))",
            "Disk: \(model.freeBytes.bytes) free of \(model.totalBytes.bytes) · I/O R \(RateText.bytesPerSecond(s.diskIO.readBytesPerSec)) / W \(RateText.bytesPerSecond(s.diskIO.writeBytesPerSec))",
            "Network: \(s.network.interfaceName ?? "—") (\(s.network.ipAddress ?? "—")) · ↓ \(RateText.bytesPerSecond(s.network.downloadBytesPerSec)) / ↑ \(RateText.bytesPerSecond(s.network.uploadBytesPerSec))",
            "Thermal: \(s.thermalState.title) · Uptime: \(RateText.uptime(s.uptime))",
        ]
        if let cpuC = s.thermals.cpuTempC {
            var therm = String(format: "Temperatures: CPU %.1f °C", cpuC)
            if let gpuC = s.thermals.gpuTempC { therm += String(format: " · GPU %.1f °C", gpuC) }
            if let ssdC = s.thermals.ssdTempC { therm += String(format: " · SSD %.1f °C", ssdC) }
            lines.append(therm)
        }
        if !s.thermals.fans.isEmpty {
            let fanStr = s.thermals.fans.map {
                "\($0.name): \($0.actualRPM) RPM (\($0.isManual ? "Manual" : "Auto"))"
            }.joined(separator: " · ")
            lines.append("Fans: \(fanStr)")
        }
        if let b = s.battery {
            var bat = "Battery: \(b.percent)% (\(b.isCharging ? "Charging" : (b.isPluggedIn ? "Plugged in" : "On battery")))"
            if let health = b.healthPercent { bat += " · Health \(health)%" }
            if let cycles = b.cycleCount { bat += " · \(cycles) cycles" }
            if let w = b.watts { bat += String(format: " · %+.1f W", w) }
            lines.append(bat)
        }
        if !s.appGroups.isEmpty {
            lines.append("")
            lines.append("Top Apps:")
            for g in s.appGroups.prefix(10) {
                lines.append(String(format: "  - %@ (×%d): %.1f%% CPU · %@", g.name, g.processCount, g.cpuPercent, RateText.memory(g.memoryBytes)))
            }
        }
        return lines.joined(separator: "\n")
    }

    func setMenuBarActive(_ active: Bool) {
        guard menuBarActive != active else { return }
        menuBarActive = active
        syncLoop()
    }

    func beginHomeViewing() {
        homeViewers += 1
        syncLoop()
    }

    func endHomeViewing() {
        homeViewers = max(homeViewers - 1, 0)
        syncLoop()
    }

    func beginDetailedViewing() {
        detailedViewers += 1
        syncLoop(immediate: true)
        Task { await refreshHistory() }
    }

    func refreshHistory() async {
        let range = historyRange
        let store = historyStore
        let points = await store.points(in: range)
        let events = await store.events(in: range)
        historyPoints = points
        spikeEvents = events
    }

    func clearHistory() {
        Task {
            await historyStore.clearAll()
            historyPoints = []
            spikeEvents = []
        }
    }

    func endDetailedViewing() {
        detailedViewers = max(detailedViewers - 1, 0)
        syncLoop()
    }

    /// A monitor that shows given readings and measures nothing, for previews
    /// and snapshots.
    static func preview(_ snapshot: SystemSnapshot, cpu: [Double] = [], memory: [Double] = [],
                        down: [Double] = [], up: [Double] = []) -> SystemMonitor {
        let monitor = SystemMonitor()
        monitor.snapshot = snapshot
        monitor.cpuHistory = cpu
        monitor.memoryHistory = memory
        monitor.netInHistory = down
        monitor.netOutHistory = up
        monitor.diskReadHistory = down
        monitor.diskWriteHistory = up
        return monitor
    }

    /// Triggers an immediate sample (e.g. when the hover panel opens).
    func sampleNow() {
        Task { await performSample(includeProcesses: detailedViewers > 0) }
    }

    func terminateProcess(_ process: ProcessReading, force: Bool = false) {
        guard process.canTerminate else { return }
        if let app = NSRunningApplication(processIdentifier: process.pid) {
            if force { app.forceTerminate() } else { app.terminate() }
        } else {
            kill(process.pid, force ? SIGKILL : SIGTERM)
        }
        Task {
            try? await Task.sleep(for: .milliseconds(350))
            await performSample(includeProcesses: detailedViewers > 0)
        }
    }

    func terminateGroup(_ group: AppResourceGroup, force: Bool = false) {
        guard group.canTerminate else { return }
        if let bundlePath = group.bundlePath {
            let matching = NSWorkspace.shared.runningApplications.filter {
                $0.bundleURL?.path == bundlePath && $0.processIdentifier != getpid()
            }
            if !matching.isEmpty {
                for app in matching {
                    if force { app.forceTerminate() } else { app.terminate() }
                }
            } else {
                kill(group.primaryPID, force ? SIGKILL : SIGTERM)
            }
        } else {
            kill(group.primaryPID, force ? SIGKILL : SIGTERM)
        }
        Task {
            try? await Task.sleep(for: .milliseconds(350))
            await performSample(includeProcesses: true)
        }
    }

    private func syncLoop(immediate: Bool = false) {
        let shouldRun = detailedViewers > 0 || menuBarActive || homeViewers > 0
        if !shouldRun {
            loopTask?.cancel()
            loopTask = nil
            return
        }
        if immediate || loopTask == nil {
            loopTask?.cancel()
            loopTask = Task { [weak self] in
                guard let self else { return }
                var tickCount = 0
                while !Task.isCancelled {
                    let detailed = self.detailedViewers > 0
                    if !self.isPaused || !detailed {
                        // Even when the panel is closed, check culprits every ~6s
                        // so the menu bar icon alerts you immediately when an app spikes.
                        let sampleProcs = detailed || (tickCount % 2 == 0)
                        tickCount &+= 1
                        await self.performSample(includeProcesses: sampleProcs)
                    }
                    let interval: Duration = detailed ? self.sampleCadence.duration : .seconds(3)
                    try? await Task.sleep(for: interval)
                }
            }
        }
    }

    private func performSample(includeProcesses: Bool) async {
        let appMap: [pid_t: (name: String, bundlePath: String?)]
        if includeProcesses {
            var map: [pid_t: (name: String, bundlePath: String?)] = [:]
            for app in NSWorkspace.shared.runningApplications {
                let name = app.localizedName ?? app.bundleIdentifier ?? ""
                if !name.isEmpty {
                    map[app.processIdentifier] = (name, app.bundleURL?.path)
                }
            }
            appMap = map
        } else {
            appMap = [:]
        }

        let sampler = self.sampler
        let next = await sampler.sample(includeProcesses: includeProcesses, runningApps: appMap)

        // Preserve existing process lists during lightweight menu-bar-only ticks
        // unless we explicitly sampled processes.
        var merged = next
        if !includeProcesses {
            merged.topCPU = snapshot.topCPU
            merged.topMemory = snapshot.topMemory
            merged.allProcesses = snapshot.allProcesses
            merged.appGroups = snapshot.appGroups
            merged.culprits = snapshot.culprits
        }
        snapshot = merged
        appendHistory(next)
        if includeProcesses {
            let lasting = sustained.update(merged.culprits, pressure: merged.memory.pressure, at: merged.timestamp)
            if lasting != heavy { heavy = lasting }
        }

        let alerts = alertEngine.evaluate(snapshot: merged, preferences: Preferences.current)
        if !alerts.isEmpty {
            Task.detached(priority: .utility) {
                for alert in alerts {
                    Notify.post(title: alert.title, body: alert.body)
                }
            }
        }

        let store = historyStore
        Task.detached(priority: .utility) {
            await store.record(merged)
        }
        if detailedViewers > 0 {
            historyRefreshCounter &+= 1
            if historyRefreshCounter % 10 == 1 {
                Task { await self.refreshHistory() }
            }
        }
    }

    private func appendHistory(_ s: SystemSnapshot) {
        Self.push(s.cpu.total, into: &cpuHistory)
        Self.push(s.memory.usedFraction, into: &memoryHistory)
        Self.push(s.network.downloadBytesPerSec, into: &netInHistory)
        Self.push(s.network.uploadBytesPerSec, into: &netOutHistory)
        Self.push(s.diskIO.readBytesPerSec, into: &diskReadHistory)
        Self.push(s.diskIO.writeBytesPerSec, into: &diskWriteHistory)
        if let cpuC = s.thermals.cpuTempC {
            Self.push(cpuC, into: &cpuTempHistory)
        }
        if let rpm = s.thermals.maxFanRPM {
            Self.push(Double(rpm), into: &fanRPMHistory)
        }
    }

    private static func push(_ value: Double, into array: inout [Double]) {
        array.append(value)
        if array.count > historyLimit {
            array.removeFirst(array.count - historyLimit)
        }
    }
}

// MARK: - Sustained System Alert Engine (Anti-Spam Notifications)

struct SystemAlert: Equatable, Sendable {
    enum Category: Hashable, Sendable {
        case cpu, memory, thermal
    }
    let category: Category
    let title: String
    let body: String
}

/// Evaluates live snapshots for sustained high CPU, memory pressure, or overheating
/// and emits rate-limited notifications naming the top culprit app.
struct SystemAlertEngine {
    static let requiredStreak = 3
    static let defaultCooldown: TimeInterval = 15 * 60

    private var cpuStreak = 0
    private var memStreak = 0
    private var tempStreak = 0
    private var lastFired: [SystemAlert.Category: Date] = [:]

    mutating func evaluate(
        snapshot: SystemSnapshot,
        preferences: Preferences,
        now: Date = .now,
        cooldown: TimeInterval = SystemAlertEngine.defaultCooldown
    ) -> [SystemAlert] {
        var alerts: [SystemAlert] = []

        // 1. Sustained High CPU
        if preferences.highCPUAlert && snapshot.cpu.percent >= preferences.highCPUThreshold {
            cpuStreak += 1
            if cpuStreak >= Self.requiredStreak, canFire(.cpu, now: now, cooldown: cooldown) {
                lastFired[.cpu] = now
                let culprit = snapshot.culprits.first?.group ?? snapshot.appGroups.first
                let detail = culprit.map {
                    "\($0.name) is using \(Int($0.cpuPercent.rounded()))% CPU."
                } ?? "Check Performance to see which app is spiking."
                alerts.append(SystemAlert(
                    category: .cpu,
                    title: "High CPU usage (\(snapshot.cpu.percent)%)",
                    body: detail
                ))
            }
        } else {
            cpuStreak = 0
        }

        // 2. Sustained High Memory / Critical Pressure
        let memHigh = snapshot.memory.pressure == .critical
            || (snapshot.memory.total > 0 && snapshot.memory.percent >= preferences.highMemoryThreshold)
        if preferences.highMemoryAlert && memHigh {
            memStreak += 1
            if memStreak >= Self.requiredStreak, canFire(.memory, now: now, cooldown: cooldown) {
                lastFired[.memory] = now
                let topMem = snapshot.appGroups.max(by: { $0.memoryBytes < $1.memoryBytes })
                let detail = topMem.map {
                    "\($0.name) is using \(RateText.memory($0.memoryBytes)) · Pressure: \(snapshot.memory.pressure.title)."
                } ?? "\(RateText.memory(snapshot.memory.used)) used of \(RateText.memory(snapshot.memory.total))."
                alerts.append(SystemAlert(
                    category: .memory,
                    title: "High memory usage (\(snapshot.memory.percent)%)",
                    body: detail
                ))
            }
        } else {
            memStreak = 0
        }

        // 3. Sustained High CPU Temperature / Thermal Throttling
        let cpuTemp = snapshot.thermals.cpuTempC
        let tempHigh = snapshot.thermalState == .critical
            || (cpuTemp.map { $0 >= Double(preferences.highTempThresholdC) } ?? false)
        if preferences.highTempAlert && tempHigh {
            tempStreak += 1
            if tempStreak >= Self.requiredStreak, canFire(.thermal, now: now, cooldown: cooldown) {
                lastFired[.thermal] = now
                let tempLabel = cpuTemp.map { String(format: "%.0f°C", $0) } ?? snapshot.thermalState.title
                let fanNote = snapshot.thermals.maxFanRPM.map { "Fans at \($0.formatted()) RPM" }
                let topApp = snapshot.appGroups.first.map { "Top app: \($0.name)" }
                let body = [fanNote, topApp].compactMap { $0 }.joined(separator: " · ")
                alerts.append(SystemAlert(
                    category: .thermal,
                    title: "Mac running hot (\(tempLabel))",
                    body: body.isEmpty ? "Thermal state is \(snapshot.thermalState.title)." : body
                ))
            }
        } else {
            tempStreak = 0
        }

        return alerts
    }

    private func canFire(_ category: SystemAlert.Category, now: Date, cooldown: TimeInterval) -> Bool {
        guard let last = lastFired[category] else { return true }
        return now.timeIntervalSince(last) >= cooldown
    }
}
