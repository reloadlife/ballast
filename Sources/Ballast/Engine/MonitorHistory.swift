import Foundation
import SQLite3

// MARK: - History Models

/// One persisted point-in-time telemetry sample stored in `monitor-history.sqlite`.
struct MonitorHistoryPoint: Identifiable, Sendable, Equatable {
    let timestamp: Date
    let cpuTotal: Double
    let cpuUser: Double
    let cpuSystem: Double
    let memoryFraction: Double
    let memoryUsedBytes: UInt64
    let swapUsedBytes: UInt64
    let memoryPressure: MemoryPressureLevel
    let netInBytesPerSec: Double
    let netOutBytesPerSec: Double
    let diskReadBytesPerSec: Double
    let diskWriteBytesPerSec: Double
    let batteryPercent: Int?
    let batteryWatts: Double?
    let thermalState: ThermalLevel
    let load1: Double
    /// Top app or culprit name at the time of the sample (for spike attribution).
    let topApp: String?
    /// Peak CPU sensor temperature in °C from AppleSMC, if available.
    var cpuTempC: Double? = nil
    /// Highest active fan RPM from AppleSMC, if available.
    var fanRPM: Int? = nil

    var id: TimeInterval { timestamp.timeIntervalSince1970 }
}

/// A notable spike or culprit incident logged for post-hoc review.
struct MonitorSpikeEvent: Identifiable, Sendable, Equatable {
    let id: Int64
    let timestamp: Date
    let appName: String
    let summary: String
    let severity: SystemCulprit.Severity
    let cpuPercent: Double
    let memoryBytes: UInt64
}

/// Time windows supported by the System Monitor History view.
enum MonitorHistoryRange: String, CaseIterable, Identifiable, Sendable {
    case m15 = "15m"
    case h1 = "1h"
    case h6 = "6h"
    case h24 = "24h"
    case d7 = "7d"

    var id: Self { self }

    var seconds: TimeInterval {
        switch self {
        case .m15: 15 * 60
        case .h1: 60 * 60
        case .h6: 6 * 60 * 60
        case .h24: 24 * 60 * 60
        case .d7: 7 * 24 * 60 * 60
        }
    }

    var title: String { rawValue }
}

// MARK: - Persistent SQLite Store

