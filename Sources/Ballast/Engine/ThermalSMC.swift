import Darwin
import Foundation
import IOKit

// MARK: - Thermal & Fan Models

enum ThermalSensorGroup: String, CaseIterable, Identifiable, Sendable {
    case cpu = "CPU"
    case gpu = "GPU"
    case storage = "Storage"
    case battery = "Battery"
    case system = "Enclosure & Power"

    var id: Self { self }
}

struct ThermalSensorReading: Identifiable, Sendable, Equatable {
    let key: String
    let label: String
    let group: ThermalSensorGroup
    let celsius: Double

    var id: String { key }
}

struct FanReading: Identifiable, Sendable, Equatable {
    let index: Int
    let name: String
    let actualRPM: Int
    let minRPM: Int
    let maxRPM: Int
    let targetRPM: Int
    let isManual: Bool

    var id: Int { index }

    /// Normalized 0...1 fill fraction across the fan's operating band.
    var fraction: Double {
        guard maxRPM > 0 else { return 0 }
        if actualRPM < 50 { return 0 }
        let span = max(maxRPM - minRPM, 1)
        return min(max(Double(actualRPM - minRPM) / Double(span), 0.04), 1.0)
    }

    var percent: Int {
        guard maxRPM > 0 else { return 0 }
        if actualRPM < 50 { return 0 }
        return min(max(Int((Double(actualRPM) / Double(maxRPM) * 100.0).rounded()), 1), 100)
    }
}

struct ThermalSnapshot: Sendable, Equatable {
    var sensors: [ThermalSensorReading]
    var fans: [FanReading]

    var cpuTempC: Double? {
        let cpu = sensors.filter { $0.group == .cpu }.map(\.celsius)
        guard !cpu.isEmpty else { return nil }
        return cpu.max()
    }

    var cpuAverageC: Double? {
        let cpu = sensors.filter { $0.group == .cpu }.map(\.celsius)
        guard !cpu.isEmpty else { return nil }
        return cpu.reduce(0, +) / Double(cpu.count)
    }

    var gpuTempC: Double? {
        let gpu = sensors.filter { $0.group == .gpu }.map(\.celsius)
        guard !gpu.isEmpty else { return nil }
        return gpu.max()
    }

    var ssdTempC: Double? {
        sensors.first(where: { $0.group == .storage })?.celsius
    }

    var batteryTempC: Double? {
        sensors.first(where: { $0.group == .battery })?.celsius
    }

    var enclosureTempC: Double? {
        sensors.first(where: { $0.group == .system })?.celsius
    }

    var maxFanRPM: Int? {
        fans.map(\.actualRPM).max()
    }

    var anyManualFan: Bool {
        fans.contains(where: \.isManual)
    }

    static let empty = ThermalSnapshot(sensors: [], fans: [])
}

enum FanPreset: String, CaseIterable, Identifiable, Sendable {
    case auto = "Auto"
    case quiet = "Quiet"
    case balanced = "Balanced"
    case cool = "Cool"
    case fullBlast = "Full Blast"

    var id: Self { self }

    var symbol: String {
        switch self {
        case .auto: "sparkles"
        case .quiet: "wind"
        case .balanced: "fan"
        case .cool: "snowflake"
        case .fullBlast: "flame"
        }
    }

    /// Fraction between `minRPM` and `maxRPM` (nil = hardware Auto).
    var bandFraction: Double? {
        switch self {
        case .auto: nil
        case .quiet: 0.25
        case .balanced: 0.55
        case .cool: 0.80
        case .fullBlast: 1.0
        }
    }

    func targetRPM(for fan: FanReading) -> Int? {
        guard let frac = bandFraction else { return nil }
        let span = max(fan.maxRPM - fan.minRPM, 0)
        return fan.minRPM + Int((Double(span) * frac).rounded())
    }
}

// MARK: - Low-Level AppleSMC Client (Exact 80-byte C Struct Layout)

/// Direct IOKit client for macOS `AppleSMC`. Reads work unprivileged on both
/// Apple Silicon and Intel Macs; SMC writes require root privileges (handled
/// via `FanController` launching `Ballast --fan-control …`).
final class SMCClient {
    enum SMCError: LocalizedError {
        case serviceUnavailable
        case openFailed(kern_return_t)
        case notPrivileged
        case keyNotFound(String)
        case writeFailed(String, kern_return_t, UInt8)

