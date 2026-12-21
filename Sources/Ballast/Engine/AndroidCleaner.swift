import Foundation

/// Inspects Android AVDs (`~/.android/avd/*.ini`) and the Android SDK
/// (`~/Library/Android/sdk/{system-images,ndk,build-tools}`) to find
/// unreferenced emulator system images and older unused NDK / build-tools
/// versions, preserving AVD userdata by default.
enum AndroidCleaner {
    static let minimumBytes: Int64 = 50 << 20

    /// Parses `image.sysdir.1` entries referenced by all AVDs under `~/.android/avd`.
    /// Returns normalized relative paths like `"system-images/android-34/google_apis/arm64-v8a"`.
    static func referencedSystemImages(avdRoot: String) -> Set<String> {
        let fm = FileManager.default
        var referenced = Set<String>()
        for entry in (try? fm.contentsOfDirectory(atPath: avdRoot)) ?? [] where entry.hasSuffix(".ini") {
            let iniPath = avdRoot + "/" + entry
            guard let iniText = try? String(contentsOfFile: iniPath, encoding: .utf8) else { continue }
            var avdDir: String?
            for line in iniText.split(whereSeparator: \.isNewline) {
                let trimmed = line.trimmingCharacters(in: .whitespaces)
                if trimmed.hasPrefix("path=") {
                    avdDir = String(trimmed.dropFirst("path=".count))
                    break
                }
            }
            guard let avdDir else { continue }
            let configPath = avdDir + "/config.ini"
            guard let configText = try? String(contentsOfFile: configPath, encoding: .utf8) else { continue }
            for line in configText.split(whereSeparator: \.isNewline) {
                let trimmed = line.trimmingCharacters(in: .whitespaces)
                if trimmed.hasPrefix("image.sysdir.") {
                    if let eq = trimmed.firstIndex(of: "=") {
                        var value = String(trimmed[trimmed.index(after: eq)...])
                            .trimmingCharacters(in: .whitespaces)
                            .replacingOccurrences(of: "\\", with: "/")
                        while value.hasSuffix("/") { value.removeLast() }
                        if !value.isEmpty { referenced.insert(value) }
                    }
                }
            }
        }
        return referenced
    }

    /// Locates `sdkmanager` inside the Android SDK when available.
    static func sdkmanager(sdkRoot: String) -> String? {
        let fm = FileManager.default
        let cmdlineLatest = sdkRoot + "/cmdline-tools/latest/bin/sdkmanager"
        if fm.isExecutableFile(atPath: cmdlineLatest) { return cmdlineLatest }
        let cmdlineDir = sdkRoot + "/cmdline-tools"
        for child in ((try? fm.contentsOfDirectory(atPath: cmdlineDir)) ?? []).sorted(by: >) {
            let candidate = "\(cmdlineDir)/\(child)/bin/sdkmanager"
            if fm.isExecutableFile(atPath: candidate) { return candidate }
        }
        return CommandEnvironment.locate("sdkmanager", path: CommandEnvironment.path())
    }

    static func results(
        _ db: IndexDB,
        home: String = NSHomeDirectory(),
        sdkManagerPath: String? = nil,
        minimumBytes: Int64 = minimumBytes
    ) -> [ScanResult] {
        let sdkRoot = "\(home)/Library/Android/sdk"
        let avdRoot = "\(home)/.android/avd"
        func lookup(_ display: String) -> DirRow? {
            let indexed = Paths.onVolume(display)
            guard let found = (try? db.locate(indexed))?.last, found.path == indexed, found.row.err == 0 else { return nil }
            return found.row
        }
        func children(_ display: String) -> [DirRow] {
            guard let row = lookup(display) else { return [] }
            return (try? db.children(of: row.id)) ?? []
        }

        let manager = sdkManagerPath ?? sdkmanager(sdkRoot: sdkRoot)
        func uninstallAction(package: String) -> CleanAction {
            if let manager {
                return .command("\(Catalog.shellQuote(manager)) --uninstall \(Catalog.shellQuote(package))")
            }
            return .remove
        }

        var found: [ScanResult] = []

        // 1. Unreferenced system-images/<api>/<tag>/<abi>.
        let referenced = referencedSystemImages(avdRoot: avdRoot)
        let imagesRoot = "\(sdkRoot)/system-images"
        for api in children(imagesRoot) where api.err == 0 {
            let apiPath = "\(imagesRoot)/\(api.name)"
            for tag in children(apiPath) where tag.err == 0 {
                let tagPath = "\(apiPath)/\(tag.name)"
                for abi in children(tagPath) where abi.total >= minimumBytes && abi.err == 0 {
                    let rel = "system-images/\(api.name)/\(tag.name)/\(abi.name)"
                    guard !referenced.contains(rel) else { continue }
                    let pkg = "system-images;\(api.name);\(tag.name);\(abi.name)"
                    found.append(ScanResult(
                        target: Target(
                            name: "Unused Android image: \(api.name) (\(tag.name)/\(abi.name))",
                            path: "\(tagPath)/\(abi.name)",
                            category: .developer,
                            action: uninstallAction(package: pkg)
                        ),
                        bytes: abi.total, newest: abi.newest
                    ))
                }
            }
        }

        // 2. Older NDK and build-tools versions beside newer installed versions.
        for (folder, pkgPrefix, label) in [
            ("ndk", "ndk", "Older Android NDK"),
            ("build-tools", "build-tools", "Older Android build-tools"),
        ] {
            let dir = "\(sdkRoot)/\(folder)"
            let versions = children(dir).filter { $0.err == 0 }
            let names = versions.map(\.name)
            for row in versions where row.total >= minimumBytes && VersionedFolder.newer(than: row.name, among: names) != nil {
                found.append(ScanResult(
                    target: Target(
                        name: "\(label): \(row.name)",
                        path: "\(dir)/\(row.name)",
                        category: .developer,
                        action: uninstallAction(package: "\(pkgPrefix);\(row.name)")
                    ),
                    bytes: row.total, newest: row.newest
                ))
            }
        }

        return found
    }
}
