import Darwin
import Foundation

/// Finds large forgotten macOS screen recordings (`Screen Recording *.mov` /
/// `.mp4`) in Desktop, Pictures/Screenshots, and the user's configured
/// screencapture destination. Always marked for review (caution), never
/// auto-deleted.
enum ScreenRecordings {
    static let minimumBytes: Int64 = 50 << 20
    static let videoExtensions: Set<String> = ["mov", "mp4", "m4v"]

    /// Default folders plus any custom `com.apple.screencapture location`.
    static func folders(home: String = NSHomeDirectory(), customLocation: String? = nil) -> [String] {
        var paths = [
            "\(home)/Pictures/Screenshots",
            "\(home)/Desktop",
        ]
        let configured = customLocation ?? (UserDefaults(suiteName: "com.apple.screencapture")?.string(forKey: "location"))
        if let configured, !configured.isEmpty {
            let expanded = (configured as NSString).expandingTildeInPath
            if !paths.contains(expanded) { paths.append(expanded) }
        }
        return paths
    }

    static func isScreenRecording(name: String) -> Bool {
        let lower = name.lowercased()
        let ext = (lower as NSString).pathExtension
        guard videoExtensions.contains(ext) else { return false }
        return lower.hasPrefix("screen recording")
            || lower.hasPrefix("screen_recording")
            || lower.hasPrefix("screen-recording")
    }

    static func results(
        home: String = NSHomeDirectory(),
        folders customFolders: [String]? = nil,
        minimumBytes: Int64 = minimumBytes
    ) -> [ScanResult] {
        let dirs = customFolders ?? folders(home: home)
        let fm = FileManager.default
        var seen = Set<String>()
        var found: [ScanResult] = []
        for dir in dirs {
            for name in (try? fm.contentsOfDirectory(atPath: dir)) ?? [] where isScreenRecording(name: name) {
                let path = dir + "/" + name
                guard seen.insert(path).inserted else { continue }
                var st = stat()
                guard lstat(path, &st) == 0, st.st_mode & S_IFMT == S_IFREG else { continue }
                let bytes = Int64(st.st_blocks) * 512
                guard bytes >= minimumBytes else { continue }
                found.append(ScanResult(
                    target: Target(name: "Screen recording: \(name)", path: path,
                                   category: .personal, action: .remove, isDirectory: false),
                    bytes: bytes, newest: Int64(st.st_mtimespec.tv_sec)
                ))
            }
        }
        return found.sorted { $0.bytes > $1.bytes }
    }
}