        var errorDescription: String? {
            switch self {
            case .serviceUnavailable: "AppleSMC service is unavailable on this Mac."
            case .openFailed(let kr): "Couldn't open AppleSMC (error \(kr))."
            case .notPrivileged: "Administrator privileges are required to change fan speed."
            case .keyNotFound(let k): "SMC key '\(k)' is not available on this Mac."
            case .writeFailed(let k, let kr, let res): "Couldn't write SMC key '\(k)' (kr=\(kr), status=\(res))."
            }
        }
    }

    // Exact 80-byte `SMCKeyData_t` kernel struct layout matching AppleSMC.kext.
    // Offsets: key=0, vers=4..11, pLimit=12..27, keyInfo=28..39, result=40,
    // status=41, data8=42, data32=44, bytes=48..79.
    private struct SMCKeyData {
        var key: UInt32 = 0
        var versMajor: UInt8 = 0
        var versMinor: UInt8 = 0
        var versBuild: UInt8 = 0
        var versReserved: UInt8 = 0
        var versRelease: UInt16 = 0
        var pLimitVersion: UInt16 = 0
        var pLimitLength: UInt16 = 0
        var pLimitPad: UInt16 = 0
        var cpuPLimit: UInt32 = 0
        var gpuPLimit: UInt32 = 0
        var memPLimit: UInt32 = 0
        var keyInfoDataSize: UInt32 = 0
        var keyInfoDataType: UInt32 = 0
        var keyInfoDataAttributes: UInt8 = 0
        var keyInfoPad0: UInt8 = 0
        var keyInfoPad1: UInt8 = 0
        var keyInfoPad2: UInt8 = 0
        var result: UInt8 = 0
        var status: UInt8 = 0
        var data8: UInt8 = 0
        var pad3: UInt8 = 0
        var data32: UInt32 = 0
        var bytes: (
            UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8,
            UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8,
            UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8,
            UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8
        ) = (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
    }

    private struct RawValue {
        let dataType: String
        let dataSize: UInt32
        let bytes: [UInt8]
    }

    private static let selectorIndex: UInt32 = 2
    private static let cmdReadKey: UInt8 = 5
    private static let cmdWriteKey: UInt8 = 6
    private static let cmdGetKeyInfo: UInt8 = 9

    private var connection: io_connect_t = 0
    private var keyInfoCache: [UInt32: (size: UInt32, type: UInt32)] = [:]
    /// Cached subset of temperature keys verified to exist on this hardware.
    private var discoveredTempSensors: [(key: String, label: String, group: ThermalSensorGroup)]?

