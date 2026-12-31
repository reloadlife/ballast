import CoreServices
import Foundation

struct ToolFailure: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

/// Developer tools through `CommandRunner`: no shell, the user's PATH,
/// Homebrew kept from updating itself, and a deadline on every run.
enum ToolCommand {
    /// Blocking form for synchronous callers. Throws with the tool's own
    /// error output when it exits non-zero.
    static func run(_ executable: String, _ arguments: [String], timeout: Duration = .seconds(600)) throws -> String {
        try checked(CommandRunner.runSync(executable, arguments, timeout: timeout), executable: executable)
    }

    static func output(_ executable: String, _ arguments: [String], timeout: Duration = .seconds(600),
                       quality: QualityOfService = .userInitiated) async throws -> String {
        try checked(await CommandRunner.run(executable, arguments, timeout: timeout, quality: quality), executable: executable)
    }

    fileprivate static func checked(_ result: CommandResult, executable: String) throws -> String {
        guard result.succeeded else {
            throw ToolFailure(message: result.tail(8000).nonempty
                              ?? "\((executable as NSString).lastPathComponent) exited with status \(result.status).")
        }
        return result.output
    }
}

private extension String {
    var nonempty: String? { isEmpty ? nil : self }
}

/// Decodes one element of a list on its own, so one entry Homebrew changed
/// the shape of drops that entry instead of the whole list.
private struct LossyDecoded<Value: Decodable>: Decodable {
    let value: Value?
    init(from decoder: any Decoder) { value = try? Value(from: decoder) }
}

private extension Array {
    func values<Value>() -> [Value] where Element == LossyDecoded<Value> { compactMap(\.value) }
}

struct BrewPackage: Identifiable, Hashable, Sendable, Codable {
    enum Kind: String, Sendable, Codable { case formula, cask }
    let name: String
    let kind: Kind
    var installed: String
    var available: String
    var description: String
    var outdated: Bool
    var pinned: Bool
    var bytes: Int64? = nil
    var lastUsed: Date? = nil
    /// False when Homebrew installed it only as another package's dependency.
    var installedOnRequest = true
    /// A dependency nothing installed needs any more (`brew autoremove` candidate).
    var orphaned = false
    /// Older versions still in the Cellar, which `brew cleanup` removes.
    var oldVersions: [String] = []
    var oldVersionBytes: Int64? = nil
    /// Runtime dependencies from the install receipt, as full names.
    var dependencies: [String] = []
    var id: String { "\(kind.rawValue):\(name)" }
    /// "node" for "node", "same" for "team/tap/same".
    var token: String { String(name.split(separator: "/").last ?? Substring(name)) }

    enum Sort: String, CaseIterable, Identifiable {
        case name = "Name"
        case size = "Largest first"
        case oldestUse = "Least recently used"
        case newestUse = "Recently used"
        var id: Self { self }
    }

    static func sorted(_ packages: [Self], by order: Sort) -> [Self] {
        packages.sorted { lhs, rhs in
            if order == .size, lhs.bytes != rhs.bytes {
                return (lhs.bytes ?? -1) > (rhs.bytes ?? -1)
            }
            if order == .oldestUse || order == .newestUse, lhs.lastUsed != rhs.lastUsed {
                guard let left = lhs.lastUsed else { return false }
                guard let right = rhs.lastUsed else { return true }
                return order == .oldestUse ? left < right : left > right
            }
            let comparison = lhs.name.localizedStandardCompare(rhs.name)
            return comparison == .orderedSame ? lhs.id < rhs.id : comparison == .orderedAscending
        }
    }

    /// What the list shows for a search and filter, in the chosen order.
    static func visible(_ packages: [Self], query: String, updatesOnly: Bool, sort: Sort) -> [Self] {
        sorted(packages.filter {
            (!updatesOnly || $0.outdated) && (query.isEmpty || "\($0.name) \($0.description)".localizedStandardContains(query))
        }, by: sort)
    }
}

/// What a background check learned about an installed package.
struct BrewUpdate: Sendable, Equatable {
    let available: String
    let pinned: Bool
}

enum Homebrew {
    /// Resolved once: the list view reads it on every render.
    static let executable: String? = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew", NSHomeDirectory() + "/.linuxbrew/bin/brew"]
        .first { FileManager.default.isExecutableFile(atPath: $0) }

    /// /opt/homebrew/bin/brew → /opt/homebrew. Cellar and Caskroom live
    /// directly under the prefix, so no `brew --cellar` process is needed.
    static func prefix(for executable: String) -> String {
        URL(fileURLWithPath: executable).deletingLastPathComponent().deletingLastPathComponent().path
    }

    // MARK: Install receipts (no brew process)

    private struct Dependencies: Decodable {
        struct Dependency: Decodable { let full_name: String? }
        var names: [String] = []
        // Formula receipts list dependencies; cask receipts use a dictionary
        // keyed by kind. Anything else counts as none.
        init(from decoder: any Decoder) {
            guard let single = try? decoder.singleValueContainer() else { return }
            if let list = try? single.decode([LossyDecoded<Dependency>].self) {
                names = list.values().compactMap(\.full_name)
            } else if let byKind = try? single.decode([String: [LossyDecoded<Dependency>]].self) {
                names = byKind.values.flatMap { $0.values().compactMap(\.full_name) }
            }
        }
    }

    private struct Receipt: Decodable {
        struct Source: Decodable {
            let tap: String?
            let version: String?
        }
        let installed_on_request: Bool?
        let time: Double?
        let source: Source?
        let runtime_dependencies: Dependencies?
    }

    private static func receipt(at url: URL) -> Receipt? {
        guard let values = try? url.resourceValues(forKeys: [.fileSizeKey, .isSymbolicLinkKey]),
              values.isSymbolicLink != true, (values.fileSize ?? .max) < 4_000_000,
              let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(Receipt.self, from: data)
    }

