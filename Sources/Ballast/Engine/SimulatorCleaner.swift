import Foundation

/// Reads CoreSimulator `device.plist` files directly (without blocking on
/// `CoreSimulatorService`) to list large iOS/watchOS/tvOS/visionOS simulators
/// and offer resetting their app/data storage via `xcrun simctl erase <UDID>`.
enum SimulatorCleaner {
    struct Device: Identifiable, Sendable, Equatable {
        let udid: String
        let name: String
        let runtime: String
        let path: String
        let bytes: Int64
        let newest: Int64
        var id: String { udid }
    }

    static let minimumBytes: Int64 = 200 << 20

    /// Parses a simulator's `device.plist` without invoking `simctl`.
    static func parseDevice(at devicePath: String, bytes: Int64, newest: Int64) -> Device? {
        let plistPath = devicePath + "/device.plist"
        guard let data = FileManager.default.contents(atPath: plistPath),
              let dict = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
              let udid = dict["UDID"] as? String, UUID(uuidString: udid) != nil else { return nil }
        let name = (dict["name"] as? String) ?? udid
        let rawRuntime = (dict["runtime"] as? String) ?? ""
        return Device(udid: udid, name: name, runtime: readableRuntime(rawRuntime),
                      path: devicePath, bytes: bytes, newest: newest)
    }

    /// `"com.apple.CoreSimulator.SimRuntime.iOS-18-2"` → `"iOS 18.2"`.
    static func readableRuntime(_ raw: String) -> String {
        let prefix = "com.apple.CoreSimulator.SimRuntime."
        let tail = raw.hasPrefix(prefix) ? String(raw.dropFirst(prefix.count)) : raw
        let parts = tail.split(separator: "-").map(String.init)
        guard parts.count >= 2 else { return tail }
        return parts[0] + " " + parts.dropFirst().joined(separator: ".")
    }

    static func results(_ db: IndexDB, home: String = NSHomeDirectory(), minimumBytes: Int64 = minimumBytes) -> [ScanResult] {
        let devicesRoot = "\(home)/Library/Developer/CoreSimulator/Devices"
        let indexed = Paths.onVolume(devicesRoot)
        guard let parent = (try? db.locate(indexed))?.last, parent.path == indexed, parent.row.err == 0 else { return [] }
        let rows = (try? db.children(of: parent.row.id)) ?? []
        return rows.compactMap { row -> ScanResult? in
            guard row.total >= minimumBytes, row.err == 0 else { return nil }
            let path = devicesRoot + "/" + row.name
            guard let device = parseDevice(at: path, bytes: row.total, newest: row.newest) else { return nil }
            let runtimeText = device.runtime.isEmpty ? "" : " (\(device.runtime))"
            return ScanResult(
                target: Target(
                    name: "Erase simulator: \(device.name)\(runtimeText)",
                    path: device.path,
                    category: .developer,
                    action: .command("xcrun simctl erase \(device.udid)")
                ),
                bytes: device.bytes,
                newest: device.newest
            )
        }.sorted { $0.bytes > $1.bytes }
    }
}