    /// Broad catalog covering M1, M2, M3, M4, and Intel MacBooks/Mac Studios/iMacs.
    private static let knownTempSensors: [(key: String, label: String, group: ThermalSensorGroup)] = [
        // Apple Silicon CPU Performance Cores (M1 / M2 / M3 / M4)
        ("Tp01", "CPU P-Core 1", .cpu),
        ("Tp05", "CPU P-Core 2", .cpu),
        ("Tp09", "CPU P-Core 3", .cpu),
        ("Tp0D", "CPU P-Core 4", .cpu),
        ("Tp0b", "CPU P-Core 5", .cpu),
        ("Tp0f", "CPU P-Core 6", .cpu),
        ("Tp0j", "CPU P-Core 7", .cpu),
        ("Tp0n", "CPU P-Core 8", .cpu),
        ("Tp0r", "CPU P-Core 9", .cpu),
        ("Tp0v", "CPU P-Core 10", .cpu),
        ("Tp0z", "CPU P-Core 11", .cpu),
        ("Tp0~", "CPU P-Core 12", .cpu),
        ("Tp0H", "CPU P-Core Cluster A", .cpu),
        ("Tp0L", "CPU P-Core Cluster B", .cpu),
        ("Tp0P", "CPU P-Core Cluster C", .cpu),
        ("Tp0T", "CPU P-Core Cluster D", .cpu),
        ("Tp0X", "CPU P-Core Cluster E", .cpu),
        // Apple Silicon CPU Efficiency Cores
        ("Te04", "CPU E-Core 1", .cpu),
        ("Te05", "CPU E-Core 1", .cpu),
        ("Te09", "CPU E-Core 2", .cpu),
        ("Te0H", "CPU E-Core 3", .cpu),
        ("Te0L", "CPU E-Core 4", .cpu),
        ("Te0P", "CPU E-Core Cluster A", .cpu),
        ("Te0S", "CPU E-Core Cluster B", .cpu),
        ("Te0T", "CPU E-Core Cluster C", .cpu),
        // Intel CPU fallbacks
        ("TC0P", "CPU Proximity", .cpu),
        ("TC0D", "CPU Die", .cpu),
        ("TC0E", "CPU Core Avg", .cpu),
        ("TC0F", "CPU Core Peak", .cpu),
        // Apple Silicon & Intel GPU
        ("Tg05", "GPU Cluster 1", .gpu),
        ("Tg0D", "GPU Cluster 2", .gpu),
        ("Tg0L", "GPU Cluster 3", .gpu),
        ("Tg0T", "GPU Cluster 4", .gpu),
        ("Tg0f", "GPU Core 1", .gpu),
        ("Tg0j", "GPU Core 2", .gpu),
        ("Tg04", "GPU Core 3", .gpu),
        ("Tg0d", "GPU Core 4", .gpu),
        ("Tg0g", "GPU Core 5", .gpu),
        ("Tg0k", "GPU Core 6", .gpu),
        ("TG0P", "GPU Proximity", .gpu),
        ("TG0D", "GPU Die", .gpu),
        // Storage / NAND SSD
        ("TH0a", "NAND SSD 1", .storage),
        ("TH0b", "NAND SSD 2", .storage),
        ("TH0x", "NAND SSD", .storage),
        ("TH0A", "SSD A", .storage),
        ("TH0B", "SSD B", .storage),
        // Battery
        ("TB0T", "Battery", .battery),
        ("TB1T", "Battery Sensor 1", .battery),
        ("TB2T", "Battery Sensor 2", .battery),
        // Enclosure / Palm Rest / Airflow / Power Supply
        ("Ts0P", "Palm Rest", .system),
        ("Ts1P", "Trackpad / Left Rest", .system),
        ("Ts0S", "Chassis Sensor", .system),
        ("TaLP", "Airflow Left", .system),
        ("TaRF", "Airflow Right", .system),
        ("Tw0P", "Wireless / Airport", .system),
        ("TD0P", "DC-In Power", .system),
        ("TPCD", "Platform Hub", .system),
        ("TA0P", "Ambient", .system),
    ]

    init() throws {
        assert(MemoryLayout<SMCKeyData>.size == 80)
        let service = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleSMC"))
        guard service != 0 else { throw SMCError.serviceUnavailable }
        defer { IOObjectRelease(service) }
        var conn: io_connect_t = 0
        let kr = IOServiceOpen(service, mach_task_self_, 0, &conn)
        guard kr == kIOReturnSuccess else { throw SMCError.openFailed(kr) }
        connection = conn
    }

    deinit {
        if connection != 0 {
            IOServiceClose(connection)
            connection = 0
        }
    }

    func readSnapshot() -> ThermalSnapshot {
        let sensors = readTemperatures()
        let fans = readFans()
        return ThermalSnapshot(sensors: sensors, fans: fans)
    }

    // MARK: Temperatures

    func readTemperatures() -> [ThermalSensorReading] {
        let candidates: [(key: String, label: String, group: ThermalSensorGroup)]
        if let cached = discoveredTempSensors {
            candidates = cached
        } else {
            var found: [(key: String, label: String, group: ThermalSensorGroup)] = []
            for entry in Self.knownTempSensors {
                if let temp = readCelsius(entry.key), temp >= 5.0 && temp <= 125.0 {
                    found.append(entry)
                }
            }
            discoveredTempSensors = found
            candidates = found
        }

        var readings: [ThermalSensorReading] = []
        readings.reserveCapacity(candidates.count)
        for entry in candidates {
            if let temp = readCelsius(entry.key), temp >= 5.0 && temp <= 125.0 {
                readings.append(ThermalSensorReading(
                    key: entry.key,
                    label: entry.label,
                    group: entry.group,
                    celsius: temp
                ))
            }
        }
        return readings
    }

    // MARK: Fans

