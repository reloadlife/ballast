import Foundation

/// Enumerates individual Xcode `.xcarchive` bundles, parses `Info.plist` for
/// app identity/version/build, keeps the newest archive per app by default,
/// and surfaces older archives individually with explicit dSYM review.
enum XcodeArchives {
    struct Archive: Identifiable, Sendable, Equatable {
        let path: String
        let appName: String
        let bundleID: String
        let version: String
        let build: String
        let creationDate: Date
        let bytes: Int64
        var isNewestForApp: Bool = false
        var id: String { path }

        var displayTitle: String {
            let ver = build.isEmpty ? version : "\(version) (\(build))"
            return ver.isEmpty ? "Xcode archive: \(appName)" : "Xcode archive: \(appName) \(ver)"
        }
    }

    static let minimumBytes: Int64 = 10 << 20

    /// Parses an `.xcarchive`'s `Info.plist` metadata.
    static func parseArchive(at archivePath: String, bytes: Int64) -> Archive? {
        let plistPath = archivePath + "/Info.plist"
        guard let data = FileManager.default.contents(atPath: plistPath),
              let dict = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] else {
            return nil
        }
        let appProps = dict["ApplicationProperties"] as? [String: Any]
        let name = (dict["Name"] as? String)
            ?? (archivePath as NSString).lastPathComponent.replacingOccurrences(of: ".xcarchive", with: "")
        let bundleID = (appProps?["CFBundleIdentifier"] as? String) ?? name
        let version = (appProps?["CFBundleShortVersionString"] as? String) ?? ""
        let build = (appProps?["CFBundleVersion"] as? String) ?? ""
        let created = (dict["CreationDate"] as? Date)
            ?? ((try? FileManager.default.attributesOfItem(atPath: archivePath)[.modificationDate]) as? Date)
            ?? .distantPast
        return Archive(path: archivePath, appName: name, bundleID: bundleID,
                       version: version, build: build, creationDate: created, bytes: bytes)
    }

    /// Marks the newest archive per bundle ID so Ballast keeps the latest
    /// build's dSYMs by default and only suggests older builds for cleanup.
    static func markNewest(_ archives: [Archive]) -> [Archive] {
        var newestByBundle: [String: String] = [:]
        for archive in archives.sorted(by: { ($0.creationDate, $0.path) > ($1.creationDate, $1.path) }) {
            if newestByBundle[archive.bundleID] == nil {
                newestByBundle[archive.bundleID] = archive.path
            }
        }
        return archives.map { archive in
            var copy = archive
            copy.isNewestForApp = newestByBundle[archive.bundleID] == archive.path
            return copy
        }
    }

    /// Scans `~/Library/Developer/Xcode/Archives` using sizes from `IndexDB`.
    /// Returns only older archives (keeping the newest build per app).
    static func results(_ db: IndexDB, home: String = NSHomeDirectory(), minimumBytes: Int64 = minimumBytes) -> [ScanResult] {
        let archivesRoot = "\(home)/Library/Developer/Xcode/Archives"
        func lookup(_ display: String) -> DirRow? {
            let indexed = Paths.onVolume(display)
            guard let found = (try? db.locate(indexed))?.last, found.path == indexed, found.row.err == 0 else { return nil }
            return found.row
        }
        func children(_ display: String) -> [DirRow] {
            guard let row = lookup(display) else { return [] }
            return (try? db.children(of: row.id)) ?? []
        }

        var parsed: [Archive] = []
        for dateFolder in children(archivesRoot) where dateFolder.err == 0 {
            let datePath = archivesRoot + "/" + dateFolder.name
            for entry in children(datePath) where entry.name.hasSuffix(".xcarchive") && entry.err == 0 {
                let archivePath = datePath + "/" + entry.name
                if let archive = parseArchive(at: archivePath, bytes: entry.total) {
                    parsed.append(archive)
                }
            }
        }
        let marked = markNewest(parsed)
        return marked
            .filter { !$0.isNewestForApp && $0.bytes >= minimumBytes }
            .sorted { $0.bytes > $1.bytes }
            .map { archive in
                ScanResult(
                    target: Target(name: archive.displayTitle, path: archive.path, category: .developer, action: .remove),
                    bytes: archive.bytes,
                    newest: Int64(archive.creationDate.timeIntervalSince1970)
                )
            }
    }
}