    private static func folders(in url: URL) -> [URL] {
        ((try? FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: [.isDirectoryKey, .isSymbolicLinkKey],
                                                       options: .skipsHiddenFiles)) ?? [])
            .filter { child in
                let values = try? child.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
                return values?.isDirectory == true && values?.isSymbolicLink != true
            }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
    }

    private static func fullName(_ token: String, tap: String?, core: String) -> String {
        guard let tap, !tap.isEmpty, tap != core else { return token }
        return tap + "/" + token
    }

    /// Everything installed under `prefix`, read from Homebrew's own install
    /// receipts. Descriptions, latest versions and sizes come later.
    static func inventory(prefix: String) -> [BrewPackage] {
        let root = URL(fileURLWithPath: prefix)
        var packages = folders(in: root.appendingPathComponent("Cellar")).compactMap { formula(at: $0, prefix: root) }
        packages += folders(in: root.appendingPathComponent("Caskroom")).compactMap { cask(at: $0) }
        return markOrphans(packages)
    }

    /// One formula or cask, after a change to it; nil once it's gone.
    static func package(_ name: String, kind: BrewPackage.Kind, prefix: String) -> BrewPackage? {
        let root = URL(fileURLWithPath: prefix)
        let token = String(name.split(separator: "/").last ?? Substring(name))
        let folder = root.appendingPathComponent(kind == .formula ? "Cellar" : "Caskroom").appendingPathComponent(token)
        return kind == .formula ? formula(at: folder, prefix: root) : cask(at: folder)
    }

    private static func formula(at folder: URL, prefix: URL) -> BrewPackage? {
        let token = folder.lastPathComponent
        let versions = folders(in: folder)
        guard !versions.isEmpty else { return nil }
        let receipts = Dictionary(uniqueKeysWithValues: versions.map { ($0.lastPathComponent, receipt(at: $0.appendingPathComponent("INSTALL_RECEIPT.json"))) })
        // The linked keg is the one in use; otherwise the newest install.
        let linked = (try? FileManager.default.destinationOfSymbolicLink(atPath: prefix.appendingPathComponent("opt/" + token).path))
            .map { ($0 as NSString).lastPathComponent }
        let names = versions.map(\.lastPathComponent)
        let current = linked.flatMap { names.contains($0) ? $0 : nil } ?? names.max { lhs, rhs in
            let left = receipts[lhs]??.time ?? 0, right = receipts[rhs]??.time ?? 0
            return left == right ? lhs.localizedStandardCompare(rhs) == .orderedAscending : left < right
        } ?? names[0]
        let installReceipt = receipts[current] ?? nil
        let pinned = FileManager.default.fileExists(atPath: prefix.appendingPathComponent("var/homebrew/pinned/" + token).path)
        // An unreadable receipt mustn't make a package look like an orphan.
        return BrewPackage(name: fullName(token, tap: installReceipt?.source?.tap, core: "homebrew/core"), kind: .formula,
                           installed: current, available: current, description: "", outdated: false, pinned: pinned,
                           installedOnRequest: installReceipt?.installed_on_request ?? true,
                           oldVersions: names.filter { $0 != current },
                           dependencies: installReceipt?.runtime_dependencies?.names ?? [])
    }

    private static func cask(at folder: URL) -> BrewPackage? {
        let token = folder.lastPathComponent
        let metadata = folder.appendingPathComponent(".metadata")
        let receipt = receipt(at: metadata.appendingPathComponent("INSTALL_RECEIPT.json"))
        // .metadata/<version>/<timestamp>/Casks/<token>.json: the newest
        // timestamp is the version installed now.
        let stamped = folders(in: metadata).compactMap { version -> (version: String, stamp: String, folder: URL)? in
            guard let newest = folders(in: version).max(by: { $0.lastPathComponent < $1.lastPathComponent }) else { return nil }
            return (version.lastPathComponent, newest.lastPathComponent, newest)
        }.max { $0.stamp < $1.stamp }
        let versionFolders = folders(in: folder).filter { !$0.lastPathComponent.hasSuffix(".upgrading") }
        guard stamped != nil || !versionFolders.isEmpty || receipt != nil else { return nil }
        let newestFolder = versionFolders.max { lhs, rhs in
            let left = (try? lhs.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            let right = (try? rhs.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            return left < right
        }
        let installed = stamped?.version ?? newestFolder?.lastPathComponent ?? receipt?.source?.version ?? "Unknown"
        var description = ""
        if let stamped {
            struct Definition: Decodable { let desc: String? }
            let definition = stamped.folder.appendingPathComponent("Casks/\(token).json")
            if let size = try? definition.resourceValues(forKeys: [.fileSizeKey]).fileSize, size < 4_000_000,
               let data = try? Data(contentsOf: definition),
               let desc = (try? JSONDecoder().decode(Definition.self, from: data))?.desc {
                description = desc
            }
        }
        return BrewPackage(name: fullName(token, tap: receipt?.source?.tap, core: "homebrew/cask"), kind: .cask,
                           installed: installed, available: installed, description: description, outdated: false, pinned: false,
                           installedOnRequest: receipt?.installed_on_request ?? true,
                           dependencies: receipt?.runtime_dependencies?.names ?? [])
    }

    /// Dependencies installed for something that's gone since.
    static func markOrphans(_ packages: [BrewPackage]) -> [BrewPackage] {
        var needed = Set<String>()
        for package in packages {
            for dependency in package.dependencies {
                needed.insert(dependency)
                needed.insert(String(dependency.split(separator: "/").last ?? Substring(dependency)))
            }
        }
        return packages.map { package in
            var package = package
            package.orphaned = package.kind == .formula && !package.installedOnRequest
                && !needed.contains(package.name) && !needed.contains(package.token)
            return package
        }
    }

    /// Changes whenever a package is installed, upgraded or removed: the
    /// Cellar and Caskroom folders and each package's own folder.
    static func fingerprint(prefix: String) -> String {
        var text = ""
        for area in ["Cellar", "Caskroom"] {
            let url = URL(fileURLWithPath: prefix).appendingPathComponent(area)
            let date = (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate)?.timeIntervalSince1970 ?? 0
            text += "\(area)=\(date);"
            let children = (try? FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: [.contentModificationDateKey])) ?? []
            for child in children.sorted(by: { $0.lastPathComponent < $1.lastPathComponent }) {
                let modified = (try? child.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate)?.timeIntervalSince1970 ?? 0
                text += "\(child.lastPathComponent)=\(modified);"
            }
        }
        // FNV-1a: stable across launches, unlike Hasher.
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        for byte in text.utf8 { hash = (hash ^ UInt64(byte)) &* 0x100_0000_01b3 }
        return String(hash, radix: 16)
    }

    // MARK: Saved inventory

    struct Cache: Codable, Sendable {
        static let currentVersion = 1
        var version = Cache.currentVersion
        var prefix: String
        var fingerprint: String
        var packages: [BrewPackage]
    }

    static let cacheFile = Paths.supportDir + "/homebrew-inventory.json"

    static func loadCache(prefix: String, from path: String = cacheFile) -> Cache? {
        guard let data = FileManager.default.contents(atPath: path),
              let cache = try? JSONDecoder().decode(Cache.self, from: data),
              cache.version == Cache.currentVersion, cache.prefix == prefix else { return nil }
        return cache
    }

    static func saveCache(_ cache: Cache, to path: String = cacheFile) {
        guard let data = try? JSONEncoder().encode(cache) else { return }
        try? FileManager.default.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        try? data.write(to: URL(fileURLWithPath: path), options: .atomic)
    }

    /// Fresh receipts, keeping what was already known about packages whose
    /// installed version hasn't changed (latest version, description, size).
    static func merge(_ fresh: [BrewPackage], keeping previous: [BrewPackage]) -> [BrewPackage] {
        let known = Dictionary(previous.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return fresh.map { package in
            guard let old = known[package.id] else { return package }
            var package = package
            if package.description.isEmpty { package.description = old.description }
            package.bytes = old.bytes
            package.lastUsed = old.lastUsed
            if package.oldVersions == old.oldVersions { package.oldVersionBytes = old.oldVersionBytes }
            if old.installed == package.installed {
                package.available = old.available
                package.outdated = old.outdated
                if package.kind == .cask { package.pinned = old.pinned }
            }
            return package
        }
    }

    // MARK: Sizes and last use (disk index, Spotlight)

    static func measure(_ packages: [BrewPackage], prefix: String) -> [BrewPackage] {
        let db = FileManager.default.fileExists(atPath: Paths.index) ? try? IndexDB(path: Paths.index, mode: .read) : nil
        func size(_ path: String) -> Int64? {
            let indexed = Paths.onVolume(path)
            guard let row = try? db?.locate(indexed).last, row.path == indexed, row.row.err == 0 else { return nil }
            return row.row.total
        }
        return packages.map { package in
            var package = package
            let storage = prefix + "/" + (package.kind == .formula ? "Cellar" : "Caskroom") + "/" + package.token
            let apps = package.kind == .cask ? linkedApps(in: storage) : []
            let paths = Set([storage] + apps).sorted().reduce(into: [String]()) { roots, path in
                if !roots.contains(where: { path == $0 || path.hasPrefix($0 + "/") }) { roots.append(path) }
            }
            let sizes = paths.map(size)
            package.bytes = sizes.allSatisfy { $0 != nil } ? sizes.compactMap { $0 }.reduce(0, +) : nil
            let old = package.oldVersions.map { size(storage + "/" + $0) }
            package.oldVersionBytes = !old.isEmpty && old.allSatisfy { $0 != nil } ? old.compactMap { $0 }.reduce(0, +) : nil
            package.lastUsed = apps.compactMap { path in
                AppScanner.recorded(MDItemCreateWithURL(nil, URL(fileURLWithPath: path) as CFURL)
                    .flatMap { MDItemCopyAttribute($0, "kMDItemLastUsedDate" as CFString) as? Date })
            }.max()
            return package
        }
    }

    /// Caskroom retains links to apps moved into the user's chosen appdir.
    /// Resolve those links instead of assuming every app lives in /Applications.
    static func linkedApps(in storage: String) -> [String] {
        let fm = FileManager.default
        let root = URL(fileURLWithPath: storage)
        var apps = Set<String>()
        for version in (try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: nil, options: .skipsHiddenFiles)) ?? [] {
            guard (try? version.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink) != true else { continue }
            for app in (try? fm.contentsOfDirectory(at: version, includingPropertiesForKeys: nil)) ?? [] where app.pathExtension == "app" {
                let resolved = Paths.canonical(app.path)
                if fm.fileExists(atPath: resolved) { apps.insert(resolved) }
            }
        }
        return apps.sorted()
    }

    // MARK: brew's JSON

    /// `brew info --json=v2 --installed`. A malformed entry is skipped; a
    /// response without both lists isn't Homebrew's inventory and throws.
    static func parse(_ data: Data) throws -> [BrewPackage] {
        struct Inventory: Decodable {
            struct Formula: Decodable {
                struct Installed: Decodable { let version: String }
                struct Versions: Decodable { let stable: String? }
                let name: String
                let full_name: String?
                let desc: String?
                let installed: [LossyDecoded<Installed>]?
                let versions: Versions?
                let outdated: Bool?
                let pinned: Bool?
            }
            struct Cask: Decodable {
                let token: String
                let full_token: String?
                let desc: String?
                let installed: String?
                let version: String?
                let outdated: Bool?
            }
            let formulae: [LossyDecoded<Formula>]
            let casks: [LossyDecoded<Cask>]
        }
        let inventory = try JSONDecoder().decode(Inventory.self, from: data)
        return (inventory.formulae.values().map {
            let installed = ($0.installed ?? []).values().map(\.version).joined(separator: ", ")
            return BrewPackage(name: $0.full_name ?? $0.name, kind: .formula, installed: installed,
                               available: $0.versions?.stable ?? "HEAD", description: $0.desc ?? "",
                               outdated: $0.outdated ?? false, pinned: $0.pinned ?? false)
        } + inventory.casks.values().map {
            BrewPackage(name: $0.full_token ?? $0.token, kind: .cask, installed: $0.installed ?? "Unknown",
                        available: $0.version ?? "Unknown", description: $0.desc ?? "", outdated: $0.outdated ?? false, pinned: false)
        }).sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    /// `brew outdated --json=v2`, keyed by package id ("formula:node").
    static func parseOutdated(_ data: Data) throws -> [String: BrewUpdate] {
        struct Entry: Decodable {
            let name: String
            let current_version: String?
            let pinned: Bool?
        }
        struct Outdated: Decodable {
            let formulae: [LossyDecoded<Entry>]?
            let casks: [LossyDecoded<Entry>]?
        }
        let outdated = try JSONDecoder().decode(Outdated.self, from: data)
        guard outdated.formulae != nil || outdated.casks != nil else {
            throw ToolFailure(message: "Homebrew returned an unrecognized list of updates.")
        }
        var updates: [String: BrewUpdate] = [:]
        for (kind, entries) in [(BrewPackage.Kind.formula, outdated.formulae), (.cask, outdated.casks)] {
            for entry in (entries ?? []).values() {
                updates["\(kind.rawValue):\(entry.name)"] = BrewUpdate(available: entry.current_version ?? "newer", pinned: entry.pinned ?? false)
            }
        }
        return updates
    }

    /// Marks what has an update; everything else is current.
    static func apply(_ updates: [String: BrewUpdate], to packages: [BrewPackage]) -> [BrewPackage] {
        packages.map { package in
            var package = package
            if let update = updates[package.id] ?? updates["\(package.kind.rawValue):\(package.token)"] {
                package.outdated = true
                package.available = update.available
                if package.kind == .formula { package.pinned = package.pinned || update.pinned }
            } else {
                package.outdated = false
                package.available = package.installed
            }
            return package
        }
    }

    /// Descriptions from `brew info`, which install receipts don't carry.
    static func apply(details: [BrewPackage], to packages: [BrewPackage]) -> [BrewPackage] {
        let byID = Dictionary(details.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let byToken = Dictionary(details.map { ("\($0.kind.rawValue):\($0.token)", $0) }, uniquingKeysWith: { first, _ in first })
        return packages.map { package in
            guard let detail = byID[package.id] ?? byToken["\(package.kind.rawValue):\(package.token)"] else { return package }
            var package = package
            if !detail.description.isEmpty { package.description = detail.description }
            if package.kind == .formula { package.pinned = detail.pinned }
            return package
        }
    }

    // MARK: Changes

    static func arguments(_ verb: String, package: BrewPackage) -> [String] {
        [verb, "--\(package.kind.rawValue)", "--", package.name]
    }

    /// What to tell the user when a change fails. Some packages (casks with
    /// .pkg installers) need sudo, which a GUI app has no terminal for: say
    /// which command to run in Terminal instead of showing brew's output.
    static func failure(_ output: String, verb: String, package: BrewPackage) -> (message: String, command: String?) {
        let lower = output.lowercased()
        let needsTerminal = ["sudo", "a terminal is required", "password:", "no tty present", "askpass", "administrator privileges"]
            .contains(where: lower.contains)
        let command = "brew \(verb) --\(package.kind.rawValue) \(package.name)"
        if needsTerminal {
            return ("Homebrew needs your administrator password to \(verb) \(package.name), which it can only ask for in Terminal. Run this command there:", command)
        }
        let lines = output.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        let error = lines.last { $0.hasPrefix("Error:") } ?? lines.last ?? "brew exited with an error."
        return ("Couldn't \(verb) \(package.name). \(String(error.prefix(600)))", nil)
    }

    // MARK: Orphans and cleanup (brew's dry runs)

    /// `brew autoremove`: uninstalls dependencies nothing installed needs.
    static let autoremoveArguments = ["autoremove"]

    /// `brew cleanup`, or with `downloads` the stronger form that also
    /// scrubs downloads of current versions and every cached file however
    /// new (`-s --prune=all`). Previews run the same with `--dry-run`, so
    /// the figure shown is the figure freed.
    static func cleanupArguments(downloads: Bool) -> [String] {
        downloads ? ["cleanup", "-s", "--prune=all"] : ["cleanup"]
    }

    /// brew's environment for the extras. `brew cleanup` also uninstalls
    /// unneeded dependencies unless told not to; here that's
    /// `brew autoremove`'s job, previewed and confirmed on its own, so
    /// "Remove old versions" never uninstalls a package. `brew autoremove`
    /// ignores the setting.
    static func extrasEnvironment(_ base: [String: String]) -> [String: String] {
        var environment = base
        environment["HOMEBREW_NO_AUTOREMOVE"] = "1"
        return environment
    }

    /// Lines without terminal colours or surrounding space.
    private static func lines(_ output: String) -> [String] {
        let colours = /\u{1B}\[[0-9;]*m/
        return output.split(whereSeparator: \.isNewline).map {
            String($0).replacing(colours, with: "").trimmingCharacters(in: .whitespaces)
        }
    }

    /// Formula names from `brew autoremove --dry-run` (or a real run):
    /// "==> Would autoremove 2 unneeded formulae:" and one name per line.
    /// No such heading (nothing to remove) is an empty list.
    static func parseAutoremove(_ output: String) -> [String] {
        var names: [String] = []
        var listing = false
        for line in lines(output) {
            if line.hasPrefix("==>") {
                listing = line.contains("Would autoremove") || line.contains("Autoremoving")
                continue
            }
            guard listing else { continue }
            // One name per line; anything else (a blank line, a real run's
            // "Uninstalling /opt/homebrew/Cellar/…" lines) ends the list.
            guard !line.isEmpty, line.allSatisfy(isNameCharacter) else {
                listing = false
                continue
            }
            names.append(line)
        }
        return names
    }

    private static func isNameCharacter(_ character: Character) -> Bool {
        character.isLetter || character.isNumber || "@+._/-".contains(character)
    }

    /// What `brew cleanup --dry-run` would remove: "Would remove: <path>
    /// (4.2MB)" for files, "(12 files, 4.2MB)" for old versions, "Would
    /// remove (broken link): <path>" without a size, and the total from
    /// "This operation would free approximately 8.7MB of disk space."
    /// (more exact than adding the rounded sizes up). Anything else is noise.
    static func parseCleanup(_ output: String) -> HomebrewCleanupPreview {
        var items: [HomebrewCleanupPreview.Item] = []
        var total: Int64?
        for line in lines(output) {
            if line.hasPrefix("Would remove: ") {
                let rest = line.dropFirst("Would remove: ".count)
                if rest.hasSuffix(")"), let open = rest.range(of: " (", options: .backwards) {
                    let detail = rest[open.upperBound..<rest.index(before: rest.endIndex)]
                    let parts = detail.components(separatedBy: ", ")
                    if let bytes = parts.last.flatMap(parseSize) {
                        let files = parts.count > 1
                            ? Int(parts[0].replacingOccurrences(of: " files", with: "").replacingOccurrences(of: ",", with: "")) : nil
                        items.append(.init(path: String(rest[..<open.lowerBound]), bytes: bytes, files: files))
                        continue
                    }
                }
                items.append(.init(path: String(rest), bytes: nil, files: nil))
            } else if line.hasPrefix("Would remove ("), let colon = line.range(of: "): ") {
                items.append(.init(path: String(line[colon.upperBound...]), bytes: nil, files: nil))
            } else if let range = line.range(of: "would free approximately ") ?? line.range(of: "has freed approximately ") {
                total = parseSize(line[range.upperBound...].prefix { !$0.isWhitespace })
            }
        }
        return HomebrewCleanupPreview(items: items, bytes: total ?? items.compactMap(\.bytes).reduce(0, +))
    }

    /// "4.2MB", "640B", "17.4KB", "2GB" as Homebrew prints them: decimal
    /// units (1 KB = 1,000 bytes), as its Formatter.disk_usage_readable does.
    static func parseSize(_ text: some StringProtocol) -> Int64? {
        let text = text.trimmingCharacters(in: .whitespaces).uppercased()
        let units: [(String, Double)] = [("TB", 1e12), ("GB", 1e9), ("MB", 1e6), ("KB", 1e3), ("B", 1)]
        guard let (unit, scale) = units.first(where: { text.hasSuffix($0.0) }),
              let number = Double(text.dropLast(unit.count).trimmingCharacters(in: .whitespaces)), number >= 0 else { return nil }
        return Int64((number * scale).rounded())
    }

    /// How a real autoremove or cleanup went, in a sentence.
    static func extrasFailure(_ output: String, command: String) -> (message: String, command: String?) {
        let lower = output.lowercased()
        if ["sudo", "a terminal is required", "password:", "no tty present", "askpass", "administrator privileges"].contains(where: lower.contains) {
            return ("Homebrew needs your administrator password for this, which it can only ask for in Terminal. Run this command there:", command)
        }
        let rows = lines(output).filter { !$0.isEmpty }
        let error = rows.last { $0.hasPrefix("Error:") } ?? rows.last ?? "brew exited with an error."
        return ("Couldn't run \(command). \(String(error.prefix(600)))", nil)
    }

    // MARK: Saved orphans and cleanup previews

    struct ExtrasCache: Codable, Sendable {
        static let currentVersion = 1
        var version = ExtrasCache.currentVersion
        var prefix: String
        var date: Date
        var orphans: [String]?
        var oldVersions: HomebrewCleanupPreview?
        var fullCleanup: HomebrewCleanupPreview?
    }

    static let extrasCacheFile = Paths.supportDir + "/homebrew-extras.json"

    static func loadExtras(prefix: String, from path: String = extrasCacheFile) -> ExtrasCache? {
        guard let data = FileManager.default.contents(atPath: path),
              let cache = try? JSONDecoder().decode(ExtrasCache.self, from: data),
              cache.version == ExtrasCache.currentVersion, cache.prefix == prefix else { return nil }
        return cache
    }

    /// After a cleanup from outside the Homebrew page: what it said would
    /// go is gone, and only Homebrew can say what's left.
    static func forgetPreviews(at path: String = extrasCacheFile) {
        guard let data = FileManager.default.contents(atPath: path),
              var cache = try? JSONDecoder().decode(ExtrasCache.self, from: data) else { return }
        cache.oldVersions = nil
        cache.fullCleanup = nil
        saveExtras(cache, to: path)
    }

    static func saveExtras(_ cache: ExtrasCache, to path: String = extrasCacheFile) {
        guard let data = try? JSONEncoder().encode(cache) else { return }
        try? FileManager.default.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        try? data.write(to: URL(fileURLWithPath: path), options: .atomic)
    }
}

/// What `brew cleanup` would remove: old versions of installed packages
/// (in the Cellar and Caskroom) and downloads in Homebrew's cache.
struct HomebrewCleanupPreview: Codable, Sendable, Hashable {
    struct Item: Codable, Sendable, Hashable, Identifiable {
        let path: String
        /// What Homebrew says it takes; nil for broken links and empty folders.
        let bytes: Int64?
        /// For a folder, how many files are in it.
        let files: Int?
        var id: String { path }

        /// An installed version rather than a download: it's in the Cellar
        /// or Caskroom of `prefix`.
        func isOldVersion(prefix: String) -> Bool {
            path.hasPrefix(prefix + "/Cellar/") || path.hasPrefix(prefix + "/Caskroom/")
        }
    }

    var items: [Item] = []
    /// Homebrew's own total, or the items' sizes added up.
    var bytes: Int64 = 0

    var paths: [String] { items.map(\.path) }
    var isEmpty: Bool { items.isEmpty }

    /// Old versions of installed packages, by path.
    func oldVersions(prefix: String) -> [Item] { items.filter { $0.isOldVersion(prefix: prefix) } }
    /// Downloads and other cached files.
    func downloads(prefix: String) -> [Item] { items.filter { !$0.isOldVersion(prefix: prefix) } }
}

struct GitWorktree: Identifiable, Hashable, Sendable {
    let path: String
    let head: String
    let branch: String?
    let isMain: Bool
    let locked: Bool
    let prunable: Bool
    var id: String { path }
    var label: String { branch?.replacingOccurrences(of: "refs/heads/", with: "") ?? "Detached HEAD" }
}

enum GitWorktrees {
    static let executable = "/usr/bin/git"
    /// Status checks of one worktree; a huge or stuck one mustn't hold up the rest.
    static let checkTimeout: Duration = .seconds(10)

    /// A repository's own config can name commands for Git to run (a file
    /// watcher, hooks, and through a missing object, a remote's transport).
    /// Ballast looks at repositories it merely found on the disk, so none of
    /// those may run. Filters are handled by `filterOverrides`.
    private static let inert = ["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null"]

    private static func environment(path: String) -> [String: String] {
        CommandEnvironment.tools(path: path).merging(["GIT_NO_LAZY_FETCH": "1"]) { $1 }
    }

    static func git(_ repository: String, _ arguments: [String], timeout: Duration = .seconds(600)) throws -> String {
        try ToolCommand.checked(CommandRunner.runSync(executable, ["-C", repository] + inert + arguments, timeout: timeout,
                                                      environment: environment(path: CommandEnvironment.path())), executable: executable)
    }

    static func gitOutput(_ repository: String, _ arguments: [String], timeout: Duration = .seconds(600)) async throws -> String {
        let environment = environment(path: await CommandEnvironment.resolvedPath())
        return try ToolCommand.checked(await CommandRunner.run(executable, ["-C", repository] + inert + arguments, timeout: timeout,
                                                               environment: environment), executable: executable)
    }

    private static let configArguments = ["config", "--list", "--show-scope", "--name-only", "-z"]

    /// Turns off the filters a repository's own config defines, since
    /// comparing a changed file runs them. The user's global ones (Git LFS)
    /// stay. A file that then compares as changed only blocks a removal.
    /// `listing` is NUL-separated scope and name pairs.
    static func filterOverrides(_ listing: String) throws -> [String] {
        let fields = listing.split(separator: "\0", omittingEmptySubsequences: false).map(String.init)
        var drivers: Set<String> = []
        for index in stride(from: 0, to: fields.count - 1, by: 2) where ["local", "worktree"].contains(fields[index]) {
            let name = fields[index + 1]
            guard name.hasPrefix("filter."), let dot = name.lastIndex(of: "."), dot > name.startIndex else { continue }
            drivers.insert(String(name[..<dot]))
        }
        // `-c` ends the name at the first "=", so such a filter can't be turned off.
        guard !drivers.contains(where: { $0.contains("=") }) else {
            throw ToolFailure(message: "This repository's Git config defines a filter Ballast can't turn off, so it wasn't checked.")
        }
        return drivers.sorted().flatMap { ["-c", "\($0).clean=", "-c", "\($0).process=", "-c", "\($0).required=false"] }
    }

    static func list(_ repository: String) throws -> [GitWorktree] {
        parse(try git(repository, ["worktree", "list", "--porcelain", "-z"], timeout: checkTimeout))
    }

    static func listAsync(_ repository: String) async throws -> [GitWorktree] {
        parse(try await gitOutput(repository, ["worktree", "list", "--porcelain", "-z"], timeout: checkTimeout))
    }

    /// NUL records preserve paths containing spaces, newlines and quotes.
    static func parse(_ text: String) -> [GitWorktree] {
        text.components(separatedBy: "\0\0").filter { !$0.isEmpty }.enumerated().compactMap { index, record in
            let fields = record.components(separatedBy: "\0")
            guard let path = fields.first, path.hasPrefix("worktree ") else { return nil }
            return GitWorktree(path: String(path.dropFirst(9)),
                               head: fields.first { $0.hasPrefix("HEAD ") }.map { String($0.dropFirst(5)) } ?? "",
                               branch: fields.first { $0.hasPrefix("branch ") }.map { String($0.dropFirst(7)) },
                               isMain: index == 0,
                               locked: fields.contains { $0 == "locked" || $0.hasPrefix("locked ") },
                               prunable: fields.contains { $0 == "prunable" || $0.hasPrefix("prunable ") })
        }
    }

    // `--no-optional-locks` keeps Ballast from taking index.lock in a
    // worktree an agent is working in. Ignored files are listed separately:
    // nearly every worktree has build output, which mustn't block removal.
    // Git would look inside submodules with their own config; it refuses to
    // remove a worktree that has any, so their state doesn't matter here.
    private static let statusArguments = ["--no-optional-locks", "status", "--porcelain", "-z", "-uall", "--ignored=no",
                                           "--ignore-submodules=dirty"]
    private static let ignoredArguments = ["--no-optional-locks", "ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"]
    private static let detachedArguments = ["for-each-ref", "--contains", "HEAD", "--format=%(refname)", "refs/heads", "refs/remotes", "refs/tags"]

    /// Why this worktree can't be removed without Git commands, or nil.
    static func check(_ worktree: GitWorktree) throws -> String? {
        if let reason = precheck(worktree) { return reason }
        let filters = try filterOverrides(git(worktree.path, configArguments, timeout: checkTimeout))
        let status = try git(worktree.path, filters + statusArguments, timeout: checkTimeout)
        let ignored = status.isEmpty ? try git(worktree.path, ignoredArguments, timeout: checkTimeout) : ""
        let refs = status.isEmpty && worktree.branch == nil ? try git(worktree.path, detachedArguments, timeout: checkTimeout) : nil
        return verdict(worktree, status: status, ignored: ignored, detachedRefs: refs)
    }

    static func checkAsync(_ worktree: GitWorktree) async throws -> String? {
        if let reason = precheck(worktree) { return reason }
        let filters = try filterOverrides(await gitOutput(worktree.path, configArguments, timeout: checkTimeout))
        let status = try await gitOutput(worktree.path, filters + statusArguments, timeout: checkTimeout)
        let ignored = status.isEmpty ? try await gitOutput(worktree.path, ignoredArguments, timeout: checkTimeout) : ""
        let refs = status.isEmpty && worktree.branch == nil ? try await gitOutput(worktree.path, detachedArguments, timeout: checkTimeout) : nil
        return verdict(worktree, status: status, ignored: ignored, detachedRefs: refs)
    }

    private static func precheck(_ worktree: GitWorktree) -> String? {
        if worktree.isMain { return "The main working tree stays in place. Use Clean Build Files to reclaim generated files." }
        let safety = SafetyCheck.assess(worktree.path, isDirectory: true, apps: AppInventory(running: [], installed: []))
        if safety.level == .blocked || safety.level == .quitFirst { return safety.reason }
        if worktree.locked { return "Locked by Git. Unlock it in your terminal after reviewing why it was locked." }
        if worktree.prunable { return "The directory is missing. Review and prune its registration with Git." }
        return nil
    }

    /// The decision, from Git's output. Changed and untracked files block
    /// removal; ignored files only when they aren't rebuildable build output.
    static func verdict(_ worktree: GitWorktree, status: String, ignored: String, detachedRefs: String?) -> String? {
        if !status.isEmpty { return "Contains changed or untracked files. Review them before removing this worktree." }
        let kept = ignoredKeepers(ignored, root: worktree.path)
        if !kept.isEmpty {
            let names = kept.prefix(3).joined(separator: ", ") + (kept.count > 3 ? ", …" : "")
            return "Contains ignored files that aren't build output (\(names)). Review them before removing this worktree."
        }
        if worktree.branch == nil, detachedRefs?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true {
            return "Detached commits have no branch or tag. Create a branch before removing this worktree."
        }
        return nil
    }

    /// Ignored entries worth keeping: anything but recognized build folders
    /// (node_modules, .build, DerivedData…) and Finder's .DS_Store.
    static func ignoredKeepers(_ listing: String, root: String) -> [String] {
        let base = URL(fileURLWithPath: root)
        return listing.split(separator: "\0").map(String.init).filter { entry in
            let name = entry.split(separator: "/").last.map(String.init) ?? entry
            if name == ".DS_Store" { return false }
            guard entry.hasSuffix("/"), !entry.split(separator: "/").contains("..") else { return true }
            return !Catalog.isProjectArtifact(base.appendingPathComponent(entry).standardizedFileURL)
        }
    }

    /// Re-list and re-check just before removal. Never force, delete branches,
    /// prune unrelated registrations, or bypass the generic cleaner's policy.
    static func remove(_ worktree: GitWorktree, repository: String) throws {
        guard let current = try list(repository).first(where: { $0.path == worktree.path }), current.head == worktree.head,
              current.branch == worktree.branch else {
            throw ToolFailure(message: "This worktree changed. Refresh and review it again.")
        }
        if let reason = try check(current) { throw ToolFailure(message: reason) }
        // Git checks the worktree once more itself.
        let filters = try filterOverrides(git(current.path, configArguments, timeout: checkTimeout))
        _ = try git(repository, filters + ["worktree", "remove", "--", current.path], timeout: .seconds(300))
    }

    static func removeAsync(_ worktree: GitWorktree, repository: String) async throws {
        guard let current = try await listAsync(repository).first(where: { $0.path == worktree.path }), current.head == worktree.head,
              current.branch == worktree.branch else {
            throw ToolFailure(message: "This worktree changed. Refresh and review it again.")
        }
        if let reason = try await checkAsync(current) { throw ToolFailure(message: reason) }
        let filters = try filterOverrides(await gitOutput(current.path, configArguments, timeout: checkTimeout))
        _ = try await gitOutput(repository, filters + ["worktree", "remove", "--", current.path], timeout: .seconds(300))
    }

    /// Only ignored, recognized build folders are offered for cleanup. Git's
    /// directory listing avoids traversing dependency trees or repository data.
    static func buildFolders(_ worktree: GitWorktree) throws -> [URL] {
        guard !worktree.locked, !worktree.prunable else {
            throw ToolFailure(message: "Unlock or restore this worktree before cleaning its build files.")
        }
        return folders(try git(worktree.path, ["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"],
                               timeout: .seconds(60)), root: worktree.path)
    }

    static func buildFoldersAsync(_ worktree: GitWorktree) async throws -> [URL] {
        guard !worktree.locked, !worktree.prunable else {
            throw ToolFailure(message: "Unlock or restore this worktree before cleaning its build files.")
        }
        let listing = try await gitOutput(worktree.path, ["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"],
                                          timeout: .seconds(60))
        return await Task.detached(priority: .userInitiated) { folders(listing, root: worktree.path) }.value
    }

    private static func folders(_ listing: String, root path: String) -> [URL] {
        let root = URL(fileURLWithPath: path).resolvingSymlinksInPath()
        return listing.split(separator: "\0").compactMap { entry in
            let relative = String(entry)
            guard relative.hasSuffix("/"), !relative.split(separator: "/").contains("..") else { return nil }
            let url = root.appendingPathComponent(relative).standardizedFileURL
            guard url.resolvingSymlinksInPath().path == url.path,
                  url.path.hasPrefix(root.path + "/"), Catalog.isProjectArtifact(url) else { return nil }
            return url
        }
    }

    // MARK: Repositories

    /// Repositories from the disk index that look like the user's own:
    /// not Homebrew's taps, tool installs in hidden folders, dependencies
    /// or caches. Most recently used first.
    static func indexedRepositories() throws -> [String] {
        guard FileManager.default.fileExists(atPath: Paths.index) else { return [] }
        let db = try IndexDB(path: Paths.index, mode: .read)
        let found = try db.rows(named: [".git"]).compactMap { row -> String? in
            guard let parent = row.parent else { return nil }
            let path = Paths.display(try db.path(of: parent))
            return isCandidate(path) ? path : nil
        }
        return byActivity(found.filter(exists))
    }

    /// Whether a repository found on disk is worth listing.
    static func isCandidate(_ path: String, home: String = NSHomeDirectory()) -> Bool {
        let excludedRoots = [home + "/Library", "/Library", "/System", "/Applications", "/private", "/usr", "/opt/homebrew", "/Volumes/Recovery"]
        if excludedRoots.contains(where: { path == $0 || path.hasPrefix($0 + "/") }) { return false }
        let components = path.split(separator: "/").map(String.init)
        let skipped: Set<String> = ["node_modules", "Pods", "Carthage", "vendor", "bower_components", "site-packages", "DerivedData", "Taps"]
        return !components.contains { $0.hasPrefix(".") || skipped.contains($0) }
    }

    static func exists(_ repository: String) -> Bool {
        FileManager.default.fileExists(atPath: repository + "/.git")
    }

    /// When the repository was last worked in: commits, checkouts, staging.
    static func lastActivity(_ repository: String) -> Date {
        ["/.git/index", "/.git/HEAD", "/.git/logs/HEAD", "/.git"].compactMap { suffix -> Date? in
            var st = stat()
            guard lstat(repository + suffix, &st) == 0 else { return nil }
            return Date(timeIntervalSince1970: TimeInterval(st.st_mtimespec.tv_sec))
        }.max() ?? .distantPast
    }

    static func byActivity(_ repositories: [String]) -> [String] {
        let dates = Dictionary(repositories.map { ($0, lastActivity($0)) }, uniquingKeysWith: { first, _ in first })
        return Array(Set(repositories)).sorted { lhs, rhs in
            let left = dates[lhs] ?? .distantPast, right = dates[rhs] ?? .distantPast
            return left == right ? lhs < rhs : left > right
        }
    }
}

/// Homebrew and Worktrees keep separate state, so work in one never holds
/// up or hides the other. A request made while something runs joins it or
/// waits its turn; nothing is dropped. Leaving a screen never abandons a
/// running tool, and every long operation can be cancelled.
@MainActor @Observable final class DeveloperToolsModel {
    static let shared = DeveloperToolsModel()

    /// One section's feedback line.
    struct Status: Equatable {
        /// What's running, for the progress line.
        var activity: String?
        var message: String?
        var failure: String?
        /// A command to run in Terminal, when Ballast can't do it itself.
        var command: String?
        var canCancel = false
        var isEmpty: Bool { activity == nil && message == nil && failure == nil }
    }

    // MARK: Homebrew

    private(set) var packages: [BrewPackage] = [] {
        didSet {
            updateCount = packages.count(where: \.outdated)
            orphanCount = packages.count(where: \.orphaned)
        }
    }
    private(set) var updateCount = 0
    private(set) var orphanCount = 0
    /// The rows on screen are real: a saved inventory or the install
    /// receipts were read. Until then the screen shows progress, not "empty".
    private(set) var brewLoaded = false
    /// Package id → what's happening to it ("Updating…", "Waiting…").
    private(set) var pendingChanges: [String: String] = [:]
    private var loadActivity: String?
    private var refreshActivity: String?
    private var changeActivity: String?
    private var brewMessage: String?
    private var brewFailure: String?
    private var brewCommand: String?
    @ObservationIgnored private var loadTask: Task<Void, Never>?
    @ObservationIgnored private var refreshTask: Task<Void, Never>?
    @ObservationIgnored private var refreshToken = UUID()
    @ObservationIgnored private var changeTail: Task<Void, Never>?
    @ObservationIgnored private var changeTasks: [String: Task<Void, Never>] = [:]
    @ObservationIgnored private var fingerprint: String?

    var brew: Status {
        Status(activity: changeActivity ?? loadActivity ?? refreshActivity, message: brewMessage, failure: brewFailure,
               command: brewCommand, canCancel: changeActivity != nil || refreshActivity != nil)
    }

    /// Shows the saved inventory at once, then re-reads install receipts if
    /// anything changed on disk, then checks updates, sizes and descriptions
    /// in the background. A call during a load joins it.
    func loadBrew(force: Bool = false) async {
        if let loadTask {
            await loadTask.value
            guard force else { return }
        }
        guard let executable = Homebrew.executable else {
            brewFailure = "Homebrew wasn't found in /opt/homebrew or /usr/local."
            brewLoaded = true
            return
        }
        let task = Task { await readInventory(prefix: Homebrew.prefix(for: executable), force: force) }
        loadTask = task
        await task.value
        loadTask = nil
    }

    private func readInventory(prefix: String, force: Bool) async {
        if !brewLoaded { loadActivity = "Reading installed packages…" }
        defer { loadActivity = nil }
        if !brewLoaded, let cache = await Task.detached(priority: .userInitiated, operation: { Homebrew.loadCache(prefix: prefix) }).value {
            packages = cache.packages
            fingerprint = cache.fingerprint
            brewLoaded = true
        }
        let previous = packages
        let known = force ? nil : fingerprint
        let (current, fresh) = await Task.detached(priority: .userInitiated) { () -> (String, [BrewPackage]?) in
            let current = Homebrew.fingerprint(prefix: prefix)
            guard current != known else { return (current, nil) }
            return (current, Homebrew.merge(Homebrew.inventory(prefix: prefix), keeping: previous))
        }.value
        if let fresh { packages = fresh }
        fingerprint = current
        brewLoaded = true
        refresh(prefix: prefix)
    }

    /// Contacts Homebrew for new versions (`brew update`), then rechecks.
    func checkForUpdates() {
        guard let executable = Homebrew.executable else { return }
        dismissBrewFeedback()
        refresh(prefix: Homebrew.prefix(for: executable), update: true)
    }

    /// Background enrichment. A new request replaces the running one.
    private func refresh(prefix: String, update: Bool = false) {
        refreshTask?.cancel()
        let token = UUID()
        refreshToken = token
        refreshTask = Task { await enrich(prefix: prefix, update: update, token: token) }
    }

    private func enrich(prefix: String, update: Bool, token: UUID) async {
        defer {
            if refreshToken == token {
                refreshActivity = nil
                refreshTask = nil
            }
        }
        guard let executable = Homebrew.executable else { return }
        refreshActivity = "Measuring package sizes…"
        let snapshot = packages
        let measured = await Task.detached(priority: .utility) { Homebrew.measure(snapshot, prefix: prefix) }.value
        guard !Task.isCancelled else { return }
        packages = Self.sizes(from: measured, into: packages)
        do {
            if update {
                refreshActivity = "Updating Homebrew's package list…"
                _ = try await ToolCommand.output(executable, ["update"], timeout: .seconds(300))
            }
            refreshActivity = "Checking for updates…"
            let result = try await CommandRunner.run(executable, ["outdated", "--json=v2"], timeout: .seconds(60))
            guard result.succeeded else {
                let detail = result.tail()
                throw ToolFailure(message: detail.isEmpty ? "brew exited with status \(result.status)." : detail)
            }
            packages = Homebrew.apply(try Homebrew.parseOutdated(result.stdout), to: packages)
            if update { brewMessage = updateCount == 0 ? "Everything is up to date." : "\(updateCount) update\(updateCount == 1 ? "" : "s") available." }
        } catch is CancellationError {
            return
        } catch {
            brewFailure = "Couldn't check for updates: \(error.localizedDescription)"
        }
        if packages.contains(where: { $0.description.isEmpty }) {
            refreshActivity = "Reading descriptions…"
            if let result = try? await CommandRunner.run(executable, ["info", "--json=v2", "--installed"], timeout: .seconds(120), quality: .utility),
               result.succeeded, let details = try? Homebrew.parse(result.stdout) {
                packages = Homebrew.apply(details: details, to: packages)
            }
            guard !Task.isCancelled else { return }
        }
        let rows = packages
        fingerprint = await Task.detached(priority: .utility) { () -> String in
            let current = Homebrew.fingerprint(prefix: prefix)
            Homebrew.saveCache(Homebrew.Cache(prefix: prefix, fingerprint: current, packages: rows))
            return current
        }.value
    }

    /// Sizes measured for a snapshot, applied to the rows as they are now.
    private static func sizes(from measured: [BrewPackage], into packages: [BrewPackage]) -> [BrewPackage] {
        let byID = Dictionary(measured.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return packages.map { package in
            guard let size = byID[package.id], size.installed == package.installed else { return package }
            var package = package
            package.bytes = size.bytes
            package.lastUsed = size.lastUsed
            if size.oldVersions == package.oldVersions { package.oldVersionBytes = size.oldVersionBytes }
            return package
        }
    }

    /// Queues an upgrade or uninstall; changes run one at a time.
    func changePackage(_ package: BrewPackage, uninstall: Bool) {
        guard let executable = Homebrew.executable, pendingChanges[package.id] == nil else { return }
        pendingChanges[package.id] = "Waiting…"
        let previous = changeTail
        let task = Task {
            await previous?.value
            await perform(package, uninstall: uninstall, executable: executable)
        }
        changeTail = task
        changeTasks[package.id] = task
    }

    private func perform(_ package: BrewPackage, uninstall: Bool, executable: String) async {
        defer {
            pendingChanges[package.id] = nil
            changeTasks[package.id] = nil
            if changeTasks.isEmpty { changeActivity = nil }
        }
        guard !Task.isCancelled else { return }
        let verb = uninstall ? "uninstall" : "upgrade"
        let prefix = Homebrew.prefix(for: executable)
        pendingChanges[package.id] = uninstall ? "Uninstalling…" : "Updating…"
        changeActivity = "\(uninstall ? "Uninstalling" : "Updating") \(package.name)…"
        dismissBrewFeedback()
        do {
            let result = try await CommandRunner.run(executable, Homebrew.arguments(verb, package: package), timeout: .seconds(1800))
            if result.succeeded {
                brewMessage = "\(package.name) \(uninstall ? "uninstalled" : "updated")."
            } else {
                let failure = Homebrew.failure(result.errors + "\n" + result.output, verb: verb, package: package)
                brewFailure = failure.message
                brewCommand = failure.command
            }
        } catch is CancellationError {
            brewMessage = "Stopped. Homebrew may have finished part of the \(verb); the list shows what's installed now."
        } catch {
            brewFailure = error.localizedDescription
        }
        // Only rows whose receipts changed are replaced (an upgrade can also
        // upgrade dependencies); everything else keeps what's known about it.
        let previous = packages
        packages = await Task.detached(priority: .userInitiated) {
            Homebrew.merge(Homebrew.inventory(prefix: prefix), keeping: previous)
        }.value
        refresh(prefix: prefix)
        // An upgrade leaves an old version behind (installs run without
        // brew's own cleanup) and an uninstall changes what's unneeded:
        // once the queue is done, read the extras' figures again if shown.
        if orphans != nil || oldVersions != nil, changeTasks.keys.allSatisfy({ $0 == package.id }) {
            Task { await loadExtras(force: true) }
        }
    }

    func cancelBrew() {
        refreshTask?.cancel()
        for task in changeTasks.values { task.cancel() }
    }

    func dismissBrewFeedback() {
        brewMessage = nil
        brewFailure = nil
        brewCommand = nil
    }

    // MARK: Homebrew extras: unneeded dependencies, old versions, downloads

    /// Formulae `brew autoremove` would uninstall: dependencies nothing
    /// installed needs any more. Nil until known (from the saved copy or
    /// brew), [] when there are none.
    private(set) var orphans: [String]?
    /// What `brew cleanup` would remove: old versions of installed
    /// packages and outdated downloads. Nil until known.
    private(set) var oldVersions: HomebrewCleanupPreview?
    /// What the stronger `brew cleanup -s --prune=all` would remove: the
    /// same plus every download in Homebrew's cache. Nil until known.
    private(set) var fullCleanup: HomebrewCleanupPreview?
    /// When brew last confirmed the figures above; nil while they're only
    /// the saved copy from an earlier launch, or not known at all.
    private(set) var extrasCheckedAt: Date?
    /// Asking brew for `orphans`, then for the two cleanup previews. Not
    /// tied to the package list's loading: either can show while the
    /// other is still being read.
    private(set) var isLoadingOrphans = false
    private(set) var isLoadingCleanup = false
    /// A real `brew autoremove` or `brew cleanup` is running or waiting
    /// for a package change to finish.
    private(set) var isRemovingOrphans = false
    private(set) var isCleaningUp = false
    private var extrasActivity: String?
    private var extrasMessage: String?
    private var extrasFailure: String?
    private var extrasCommand: String?
    /// The failure the last read of the figures showed, if it failed.
    @ObservationIgnored private var extrasLoadFailure: String?
    @ObservationIgnored private var extrasTask: Task<Void, Never>?
    @ObservationIgnored private var extrasChange: Task<Void, Never>?

    /// The extras' feedback line, separate from the package list's.
    var extras: Status {
        Status(activity: extrasActivity, message: extrasMessage, failure: extrasFailure, command: extrasCommand,
               canCancel: extrasActivity != nil || isLoadingOrphans || isLoadingCleanup)
    }

    /// Shows the saved figures at once, then asks brew (dry runs only) and
    /// saves what it says. A call during a load joins it; `force` then
    /// starts another once it's done.
    func loadExtras(force: Bool = false) async {
        if let running = extrasTask {
            await running.value
            guard force else { return }
            // Join a read another forced call started meanwhile. The one
            // just awaited can still be in `extrasTask` (its caller clears
            // it after this resumes); it read too early, so read again.
            if let again = extrasTask, again != running {
                await again.value
                return
            }
        }
        guard let executable = Homebrew.executable else {
            extrasFailure = "Homebrew wasn't found in /opt/homebrew or /usr/local."
            return
        }
        let task = Task { await readExtras(executable: executable, prefix: Homebrew.prefix(for: executable)) }
        extrasTask = task
        await task.value
        if extrasTask == task { extrasTask = nil }
    }

    private func readExtras(executable: String, prefix: String) async {
        if orphans == nil, oldVersions == nil,
           let cache = await Task.detached(priority: .userInitiated, operation: { Homebrew.loadExtras(prefix: prefix) }).value {
            orphans = cache.orphans
            oldVersions = cache.oldVersions
            fullCleanup = cache.fullCleanup
        }
        isLoadingOrphans = true
        isLoadingCleanup = true
        defer {
            isLoadingOrphans = false
            isLoadingCleanup = false
        }
        let environment = Homebrew.extrasEnvironment(CommandEnvironment.tools(path: await CommandEnvironment.resolvedPath()))
        do {
            orphans = Homebrew.parseAutoremove(try await Self.dryRun(executable, Homebrew.autoremoveArguments, environment))
            isLoadingOrphans = false
            oldVersions = Homebrew.parseCleanup(try await Self.dryRun(executable, Homebrew.cleanupArguments(downloads: false), environment))
            fullCleanup = Homebrew.parseCleanup(try await Self.dryRun(executable, Homebrew.cleanupArguments(downloads: true), environment))
        } catch is CancellationError {
            return
        } catch {
            let failure = "Couldn't ask Homebrew what it can clean up: \(error.localizedDescription)"
            extrasFailure = failure
            extrasLoadFailure = failure
            return
        }
        // A failed read's message goes once a read works; a failed
        // autoremove or cleanup's stays until dismissed.
        if let stale = extrasLoadFailure, extrasFailure == stale { extrasFailure = nil }
        extrasLoadFailure = nil
        extrasCheckedAt = .now
        let cache = Homebrew.ExtrasCache(prefix: prefix, date: .now, orphans: orphans, oldVersions: oldVersions, fullCleanup: fullCleanup)
        await Task.detached(priority: .utility) { Homebrew.saveExtras(cache) }.value
    }

    /// stdout of a dry run; brew's warnings go to stderr and are ignored.
    private nonisolated static func dryRun(_ executable: String, _ arguments: [String],
                                           _ environment: [String: String]) async throws -> String {
        let result = try await CommandRunner.run(executable, arguments + ["--dry-run"], timeout: .seconds(120),
                                                 environment: environment, quality: .utility)
        guard result.succeeded else {
            let detail = result.tail()
            throw ToolFailure(message: detail.isEmpty ? "brew exited with status \(result.status)." : detail)
        }
        return result.output
    }

    /// Runs `brew autoremove`, after any package change in progress.
    func removeOrphans() async {
        await runExtras(Homebrew.autoremoveArguments, activity: "Removing unneeded dependencies…", cleanup: false) { output in
            let removed = Homebrew.parseAutoremove(output)
            return removed.isEmpty ? "There were no unneeded dependencies to remove."
                : "Removed \(removed.count) unneeded \(removed.count == 1 ? "dependency" : "dependencies")."
        }
    }

    /// Runs `brew cleanup`, or with `downloads` the stronger
    /// `brew cleanup -s --prune=all` (see `fullCleanup`), after any package
    /// change in progress.
    func cleanupOldVersions(downloads: Bool) async {
        let activity = downloads ? "Removing old versions and downloads…" : "Removing old versions…"
        await runExtras(Homebrew.cleanupArguments(downloads: downloads), activity: activity, cleanup: true) { output in
            let freed = Homebrew.parseCleanup(output).bytes
            return freed > 0 ? "Freed about \(freed.formatted(.byteCount(style: .file)))." : "There was nothing to clean up."
        }
    }

    func cancelExtras() {
        extrasTask?.cancel()
        extrasChange?.cancel()
    }

    func dismissExtrasFeedback() {
        extrasMessage = nil
        extrasFailure = nil
        extrasCommand = nil
    }

    /// Changes run one at a time with package upgrades and uninstalls
    /// (brew locks), then the package list and the figures are read again.
    private func runExtras(_ arguments: [String], activity: String, cleanup: Bool,
                           done: @escaping @MainActor (String) -> String) async {
        guard let executable = Homebrew.executable, extrasChange == nil else { return }
        if cleanup { isCleaningUp = true } else { isRemovingOrphans = true }
        let previous = changeTail
        let task = Task {
            await previous?.value
            await performExtras(arguments, executable: executable, activity: activity, done: done)
        }
        changeTail = task
        extrasChange = task
        await task.value
        if extrasChange == task { extrasChange = nil }
        if cleanup { isCleaningUp = false } else { isRemovingOrphans = false }
    }

    private func performExtras(_ arguments: [String], executable: String, activity: String,
                               done: @MainActor (String) -> String) async {
        defer { extrasActivity = nil }
        guard !Task.isCancelled else { return }
        let prefix = Homebrew.prefix(for: executable)
        let command = "brew " + arguments.joined(separator: " ")
        extrasActivity = activity
        dismissExtrasFeedback()
        do {
            let environment = Homebrew.extrasEnvironment(CommandEnvironment.tools(path: await CommandEnvironment.resolvedPath()))
            let result = try await CommandRunner.run(executable, arguments, timeout: .seconds(1800), environment: environment)
            if result.succeeded {
                extrasMessage = done(result.output)
            } else {
                let failure = Homebrew.extrasFailure(result.errors + "\n" + result.output, command: command)
                extrasFailure = failure.message
                extrasCommand = failure.command
            }
        } catch is CancellationError {
            extrasMessage = "Stopped. Homebrew may have finished part of it; the figures show what's left."
        } catch {
            extrasFailure = error.localizedDescription
        }
        // Autoremove uninstalls packages and cleanup removes old versions:
        // rows whose receipts changed are replaced, then sizes and the
        // figures are read again, without holding up the next change.
        let previousPackages = packages
        packages = await Task.detached(priority: .userInitiated) {
            Homebrew.merge(Homebrew.inventory(prefix: prefix), keeping: previousPackages)
        }.value
        refresh(prefix: prefix)
        Task { await loadExtras(force: true) }
    }

    // MARK: Worktrees

    enum WorktreeState: Equatable, Sendable {
        case checking
        case removable
        case blocked(String)
        case removing
    }

    private static let repositoriesKey = "worktreeRepositories"
    private static let addedKey = "worktreeRepositoriesAdded"
    private static let selectedKey = "worktreeRepository"

    /// Most recently used first.
    private(set) var repositories: [String]
    private(set) var repository: String
    private(set) var worktrees: [GitWorktree] = []
    private(set) var states: [String: WorktreeState] = [:]
    /// The current repository's list was read (or failed to read).
    private(set) var worktreesLoaded = false
    private(set) var discovered = false
    private var loadingWorktrees = false
    private var discovering = false
    private var removing: String?
    private var gitMessage: String?
    private var gitFailure: String?
    @ObservationIgnored private var added: Set<String>
    @ObservationIgnored private var worktreeTask: Task<Void, Never>?
    @ObservationIgnored private var worktreeToken = UUID()
    @ObservationIgnored private var discoverTask: Task<Void, Never>?
    @ObservationIgnored private var removeTail: Task<Void, Never>?
    @ObservationIgnored private var removeTasks: [String: Task<Void, Never>] = [:]

    init() {
        let defaults = UserDefaults.standard
        let added = Set(defaults.stringArray(forKey: Self.addedKey) ?? [])
        self.added = added
        // Earlier versions saved every indexed repository, taps and caches included.
        repositories = (defaults.stringArray(forKey: Self.repositoriesKey) ?? [])
            .filter { GitWorktrees.isCandidate($0) || added.contains($0) }
        repository = defaults.string(forKey: Self.selectedKey) ?? ""
    }

    var git: Status {
        let checking = states.values.count { $0 == .checking }
        let activity = removing.map { "Removing \($0)…" }
            ?? (loadingWorktrees ? "Reading worktrees…" : nil)
            ?? (checking > 0 ? "Checking \(checking) worktree\(checking == 1 ? "" : "s")…" : nil)
            ?? (discovering ? "Finding repositories in the disk index…" : nil)
        return Status(activity: activity, message: gitMessage, failure: gitFailure,
                      canCancel: removing != nil || loadingWorktrees || checking > 0)
    }

    /// Nothing to list yet, but something is on its way.
    var isReadingWorktrees: Bool { loadingWorktrees || (discovering && repository.isEmpty) }

    func state(of tree: GitWorktree) -> WorktreeState { states[tree.path] ?? .checking }

    /// Lists the repository's worktrees at once, then checks them a few at
    /// a time. Choosing another repository replaces a load in progress.
    func loadWorktrees(_ path: String, addedByUser: Bool = false) async {
        worktreeTask?.cancel()
        let token = UUID()
        worktreeToken = token
        let task = Task { await readWorktrees(path, addedByUser: addedByUser, token: token) }
        worktreeTask = task
        await task.value
    }

    /// A load that a newer one replaced leaves the shared state to it.
    private func readWorktrees(_ path: String, addedByUser: Bool, token: UUID) async {
        func current() -> Bool { worktreeToken == token }
        defer {
            if current() {
                loadingWorktrees = false
                // Cancelled checks leave rows waiting; say so instead of
                // showing "Checking…" (and a Cancel that does nothing) forever.
                for (path, state) in states where state == .checking {
                    states[path] = .blocked("Check stopped. Refresh to check this worktree again.")
                }
            }
        }
        if path != repository && !worktrees.contains(where: { $0.path == path }) {
            worktrees = []
            states = [:]
        }
        repository = path
        loadingWorktrees = true
        gitFailure = nil
        let trees: [GitWorktree]
        do {
            trees = try await GitWorktrees.listAsync(path)
        } catch is CancellationError {
            return
        } catch {
            guard current() else { return }
            gitFailure = error.localizedDescription
            worktrees = []
            states = [:]
            worktreesLoaded = true
            return
        }
        guard !Task.isCancelled, current() else { return }
        worktrees = trees
        states = Dictionary(trees.map { ($0.path, WorktreeState.checking) }, uniquingKeysWith: { first, _ in first })
        repository = trees.first?.path ?? path
        remember(repository, addedByUser: addedByUser)
        loadingWorktrees = false
        worktreesLoaded = true
        await withTaskGroup(of: (String, WorktreeState).self) { group in
            var queue = trees.makeIterator()
            for _ in 0..<4 {
                guard let tree = queue.next() else { break }
                group.addTask { (tree.path, await Self.verdict(for: tree)) }
            }
            for await (path, state) in group {
                if Task.isCancelled || !current() {
                    group.cancelAll()
                    continue
                }
                if states[path] == .checking { states[path] = state }
                if let tree = queue.next() { group.addTask { (tree.path, await Self.verdict(for: tree)) } }
            }
        }
    }

    nonisolated private static func verdict(for tree: GitWorktree) async -> WorktreeState {
        do {
            return try await GitWorktrees.checkAsync(tree).map(WorktreeState.blocked) ?? .removable
        } catch is CancellationError {
            return .checking
        } catch {
            return .blocked("Couldn't verify this worktree: \(error.localizedDescription)")
        }
    }

    private func remember(_ path: String, addedByUser: Bool) {
        if addedByUser { added.insert(path) }
        if let index = repositories.firstIndex(of: path) { repositories.remove(at: index) }
        repositories.insert(path, at: 0)
        save()
    }

    private func save() {
        let defaults = UserDefaults.standard
        defaults.set(repositories, forKey: Self.repositoriesKey)
        defaults.set(Array(added).sorted(), forKey: Self.addedKey)
        defaults.set(repository, forKey: Self.selectedKey)
    }

    /// Finds repositories in the disk index and drops ones that are gone. A
    /// call during a search joins it. Never holds up a worktree load.
    func discover() async {
        if let discoverTask {
            await discoverTask.value
            return
        }
        let task = Task { await findRepositories() }
        discoverTask = task
        await task.value
        discoverTask = nil
    }

    private func findRepositories() async {
        discovering = true
        defer {
            discovering = false
            discovered = true
        }
        let known = repositories
        let added = added
        let found = await Task.detached(priority: .utility) { () -> Result<[String], any Error> in
            Result {
                let indexed = try GitWorktrees.indexedRepositories()
                let kept = known.filter { GitWorktrees.exists($0) && (GitWorktrees.isCandidate($0) || added.contains($0)) }
                return GitWorktrees.byActivity(kept + indexed)
            }
        }.value
        switch found {
        case .success(let list):
            // The open repository stays listed even if it's outside the index.
            repositories = list.contains(repository) || repository.isEmpty ? list : [repository] + list
            save()
        case .failure(let error):
            gitFailure = "Couldn't read the disk index: \(error.localizedDescription)"
        }
        if repository.isEmpty, let first = repositories.first { await loadWorktrees(first) }
    }

    /// Removals run one at a time, each re-checked by Git just before.
    func removeWorktree(_ tree: GitWorktree) {
        guard removeTasks[tree.path] == nil else { return }
        let path = repository
        states[tree.path] = .removing
        let previous = removeTail
        let task = Task {
            await previous?.value
            await performRemoval(tree, repository: path)
        }
        removeTail = task
        removeTasks[tree.path] = task
    }

    private func performRemoval(_ tree: GitWorktree, repository path: String) async {
        defer {
            removeTasks[tree.path] = nil
            if removeTasks.isEmpty { removing = nil }
        }
        guard !Task.isCancelled else {
            if states[tree.path] == .removing { states[tree.path] = .checking }
            return
        }
        removing = tree.label
        gitMessage = nil
        gitFailure = nil
        do {
            try await GitWorktrees.removeAsync(tree, repository: path)
            gitMessage = "Worktree removed. Its branch and commits were kept."
        } catch is CancellationError {
            gitMessage = "Stopped. Refresh to see the worktree's current state."
        } catch {
            gitFailure = error.localizedDescription
        }
        removing = nil
        if repository == path { await loadWorktrees(path) }
    }

    func cancelGit() {
        worktreeTask?.cancel()
        for task in removeTasks.values { task.cancel() }
    }

    /// Feedback from a view-level action (Clean Build Files).
    func reportGit(message: String? = nil, failure: String? = nil) {
        gitMessage = message
        gitFailure = failure
    }
}