    func readFans() -> [FanReading] {
        guard let count = readUInt8("FNum"), count > 0, count <= 8 else { return [] }
        let forceMask = readUInt16("FS! ") ?? 0
        var fans: [FanReading] = []
        for idx in 0..<Int(count) {
            let actual = Int((readNumeric("F\(idx)Ac") ?? 0).rounded())
            let minRPM = Int((readNumeric("F\(idx)Mn") ?? 0).rounded())
            let maxRPM = Int((readNumeric("F\(idx)Mx") ?? 0).rounded())
            let target = Int((readNumeric("F\(idx)Tg") ?? Double(actual)).rounded())
            let modeByte = readUInt8("F\(idx)Md")
            let isManual: Bool
            if let modeByte {
                isManual = modeByte != 0
            } else {
                isManual = (forceMask & (1 << idx)) != 0
            }
            let name: String
            if count == 1 {
                name = "System Fan"
            } else if count == 2 {
                name = idx == 0 ? "Left Fan" : "Right Fan"
            } else {
                name = "Fan \(idx + 1)"
            }
            fans.append(FanReading(
                index: idx,
                name: name,
                actualRPM: max(actual, 0),
                minRPM: max(minRPM, 0),
                maxRPM: max(maxRPM, 1),
                targetRPM: max(target, 0),
                isManual: isManual
            ))
        }
        return fans
    }

    // MARK: Privileged Fan Writes

    /// Returns all fans to hardware-managed Automatic mode.
    func setAllFansAuto() throws {
        let count = Int(readUInt8("FNum") ?? 0)
        guard count > 0 else { return }

        // Release Apple Silicon thermalmonitord override if supported.
        if keyInfo(for: "Ftst") != nil {
            try? writeUInt8("Ftst", value: 0)
        }
        if keyInfo(for: "FS! ") != nil {
            try writeUInt16("FS! ", value: 0)
        }
        for idx in 0..<count {
            if keyInfo(for: "F\(idx)Md") != nil {
                try writeUInt8("F\(idx)Md", value: 0)
            }
        }
    }

    /// Sets a single fan to manual mode at `rpm` (clamped safely to `[minRPM, maxRPM]`).
    func setFan(index: Int, targetRPM rpm: Int) throws {
        let fans = readFans()
        guard index >= 0, index < fans.count else { throw SMCError.keyNotFound("F\(index)Tg") }
        let fan = fans[index]
        let clamped = min(max(rpm, fan.minRPM), fan.maxRPM)

        // Unlock fan control on Apple Silicon models that expose `Ftst`.
        if keyInfo(for: "Ftst") != nil {
            try? writeUInt8("Ftst", value: 1)
        }

        if keyInfo(for: "F\(index)Md") != nil {
            try writeUInt8("F\(index)Md", value: 1)
        } else if keyInfo(for: "FS! ") != nil {
            let current = readUInt16("FS! ") ?? 0
            try writeUInt16("FS! ", value: current | UInt16(1 << index))
        }

        try writeFanRPM("F\(index)Tg", rpm: Double(clamped))
    }

    /// Sets all fans to manual mode at `rpm` (each clamped to its own `[minRPM, maxRPM]`).
    func setAllFans(targetRPM rpm: Int) throws {
        let fans = readFans()
        for fan in fans {
            try setFan(index: fan.index, targetRPM: rpm)
        }
    }

    // MARK: Typed Read/Write Primitives

    static func fourCC(_ s: String) -> UInt32 {
        s.utf8.prefix(4).reduce(0) { ($0 << 8) | UInt32($1) }
    }

    static func fromFourCC(_ value: UInt32) -> String {
        let bytes: [UInt8] = [
            UInt8((value >> 24) & 0xFF),
            UInt8((value >> 16) & 0xFF),
            UInt8((value >> 8) & 0xFF),
            UInt8(value & 0xFF),
        ]
        return String(bytes: bytes, encoding: .ascii) ?? "????"
    }

    private func keyInfo(for key: String) -> (size: UInt32, type: UInt32)? {
        let code = Self.fourCC(key)
        if let cached = keyInfoCache[code] { return cached }
        var input = SMCKeyData()
        var output = SMCKeyData()
        input.key = code
        input.data8 = Self.cmdGetKeyInfo
        var outSize = MemoryLayout<SMCKeyData>.size
        let kr = IOConnectCallStructMethod(
            connection, Self.selectorIndex,
            &input, MemoryLayout<SMCKeyData>.size,
            &output, &outSize
        )
        guard kr == kIOReturnSuccess, output.result == 0,
              output.keyInfoDataSize > 0, output.keyInfoDataSize <= 32 else { return nil }
        let info = (size: output.keyInfoDataSize, type: output.keyInfoDataType)
        keyInfoCache[code] = info
        return info
    }