/// Persists live system telemetry samples and culprit spike incidents in
/// `monitor-history.sqlite` beside Ballast's index. Uses WAL + in-memory
/// temp store via `IndexDB(mode: .store)`, downsamples cleanly for long
/// windows, and prunes old rows automatically.
actor MonitorHistoryStore {
    static let sampleRetentionSeconds: TimeInterval = 7 * 24 * 60 * 60
    static let eventRetentionSeconds: TimeInterval = 14 * 24 * 60 * 60
    /// Minimum seconds between persisted samples so disk churn stays tiny.
    static let persistInterval: TimeInterval = 15
    /// Deduplication window per app name for spike event logging.
    static let eventCooldown: TimeInterval = 60

    private let path: String
    private var db: IndexDB?
    private var lastSampleTimestamp: TimeInterval = 0
    private var lastPruneTimestamp: TimeInterval = 0
    private var lastEventByApp: [String: TimeInterval] = [:]

    init(path: String = Paths.monitorHistory) {
        self.path = path
    }

    private func openIfNeeded() -> IndexDB? {
        if let db { return db }
        do {
            try FileManager.default.createDirectory(
                atPath: (path as NSString).deletingLastPathComponent,
                withIntermediateDirectories: true
            )
            let opened = try IndexDB(path: path, mode: .store)
            try opened.exec("""
                CREATE TABLE IF NOT EXISTS samples(
                    ts INTEGER PRIMARY KEY,
                    cpu REAL NOT NULL,
                    cpu_user REAL NOT NULL,
                    cpu_sys REAL NOT NULL,
                    mem_frac REAL NOT NULL,
                    mem_used INTEGER NOT NULL,
                    swap_used INTEGER NOT NULL,
                    pressure INTEGER NOT NULL,
                    net_in REAL NOT NULL,
                    net_out REAL NOT NULL,
                    disk_read REAL NOT NULL,
                    disk_write REAL NOT NULL,
                    battery_pct INTEGER NOT NULL,
                    battery_watts REAL,
                    thermal INTEGER NOT NULL,
                    load1 REAL NOT NULL,
                    top_app TEXT,
                    cpu_temp REAL,
                    fan_rpm INTEGER
                );
                CREATE TABLE IF NOT EXISTS events(
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    ts INTEGER NOT NULL,
                    app_name TEXT NOT NULL,
                    summary TEXT NOT NULL,
                    severity INTEGER NOT NULL,
                    cpu_pct REAL NOT NULL,
                    mem_bytes INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS events_ts ON events(ts DESC);
                """)
            // Non-destructive migration for existing monitor-history.sqlite files.
            try? opened.exec("ALTER TABLE samples ADD COLUMN cpu_temp REAL;")
            try? opened.exec("ALTER TABLE samples ADD COLUMN fan_rpm INTEGER;")
            db = opened
            return opened
        } catch {
            return nil
        }
    }

    /// Records a snapshot if at least `minInterval` seconds have elapsed since the
    /// last persisted row, and logs any active culprits (deduplicated per app).
    func record(_ snapshot: SystemSnapshot, minInterval: TimeInterval = MonitorHistoryStore.persistInterval) {
        guard snapshot.memory.total > 0 || snapshot.cpu.coreCount > 0 else { return }
        guard let db = openIfNeeded() else { return }

        let ts = snapshot.timestamp.timeIntervalSince1970
        let tsInt = Int64(ts.rounded())

        let shouldWriteSample = (ts - lastSampleTimestamp) >= minInterval || lastSampleTimestamp == 0
        let topApp = snapshot.culprits.first?.group.name ?? snapshot.appGroups.first?.name

        let culpritsToLog = snapshot.culprits.filter { culprit in
            let last = lastEventByApp[culprit.group.name] ?? 0
            return (ts - last) >= Self.eventCooldown
        }

        guard shouldWriteSample || !culpritsToLog.isEmpty else { return }

        do {
            try db.transaction {
                if shouldWriteSample {
                    let wattsVal: IndexDB.Value = snapshot.battery?.watts.map { .text(String(format: "%.2f", $0)) } ?? .null
                    let tempVal: IndexDB.Value = snapshot.thermals.cpuTempC.map { .text(String(format: "%.1f", $0)) } ?? .null
                    let fanVal: IndexDB.Value = snapshot.thermals.maxFanRPM.map { .int(Int64($0)) } ?? .null
                    try db.run(
                        """
                        INSERT OR REPLACE INTO samples(
                            ts, cpu, cpu_user, cpu_sys, mem_frac, mem_used, swap_used, pressure,
                            net_in, net_out, disk_read, disk_write, battery_pct, battery_watts,
                            thermal, load1, top_app, cpu_temp, fan_rpm
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                        """,
                        [
                            .int(tsInt),
                            .text(String(format: "%.4f", snapshot.cpu.total)),
                            .text(String(format: "%.4f", snapshot.cpu.user)),
                            .text(String(format: "%.4f", snapshot.cpu.system)),
                            .text(String(format: "%.4f", snapshot.memory.usedFraction)),
                            .int(Int64(clamping: snapshot.memory.used)),
                            .int(Int64(clamping: snapshot.memory.swapUsed)),
                            .int(Int64(snapshot.memory.pressure.rawValue)),
                            .text(String(format: "%.1f", snapshot.network.downloadBytesPerSec)),
                            .text(String(format: "%.1f", snapshot.network.uploadBytesPerSec)),
                            .text(String(format: "%.1f", snapshot.diskIO.readBytesPerSec)),
                            .text(String(format: "%.1f", snapshot.diskIO.writeBytesPerSec)),
                            .int(Int64(snapshot.battery?.percent ?? -1)),
                            wattsVal,
                            .int(Int64(snapshot.thermalState.rawValue)),
                            .text(String(format: "%.2f", snapshot.cpu.loadAverage.first ?? 0)),
                            topApp.map(IndexDB.Value.text) ?? .null,
                            tempVal,
                            fanVal,
                        ]
                    )
                    lastSampleTimestamp = ts
                }

                for culprit in culpritsToLog {
                    try db.run(
                        """
                        INSERT INTO events(ts, app_name, summary, severity, cpu_pct, mem_bytes)
                        VALUES (?, ?, ?, ?, ?, ?)
                        """,
                        [
                            .int(tsInt),
                            .text(culprit.group.name),
                            .text(culprit.summary),
                            .int(Int64(culprit.severity.rawValue)),
                            .text(String(format: "%.1f", culprit.group.cpuPercent)),
                            .int(Int64(clamping: culprit.group.memoryBytes)),
                        ]
                    )
                    lastEventByApp[culprit.group.name] = ts
                }

                // Prune at most once every 30 minutes
                if ts - lastPruneTimestamp >= 1800 {
                    let sampleCutoff = Int64((ts - Self.sampleRetentionSeconds).rounded())
                    let eventCutoff = Int64((ts - Self.eventRetentionSeconds).rounded())
                    try db.run("DELETE FROM samples WHERE ts < ?", [.int(sampleCutoff)])
                    try db.run("DELETE FROM events WHERE ts < ?", [.int(eventCutoff)])
                    lastPruneTimestamp = ts
                }
            }
        } catch {
            // Reset handle on transient error so next tick reopens cleanly.
            db.close()
            self.db = nil
        }
    }

    /// Loads history points for `range`, downsampled to at most `maxPoints` buckets
    /// so long windows (24h / 7d) render smoothly while preserving peak spikes.
    func points(in range: MonitorHistoryRange, maxPoints: Int = 140, now: Date = .now) -> [MonitorHistoryPoint] {
        guard let db = openIfNeeded() else { return [] }
        let cutoff = Int64((now.timeIntervalSince1970 - range.seconds).rounded())
        let rows: [MonitorHistoryPoint]
        do {
            rows = try db.query(
                """
                SELECT ts, cpu, cpu_user, cpu_sys, mem_frac, mem_used, swap_used, pressure,
                       net_in, net_out, disk_read, disk_write, battery_pct, battery_watts,
                       thermal, load1, top_app, cpu_temp, fan_rpm
                FROM samples
                WHERE ts >= ?
                ORDER BY ts ASC
                """,
                [.int(cutoff)]
            ) { s in
                let batPct = Int(sqlite3_column_int64(s, 12))
                let watts: Double? = sqlite3_column_type(s, 13) == SQLITE_NULL ? nil : sqlite3_column_double(s, 13)
                let topApp: String? = sqlite3_column_type(s, 16) == SQLITE_NULL
                    ? nil
                    : String(cString: sqlite3_column_text(s, 16))
                let cpuTemp: Double? = sqlite3_column_type(s, 17) == SQLITE_NULL ? nil : sqlite3_column_double(s, 17)
                let fanRPM: Int? = sqlite3_column_type(s, 18) == SQLITE_NULL ? nil : Int(sqlite3_column_int64(s, 18))
                return MonitorHistoryPoint(
                    timestamp: Date(timeIntervalSince1970: Double(sqlite3_column_int64(s, 0))),
                    cpuTotal: sqlite3_column_double(s, 1),
                    cpuUser: sqlite3_column_double(s, 2),
                    cpuSystem: sqlite3_column_double(s, 3),
                    memoryFraction: sqlite3_column_double(s, 4),
                    memoryUsedBytes: UInt64(max(sqlite3_column_int64(s, 5), 0)),
                    swapUsedBytes: UInt64(max(sqlite3_column_int64(s, 6), 0)),
                    memoryPressure: MemoryPressureLevel(rawLevel: Int32(sqlite3_column_int64(s, 7))),
                    netInBytesPerSec: sqlite3_column_double(s, 8),
                    netOutBytesPerSec: sqlite3_column_double(s, 9),
                    diskReadBytesPerSec: sqlite3_column_double(s, 10),
                    diskWriteBytesPerSec: sqlite3_column_double(s, 11),
                    batteryPercent: batPct >= 0 ? batPct : nil,
                    batteryWatts: watts,
                    thermalState: ThermalLevel(rawValue: Int(sqlite3_column_int64(s, 14))) ?? .nominal,
                    load1: sqlite3_column_double(s, 15),
                    topApp: topApp,
                    cpuTempC: cpuTemp,
                    fanRPM: fanRPM
                )
            }
        } catch {
            return []
        }

        return Self.downsample(rows, maxPoints: maxPoints)
    }

    /// Loads recent spike / culprit events in `range` (newest first).
    func events(in range: MonitorHistoryRange, limit: Int = 40, now: Date = .now) -> [MonitorSpikeEvent] {
        guard let db = openIfNeeded() else { return [] }
        let cutoff = Int64((now.timeIntervalSince1970 - range.seconds).rounded())
        do {
            return try db.query(
                """
                SELECT id, ts, app_name, summary, severity, cpu_pct, mem_bytes
                FROM events
                WHERE ts >= ?
                ORDER BY ts DESC
                LIMIT ?
                """,
                [.int(cutoff), .int(Int64(limit))]
            ) { s in
                MonitorSpikeEvent(
                    id: sqlite3_column_int64(s, 0),
                    timestamp: Date(timeIntervalSince1970: Double(sqlite3_column_int64(s, 1))),
                    appName: String(cString: sqlite3_column_text(s, 2)),
                    summary: String(cString: sqlite3_column_text(s, 3)),
                    severity: Int(sqlite3_column_int64(s, 4)) >= SystemCulprit.Severity.critical.rawValue ? .critical : .elevated,
                    cpuPercent: sqlite3_column_double(s, 5),
                    memoryBytes: UInt64(max(sqlite3_column_int64(s, 6), 0))
                )
            }
        } catch {
            return []
        }
    }

    /// Clears all persisted monitor history samples and events.
    func clearAll() {
        db?.close()
        db = nil
        lastSampleTimestamp = 0
        lastEventByApp = [:]
        for suffix in ["", "-wal", "-shm"] {
            try? FileManager.default.removeItem(atPath: path + suffix)
        }
    }

    /// Bucket-averages long time series while preserving peak top-app attribution
    /// from the highest-load sample in each bucket.
    static func downsample(_ rows: [MonitorHistoryPoint], maxPoints: Int) -> [MonitorHistoryPoint] {
        guard rows.count > maxPoints, maxPoints > 2 else { return rows }
        let bucketSize = Double(rows.count) / Double(maxPoints)
        var out: [MonitorHistoryPoint] = []
        out.reserveCapacity(maxPoints)
        for i in 0..<maxPoints {
            let start = Int(Double(i) * bucketSize)
            let end = min(Int(Double(i + 1) * bucketSize), rows.count)
            guard start < end else { continue }
            let slice = rows[start..<end]
            let count = Double(slice.count)
            let mid = slice[slice.index(slice.startIndex, offsetBy: slice.count / 2)]
            let peakRow = slice.max { $0.cpuTotal < $1.cpuTotal } ?? mid
            let avgBat: Int? = {
                let valid = slice.compactMap(\.batteryPercent)
                guard !valid.isEmpty else { return nil }
                return Int((Double(valid.reduce(0, +)) / Double(valid.count)).rounded())
            }()
            let avgWatts: Double? = {
                let valid = slice.compactMap(\.batteryWatts)
                guard !valid.isEmpty else { return nil }
                return valid.reduce(0, +) / Double(valid.count)
            }()
            let avgTemp: Double? = {
                let valid = slice.compactMap(\.cpuTempC)
                guard !valid.isEmpty else { return nil }
                return valid.reduce(0, +) / Double(valid.count)
            }()
            let avgFan: Int? = {
                let valid = slice.compactMap(\.fanRPM)
                guard !valid.isEmpty else { return nil }
                return Int((Double(valid.reduce(0, +)) / Double(valid.count)).rounded())
            }()
            out.append(MonitorHistoryPoint(
                timestamp: mid.timestamp,
                cpuTotal: slice.reduce(0) { $0 + $1.cpuTotal } / count,
                cpuUser: slice.reduce(0) { $0 + $1.cpuUser } / count,
                cpuSystem: slice.reduce(0) { $0 + $1.cpuSystem } / count,
                memoryFraction: slice.reduce(0) { $0 + $1.memoryFraction } / count,
                memoryUsedBytes: UInt64(slice.reduce(0.0) { $0 + Double($1.memoryUsedBytes) } / count),
                swapUsedBytes: UInt64(slice.reduce(0.0) { $0 + Double($1.swapUsedBytes) } / count),
                memoryPressure: slice.map(\.memoryPressure).max(by: { $0.rawValue < $1.rawValue }) ?? .normal,
                netInBytesPerSec: slice.reduce(0) { $0 + $1.netInBytesPerSec } / count,
                netOutBytesPerSec: slice.reduce(0) { $0 + $1.netOutBytesPerSec } / count,
                diskReadBytesPerSec: slice.reduce(0) { $0 + $1.diskReadBytesPerSec } / count,
                diskWriteBytesPerSec: slice.reduce(0) { $0 + $1.diskWriteBytesPerSec } / count,
                batteryPercent: avgBat,
                batteryWatts: avgWatts,
                thermalState: slice.map(\.thermalState).max(by: { $0.rawValue < $1.rawValue }) ?? .nominal,
                load1: slice.reduce(0) { $0 + $1.load1 } / count,
                topApp: peakRow.topApp,
                cpuTempC: avgTemp,
                fanRPM: avgFan
            ))
        }
        return out
    }
}