    private func readRaw(_ key: String) -> RawValue? {
        guard let info = keyInfo(for: key) else { return nil }
        var input = SMCKeyData()
        var output = SMCKeyData()
        input.key = Self.fourCC(key)
        input.keyInfoDataSize = info.size
        input.data8 = Self.cmdReadKey
        var outSize = MemoryLayout<SMCKeyData>.size
        let kr = IOConnectCallStructMethod(
            connection, Self.selectorIndex,
            &input, MemoryLayout<SMCKeyData>.size,
            &output, &outSize
        )
        guard kr == kIOReturnSuccess, output.result == 0 else { return nil }
        let bytes = withUnsafeBytes(of: &output.bytes) { Array($0.prefix(Int(info.size))) }
        return RawValue(dataType: Self.fromFourCC(info.type), dataSize: info.size, bytes: bytes)
    }

    private func writeRaw(_ key: String, bytes: [UInt8]) throws {
        guard let info = keyInfo(for: key) else { throw SMCError.keyNotFound(key) }
        var input = SMCKeyData()
        var output = SMCKeyData()
        input.key = Self.fourCC(key)
        input.keyInfoDataSize = info.size
        input.keyInfoDataType = info.type
        input.data8 = Self.cmdWriteKey
        withUnsafeMutableBytes(of: &input.bytes) { dst in
            for i in 0..<min(bytes.count, Int(info.size), dst.count) {
                dst[i] = bytes[i]
            }
        }
        var outSize = MemoryLayout<SMCKeyData>.size
        let kr = IOConnectCallStructMethod(
            connection, Self.selectorIndex,
            &input, MemoryLayout<SMCKeyData>.size,
            &output, &outSize
        )
        if kr == kIOReturnNotPrivileged { throw SMCError.notPrivileged }
        guard kr == kIOReturnSuccess, output.result == 0 else {
            throw SMCError.writeFailed(key, kr, output.result)
        }
    }

    private func readUInt8(_ key: String) -> UInt8? {
        guard let raw = readRaw(key), raw.bytes.count >= 1 else { return nil }
        return raw.bytes[0]
    }

    private func readUInt16(_ key: String) -> UInt16? {
        guard let raw = readRaw(key), raw.bytes.count >= 2 else { return nil }
        return (UInt16(raw.bytes[0]) << 8) | UInt16(raw.bytes[1])
    }

    private func readNumeric(_ key: String) -> Double? {
        guard let raw = readRaw(key) else { return nil }
        return Self.decodeNumeric(type: raw.dataType, bytes: raw.bytes)
    }

    private func readCelsius(_ key: String) -> Double? {
        readNumeric(key)
    }

    private func writeUInt8(_ key: String, value: UInt8) throws {
        try writeRaw(key, bytes: [value])
    }

    private func writeUInt16(_ key: String, value: UInt16) throws {
        try writeRaw(key, bytes: [UInt8((value >> 8) & 0xFF), UInt8(value & 0xFF)])
    }

    private func writeFanRPM(_ key: String, rpm: Double) throws {
        guard let info = keyInfo(for: key) else { throw SMCError.keyNotFound(key) }
        let type = Self.fromFourCC(info.type)
        let encoded = Self.encodeFanRPM(rpm, dataType: type)
        try writeRaw(key, bytes: encoded)
    }

    /// Decodes SMC numeric types (`flt `, `fpe2`, `sp78`, `ui8 `, `ui16`).
    static func decodeNumeric(type: String, bytes: [UInt8]) -> Double? {
        switch type {
        case "flt ":
            guard bytes.count >= 4 else { return nil }
            let val = bytes.withUnsafeBytes { $0.load(as: Float.self) }
            return val.isFinite ? Double(val) : nil
        case "fpe2":
            guard bytes.count >= 2 else { return nil }
            let raw = (UInt16(bytes[0]) << 8) | UInt16(bytes[1])
            return Double(raw) / 4.0
        case "sp78":
            guard bytes.count >= 2 else { return nil }
            let raw = Int16(bitPattern: (UInt16(bytes[0]) << 8) | UInt16(bytes[1]))
            return Double(raw) / 256.0
        case "ui8 ":
            guard bytes.count >= 1 else { return nil }
            return Double(bytes[0])
        case "ui16":
            guard bytes.count >= 2 else { return nil }
            return Double((UInt16(bytes[0]) << 8) | UInt16(bytes[1]))
        default:
            return nil
        }
    }

    /// Encodes a target fan RPM into the SMC key's native binary representation.
    static func encodeFanRPM(_ rpm: Double, dataType: String) -> [UInt8] {
        switch dataType {
        case "flt ":
            var f = Float(rpm)
            return withUnsafeBytes(of: &f) { Array($0) }
        case "fpe2":
            let clamped = UInt16(min(max(rpm * 4.0, 0), Double(UInt16.max)).rounded())
            return [UInt8((clamped >> 8) & 0xFF), UInt8(clamped & 0xFF)]
        default:
            var f = Float(rpm)
            return withUnsafeBytes(of: &f) { Array($0) }
        }
    }
}

// MARK: - Privileged Fan Control Bridge (`Ballast --fan-control …`)

enum FanController {
    static let flag = "--fan-control"

    enum Command: Equatable, Sendable {
        case auto
        case set(fanIndex: Int, rpm: Int)
        case setAll(rpm: Int)

        var cliArguments: [String] {
            switch self {
            case .auto: ["auto"]
            case .set(let idx, let rpm): ["set", String(idx), String(rpm)]
            case .setAll(let rpm): ["set-all", String(rpm)]
            }
        }

        init?(arguments: [String]) {
            guard let verb = arguments.first else { return nil }
            switch verb {
            case "auto":
                self = .auto
            case "set":
                guard arguments.count == 3,
                      let idx = Int(arguments[1]),
                      let rpm = Int(arguments[2]) else { return nil }
                self = .set(fanIndex: idx, rpm: rpm)
            case "set-all":
                guard arguments.count == 2,
                      let rpm = Int(arguments[1]) else { return nil }
                self = .setAll(rpm: rpm)
            default:
                return nil
            }
        }
    }

    struct Failed: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    /// Privileged entry point: `Ballast --fan-control auto | set <idx> <rpm> | set-all <rpm>`.
    static func main(arguments: [String]) -> Int32 {
        guard let command = Command(arguments: arguments) else {
            FileHandle.standardError.write(Data("Invalid fan-control arguments\n".utf8))
            return 2
        }
        do {
            let smc = try SMCClient()
            switch command {
            case .auto:
                try smc.setAllFansAuto()
            case .set(let idx, let rpm):
                try smc.setFan(index: idx, targetRPM: rpm)
            case .setAll(let rpm):
                try smc.setAllFans(targetRPM: rpm)
            }
            return 0
        } catch {
            FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
            return 1
        }
    }

    /// Applies a fan control command, trying direct SMC write first and falling
    /// back to macOS administrator authorization via `osascript` if needed.
    static func apply(_ command: Command) throws {
        // Attempt direct write first (succeeds if already running as root).
        if let smc = try? SMCClient() {
            do {
                switch command {
                case .auto: try smc.setAllFansAuto()
                case .set(let idx, let rpm): try smc.setFan(index: idx, targetRPM: rpm)
                case .setAll(let rpm): try smc.setAllFans(targetRPM: rpm)
                }
                return
            } catch SMCClient.SMCError.notPrivileged {
                // Expected as standard user; elevate via macOS admin prompt below.
            }
        }

        guard let executable = Bundle.main.executablePath else {
            throw Failed(message: "Can't locate Ballast binary for fan control.")
        }
        let quotedArgs = ([executable, flag] + command.cliArguments).map(shellQuoted).joined(separator: " ")
        let script = "do shell script \"\(appleScriptEscaped(quotedArgs))\" with administrator privileges"

        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        process.arguments = ["-e", script]
        let stderrPipe = Pipe()
        process.standardError = stderrPipe
        try process.run()
        process.waitUntilExit()

        guard process.terminationStatus == 0 else {
            let errText = String(data: stderrPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
            if errText.contains("-128") || errText.localizedCaseInsensitiveContains("User canceled") {
                throw CancellationError()
            }
            let cleaned = errText.trimmingCharacters(in: .whitespacesAndNewlines)
            throw Failed(message: cleaned.isEmpty ? "Fan speed update failed." : cleaned)
        }
    }

    private static func shellQuoted(_ text: String) -> String {
        "'" + text.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }

    private static func appleScriptEscaped(_ text: String) -> String {
        text.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
    }
}
