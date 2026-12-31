import BallastCore
import Darwin
import Foundation
import os

struct HealthFinding: Identifiable, Sendable {
    enum State: String, Sendable { case passed = "Passed", attention = "Needs attention", unavailable = "Unavailable", information = "Information" }
    let id: String
    let title: String
    let state: State
    let detail: String
    let source: String
}

/// Read-only diagnostics use bounded subprocesses. No shell, sudo, repair, or self-test.
enum HealthCommand {
    static let outputLimit = 16_000_000

    static func run(_ path: String, _ arguments: [String], timeout: TimeInterval = 15, cancel: CancelFlag? = nil) throws -> Data {
        let result: CommandResult
        do {
            result = try CommandRunner.runSync(path, arguments, timeout: .milliseconds(Int(timeout * 1000)),
                                               environment: CommandEnvironment.diagnostics, quality: .utility,
                                               outputLimit: outputLimit + 1, cancel: cancel)
        } catch let error as CommandError {
            switch error.reason {
            case .timedOut: throw ToolFailure(message: "The check timed out. Try again later.")
            case .cancelled: throw ToolFailure(message: "The check was cancelled.")
            case .launch: throw ToolFailure(message: "The system tool for this check isn't available on this Mac.")
            }
        }
        guard result.succeeded else {
            let detail = result.tail()
            throw ToolFailure(message: "The system tool could not complete this check (exit \(result.status))" + (detail.isEmpty ? "." : ": \(detail)"))
        }
        guard !result.truncated, result.stdout.count <= outputLimit else {
            throw ToolFailure(message: "The diagnostic output exceeded the size limit.")
        }
        return result.stdout
    }
}

/// Findings from one check, with where they go in the report.
struct HealthUpdate: Sendable {
    let storage: Bool
    let order: Int
    let findings: [HealthFinding]
}

struct LocalHealthReport: Sendable {
    var storage: [HealthFinding] = []
    var security: [HealthFinding] = []
    let date = Date()
    private var orders: [String: Int] = [:]

    init() {}

    /// Checks finish in any order; the report always reads in the same one.
    mutating func insert(_ update: HealthUpdate) {
        for (index, finding) in update.findings.enumerated() {
            orders[finding.id] = update.order * 100 + index
        }
        let orders = orders
        func sorted(_ list: [HealthFinding]) -> [HealthFinding] {
            list.sorted { (orders[$0.id] ?? .max, $0.id) < (orders[$1.id] ?? .max, $1.id) }
        }
        let ids = Set(update.findings.map(\.id))
        if update.storage {
            storage = sorted(storage.filter { !ids.contains($0.id) } + update.findings)
        } else {
            security = sorted(security.filter { !ids.contains($0.id) } + update.findings)
        }
    }
}

/// One security setting read from a command-line tool.
struct SecurityCheck: Sendable {
    let path: String
    let arguments: [String]
    let title: String
    let enabled: String
    let disabled: String
    let advice: String

    static let all = [
        SecurityCheck(path: "/usr/bin/fdesetup", arguments: ["status"], title: "FileVault", enabled: "FileVault is On.",
                      disabled: "FileVault is Off.", advice: "Turn on disk encryption in Privacy & Security."),
        SecurityCheck(path: "/usr/bin/csrutil", arguments: ["status"], title: "System Integrity Protection",
                      enabled: "System Integrity Protection status: enabled.", disabled: "System Integrity Protection status: disabled.",
                      advice: "Review why SIP is disabled before changing it in Recovery."),
        SecurityCheck(path: "/usr/sbin/spctl", arguments: ["--status"], title: "Gatekeeper", enabled: "assessments enabled",
                      disabled: "assessments disabled", advice: "Review app security in Privacy & Security."),
        SecurityCheck(path: "/usr/libexec/ApplicationFirewall/socketfilterfw", arguments: ["--getglobalstate"], title: "Firewall",
                      enabled: "Firewall is enabled. (State = 1)", disabled: "Firewall is disabled. (State = 0)",
                      advice: "Review incoming connections in Network → Firewall."),
    ]
}

enum HealthChecks {
    static func plist(_ data: Data) throws -> [String: Any] {
        guard let result = try PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] else {
            throw ToolFailure(message: "macOS returned an unrecognized diagnostic format.")
        }
        return result
    }

    static func smart(_ disk: [String: Any], id: String) -> [HealthFinding] {
        let name = (disk["MediaName"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? id
        let status = disk["SMARTStatus"] as? String
        let state: HealthFinding.State = status == "Verified" ? .passed : status == "Failing" ? .attention : .unavailable
        var rows = [HealthFinding(id: id + "-smart", title: "\(name) · SMART", state: state,
            detail: state == .passed ? "The drive reports no SMART failure. This does not guarantee that it will not fail."
                : state == .attention ? "The drive reports a hardware failure. Back up your files and arrange a replacement."
                : "SMART status is not available through macOS for this drive or enclosure.", source: "diskutil info · \(id)")]
        // These optional keys are explicitly device-specific. Never assume absent values are zero.
        if let metrics = disk["SMARTDeviceSpecificKeysMayVaryNotGuaranteed"] as? [String: Any] {
            if let used = metrics["PERCENTAGE_USED"] as? Int, used >= 0 {
                rows.append(.init(id: id + "-wear", title: "SSD endurance used", state: used >= 100 ? .attention : .information,
                    detail: "\(used)% of the manufacturer's estimated write endurance has been used. This is not remaining lifespan.", source: "diskutil · PERCENTAGE_USED"))
            }
            if let spare = metrics["AVAILABLE_SPARE"] as? Int, (0...100).contains(spare) {
                let threshold = metrics["AVAILABLE_SPARE_THRESHOLD"] as? Int
                rows.append(.init(id: id + "-spare", title: "Available spare capacity", state: threshold.map { spare < $0 } == true ? .attention : .information,
                    detail: "\(spare)%" + (threshold.map { " · manufacturer threshold \($0)%" } ?? " · threshold unavailable"), source: "diskutil · AVAILABLE_SPARE"))
            }
            if let errors = (metrics["MEDIA_ERRORS_0"] as? NSNumber).flatMap({ $0.doubleValue >= 0 ? $0.uint64Value : nil }), let high = (metrics["MEDIA_ERRORS_1"] as? NSNumber).flatMap({ $0.doubleValue >= 0 ? $0.uint64Value : nil }) {
                rows.append(.init(id: id + "-errors", title: "Media errors", state: errors > 0 || high > 0 ? .attention : .information,
                    detail: high == 0 ? "\(errors) cumulative media errors reported by the drive." : "The drive reports a nonzero cumulative media error count.", source: "diskutil · MEDIA_ERRORS"))
            }
        }
        return rows
    }

    /// Compares the tool's first line with the exact enabled and disabled
    /// wording; extra lines (a custom SIP configuration's details) are ignored.
    static func securityResult(id: String, title: String, output: String, enabled: String, disabled: String, advice: String) -> HealthFinding {
        let value = firstLine(output)
        let state: HealthFinding.State = value == enabled ? .passed : value == disabled ? .attention : .unavailable
        return finding(id: id, title: title, state: state, value: value, advice: advice)
    }

    /// A security check's result, with the tools whose wording varies read
    /// by what they mean rather than by exact text.
    static func security(_ check: SecurityCheck, output: String) -> HealthFinding {
        let value = firstLine(output)
        if check.path.hasSuffix("/socketfilterfw"),
           let match = output.firstMatch(of: /State = (\d+)/), let state = Int(match.1) {
            // 2 is "block all incoming connections": on, and stricter than 1.
            switch state {
            case 1: return finding(id: check.path, title: check.title, state: .passed, value: "Firewall is on.", advice: check.advice)
            case 2: return finding(id: check.path, title: check.title, state: .passed,
                                   value: "Firewall is on and blocks all incoming connections.", advice: check.advice)
            case 0: return finding(id: check.path, title: check.title, state: .attention, value: "Firewall is off.", advice: check.advice)
            default: break
            }
        }
        if check.path.hasSuffix("/fdesetup"), let line = output.split(separator: "\n").first(where: { $0.localizedCaseInsensitiveContains("in progress") }) {
            return .init(id: check.path, title: check.title, state: .information,
                         detail: line.trimmingCharacters(in: .whitespaces) + " Check again when it finishes.", source: check.path)
        }
        return securityResult(id: check.path, title: check.title, output: value, enabled: check.enabled,
                              disabled: check.disabled, advice: check.advice)
    }

    private static func firstLine(_ output: String) -> String {
        output.split(whereSeparator: \.isNewline).first.map { $0.trimmingCharacters(in: .whitespaces) } ?? ""
    }

    private static func finding(id: String, title: String, state: HealthFinding.State, value: String, advice: String) -> HealthFinding {
        .init(id: id, title: title, state: state,
              detail: state == .passed ? value : state == .attention ? value + " " + advice : "macOS returned an unrecognized or transitional status. Check System Settings.",
              source: id)
    }

    /// Each check is independent; `yield` gets its findings as soon as it
    /// finishes. Commands block the calling thread, so these run on GCD
    /// threads, never on Swift's shared pool.
    static func jobs(cancel: CancelFlag) -> [@Sendable (_ yield: @Sendable (HealthUpdate) -> Void) -> Void] {
        var jobs: [@Sendable (_ yield: @Sendable (HealthUpdate) -> Void) -> Void] = []
        jobs.append { yield in
            do {
                let disks = try plist(HealthCommand.run("/usr/sbin/diskutil", ["list", "-plist", "physical"], cancel: cancel))
                guard let ids = disks["WholeDisks"] as? [String], !ids.isEmpty else { throw ToolFailure(message: "No physical drives were reported.") }
                let valid = ids.filter { $0.range(of: #"^disk[0-9]+$"#, options: .regularExpression) != nil }
                // One stuck external drive mustn't hold up the others.
                DispatchQueue.concurrentPerform(iterations: valid.count) { index in
                    let id = valid[index]
                    let rows: [HealthFinding]
                    do { rows = smart(try plist(HealthCommand.run("/usr/sbin/diskutil", ["info", "-plist", id], cancel: cancel)), id: id) }
                    catch { rows = [unavailable(id + "-smart", title: "\(id) · SMART", error: error)] }
                    if !cancel.isSet { yield(HealthUpdate(storage: true, order: 10 + index, findings: rows)) }
                }
            } catch {
                yield(HealthUpdate(storage: true, order: 0, findings: [unavailable("drives", title: "Physical drives", error: error)]))
            }
        }
        jobs.append { yield in
            yield(HealthUpdate(storage: true, order: 10_000, findings: [capacity()]))
        }
        for (index, check) in SecurityCheck.all.enumerated() {
            jobs.append { yield in
                let row: HealthFinding
                do { row = security(check, output: String(decoding: try HealthCommand.run(check.path, check.arguments, cancel: cancel), as: UTF8.self)) }
                catch { row = unavailable(check.path, title: check.title, error: error) }
                if !cancel.isSet { yield(HealthUpdate(storage: false, order: index, findings: [row])) }
            }
        }
        return jobs
    }

    /// All local checks, run side by side; returns when the last finishes.
    static func local() -> LocalHealthReport {
        let jobs = jobs(cancel: CancelFlag())
        let updates = OSAllocatedUnfairLock(initialState: [HealthUpdate]())
        DispatchQueue.concurrentPerform(iterations: jobs.count) { index in
            let job = jobs[index]
            job { update in updates.withLock { $0.append(update) } }
        }
        var report = LocalHealthReport()
        for update in updates.withLock({ $0 }) { report.insert(update) }
        return report
    }

    /// The same checks, delivered as each one finishes. Ending the stream
    /// (the consuming task is cancelled) stops the tools still running.
    static func updates() -> AsyncStream<HealthUpdate> {
        AsyncStream { continuation in
            let cancel = CancelFlag()
            let group = DispatchGroup()
            for job in jobs(cancel: cancel) {
                DispatchQueue.global(qos: .utility).async(group: group) {
                    job { update in continuation.yield(update) }
                }
            }
            group.notify(queue: .global(qos: .utility)) { continuation.finish() }
            continuation.onTermination = { _ in cancel.set() }
        }
    }

    private static func capacity() -> HealthFinding {
        guard let reading = DiskCapacity.current, reading.total > 0 else {
            return unavailable("capacity", title: "Startup disk space",
                               error: ToolFailure(message: "Available capacity could not be read."))
        }
        let free = reading.free
        let total = reading.total
        let threshold = Preferences.current.lowSpaceThreshold
        return .init(id: "capacity", title: "Startup disk space", state: free < threshold ? .attention : .passed,
                     detail: "\(free.bytes) available of \(total.bytes). Ballast warns below \(threshold.bytes); change that in Settings.", source: "macOS volume capacity")
    }

    private static func unavailable(_ id: String, title: String, error: Error) -> HealthFinding {
        .init(id: id, title: title, state: .unavailable, detail: error.localizedDescription, source: "Local macOS check")
    }
}

enum PackageEcosystem: String, CaseIterable, Identifiable, Hashable, Sendable {
    case homebrew = "Homebrew"
    case npm = "npm"
    case pypi = "PyPI"
    case cargo = "crates.io"
    case go = "Go"
    case rubygems = "RubyGems"

    var id: Self { self }

    /// Ecosystem string expected by `api.osv.dev/v1/querybatch`.
    var osvName: String { rawValue }

    var label: String {
        switch self {
        case .homebrew: "Homebrew"
        case .npm: "npm"
        case .pypi: "PyPI"
        case .cargo: "Cargo"
        case .go: "Go"
        case .rubygems: "RubyGems"
        }
    }

    var upgradeHint: String {
        switch self {
        case .homebrew: "brew upgrade"
        case .npm: "npm update / bun update"
        case .pypi: "pip install -U / uv sync --upgrade"
        case .cargo: "cargo update"
        case .go: "go get -u"
        case .rubygems: "bundle update / gem update"
        }
    }
}

struct VulnerabilityPackage: Hashable, Sendable {
    let name: String
    let version: String
    let ecosystem: PackageEcosystem
    /// Local origin (e.g. "Global npm", "Ballast/website"); never sent to OSV.
    let source: String?

    init(name: String, version: String, ecosystem: PackageEcosystem = .homebrew, source: String? = nil) {
        self.name = name
        self.version = version
        self.ecosystem = ecosystem
        self.source = source
    }

    /// Deduplicate by (ecosystem, name, version) so OSV queries stay compact.
    func hash(into hasher: inout Hasher) {
        hasher.combine(ecosystem)
        hasher.combine(name)
        hasher.combine(version)
    }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.ecosystem == rhs.ecosystem && lhs.name == rhs.name && lhs.version == rhs.version
    }
}

struct VulnerabilityInventory: Sendable {
    let packages: [VulnerabilityPackage]
    let excluded: Int

    var countsByEcosystem: [(ecosystem: PackageEcosystem, count: Int)] {
        let grouped = Dictionary(grouping: packages, by: \.ecosystem)
        return PackageEcosystem.allCases.compactMap { eco in
            guard let count = grouped[eco]?.count, count > 0 else { return nil }
            return (eco, count)
        }
    }

    static func package(name: String, version: String, receipt: Data) throws -> VulnerabilityPackage? {
        struct Receipt: Decodable {
            struct Source: Decodable { let tap: String?; let spec: String? }
            let source: Source
        }
        let source = try JSONDecoder().decode(Receipt.self, from: receipt).source
        guard source.tap == "homebrew/core", source.spec == "stable",
              !name.isEmpty, !version.isEmpty, !version.hasPrefix("HEAD") else { return nil }
        return .init(name: name, version: version, ecosystem: .homebrew, source: "Homebrew")
    }

    /// Strictly offline inventory reader covering Homebrew Cellar + global and
    /// local project lockfiles across npm/bun/pnpm, PyPI, Cargo, Go, and RubyGems.
    /// When `prefixes` is explicitly passed without `includeOtherEcosystems`, keeps
    /// Homebrew-only behavior for deterministic unit tests.
    static func read(
        prefixes: [String] = ["/opt/homebrew", "/usr/local"],
        extraFolders: [String] = [],
        includeOtherEcosystems: Bool = false
    ) throws -> Self {
        let fm = FileManager.default
        var packages = Set<VulnerabilityPackage>()
        var excluded = 0
        var foundAny = false

        func children(_ url: URL) throws -> [URL] {
            try fm.contentsOfDirectory(at: url, includingPropertiesForKeys: [.isDirectoryKey, .isSymbolicLinkKey], options: [.skipsHiddenFiles])
                .filter { child in
                    let values = try child.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
                    return values.isDirectory == true && values.isSymbolicLink != true
                }
        }

        // 1. Homebrew core formulae
        for prefix in prefixes {
            let cellar = URL(fileURLWithPath: prefix).appendingPathComponent("Cellar")
            guard fm.fileExists(atPath: cellar.path) else { continue }
            foundAny = true
            for formula in try children(cellar) {
                for version in try children(formula) {
                    let receipt = version.appendingPathComponent("INSTALL_RECEIPT.json")
                    guard let size = try? receipt.resourceValues(forKeys: [.fileSizeKey, .isSymbolicLinkKey]),
                          size.isSymbolicLink != true, (size.fileSize ?? Int.max) < 1_000_000,
                          let data = try? Data(contentsOf: receipt),
                          let package = try? package(name: formula.lastPathComponent, version: version.lastPathComponent, receipt: data) else {
                        excluded += 1
                        continue
                    }
                    packages.insert(package)
                }
            }
            let casks = URL(fileURLWithPath: prefix).appendingPathComponent("Caskroom")
            if fm.fileExists(atPath: casks.path) { excluded += try children(casks).count }
        }

        if includeOtherEcosystems {
            let home = NSHomeDirectory()
            let beforeCount = packages.count

            // 2. Global npm / bun / pnpm / nvm packages
            readGlobalNPM(home: home, into: &packages)

            // 3. Global PyPI packages (Homebrew Python, pipx, uv tools, ~/.local)
            readGlobalPyPI(home: home, prefixes: prefixes, into: &packages)

            // 4. Global Cargo binaries (~/.cargo/.crates2.json)
            readGlobalCargo(home: home, into: &packages)

            // 5. Global RubyGems (~/.gem, Homebrew ruby)
            readGlobalRubyGems(home: home, prefixes: prefixes, into: &packages)

            // 6. Local project lockfiles in common dev folders + user-chosen folders
            let devRoots = [
                home + "/projects",
                home + "/Projects",
                home + "/Developer",
                home + "/Code",
                home + "/src",
                home + "/workspace",
                home + "/repos",
            ] + extraFolders
            readProjectLockfiles(roots: devRoots, into: &packages)

            if packages.count > beforeCount { foundAny = true }
        }

        guard foundAny else {
            throw ToolFailure(message: includeOtherEcosystems
                ? "No supported packages were found in Homebrew, npm, PyPI, Cargo, Go, or RubyGems."
                : "No Homebrew Cellar was found in /opt/homebrew or /usr/local. Custom prefixes and app bundles are not covered.")
        }
        return Self(
            packages: packages.sorted { ($0.ecosystem.rawValue, $0.name, $0.version) < ($1.ecosystem.rawValue, $1.name, $1.version) },
            excluded: excluded
        )
    }

    // MARK: Multi-Ecosystem Offline Parsers

    private static func readGlobalNPM(home: String, into packages: inout Set<VulnerabilityPackage>) {
        let fm = FileManager.default
        var roots: [(path: String, label: String)] = [
            ("/opt/homebrew/lib/node_modules", "Global npm"),
            ("/usr/local/lib/node_modules", "Global npm"),
            (home + "/.npm-global/lib/node_modules", "Global npm"),
            (home + "/.bun/install/global/node_modules", "Global bun"),
        ]
        // nvm installed node versions
        let nvmVersions = home + "/.nvm/versions/node"
        if let entries = try? fm.contentsOfDirectory(atPath: nvmVersions) {
            for entry in entries.prefix(8) {
                roots.append((nvmVersions + "/" + entry + "/lib/node_modules", "Global nvm (\(entry))"))
            }
        }
        for (dir, label) in roots {
            readNodeModulesDirectory(dir, source: label, into: &packages)
        }
    }

    static func readNodeModulesDirectory(_ dir: String, source: String, into packages: inout Set<VulnerabilityPackage>) {
        let fm = FileManager.default
        guard let entries = try? fm.contentsOfDirectory(atPath: dir) else { return }
        struct PkgJSON: Decodable { let name: String?; let version: String? }
        func readPackageJSON(_ folder: String) {
            let file = folder + "/package.json"
            guard let data = try? Data(contentsOf: URL(fileURLWithPath: file)),
                  data.count < 256_000,
                  let decoded = try? JSONDecoder().decode(PkgJSON.self, from: data),
                  let name = decoded.name, !name.isEmpty,
                  let version = decoded.version, !version.isEmpty else { return }
            packages.insert(VulnerabilityPackage(name: name, version: version, ecosystem: .npm, source: source))
        }
        for entry in entries where !entry.hasPrefix(".") {
            let full = dir + "/" + entry
            if entry.hasPrefix("@") {
                if let scoped = try? fm.contentsOfDirectory(atPath: full) {
                    for child in scoped where !child.hasPrefix(".") {
                        readPackageJSON(full + "/" + child)
                    }
                }
            } else {
                readPackageJSON(full)
            }
        }
    }

    private static func readGlobalPyPI(home: String, prefixes: [String], into packages: inout Set<VulnerabilityPackage>) {
        let fm = FileManager.default
        var siteDirs: [(path: String, label: String)] = []

        for prefix in prefixes {
            let libDir = prefix + "/lib"
            if let pythons = try? fm.contentsOfDirectory(atPath: libDir) {
                for py in pythons where py.hasPrefix("python") {
                    siteDirs.append((libDir + "/" + py + "/site-packages", "Python (\(py))"))
                }
            }
        }
        let localLib = home + "/.local/lib"
        if let pythons = try? fm.contentsOfDirectory(atPath: localLib) {
            for py in pythons where py.hasPrefix("python") {
                siteDirs.append((localLib + "/" + py + "/site-packages", "User Python (\(py))"))
            }
        }
        // pipx & uv tools
        for (toolRoot, prefixLabel) in [
            (home + "/.local/pipx/venvs", "pipx"),
            (home + "/.local/share/uv/tools", "uv tool"),
        ] {
            if let tools = try? fm.contentsOfDirectory(atPath: toolRoot) {
                for tool in tools.prefix(40) where !tool.hasPrefix(".") {
                    let libDir = toolRoot + "/" + tool + "/lib"
                    if let pythons = try? fm.contentsOfDirectory(atPath: libDir) {
                        for py in pythons where py.hasPrefix("python") {
                            siteDirs.append((libDir + "/" + py + "/site-packages", "\(prefixLabel): \(tool)"))
                        }
                    }
                }
            }
        }

        for (dir, label) in siteDirs {
            readDistInfoDirectory(dir, source: label, into: &packages)
        }
    }

    static func readDistInfoDirectory(_ dir: String, source: String, into packages: inout Set<VulnerabilityPackage>) {
        let fm = FileManager.default
        guard let entries = try? fm.contentsOfDirectory(atPath: dir) else { return }
        for entry in entries where entry.hasSuffix(".dist-info") {
            let metaPath = dir + "/" + entry + "/METADATA"
            guard let text = try? String(contentsOfFile: metaPath, encoding: .utf8) else { continue }
            var name: String?
            var version: String?
            for line in text.split(separator: "\n", maxSplits: 40) {
                if line.isEmpty { break }
                if name == nil, line.hasPrefix("Name: ") {
                    name = line.dropFirst(6).trimmingCharacters(in: .whitespacesAndNewlines)
                } else if version == nil, line.hasPrefix("Version: ") {
                    version = line.dropFirst(9).trimmingCharacters(in: .whitespacesAndNewlines)
                }
                if name != nil && version != nil { break }
            }
            if let name, !name.isEmpty, let version, !version.isEmpty {
                packages.insert(VulnerabilityPackage(name: name, version: version, ecosystem: .pypi, source: source))
            }
        }
    }

    private static func readGlobalCargo(home: String, into packages: inout Set<VulnerabilityPackage>) {
        let cratesJSON = home + "/.cargo/.crates2.json"
        guard let data = try? Data(contentsOf: URL(fileURLWithPath: cratesJSON)),
              data.count < 2_000_000,
              let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let installs = root["installs"] as? [String: Any] else { return }
        for key in installs.keys {
            // Key format: "ripgrep 14.1.1 (registry+https://github.com/rust-lang/crates.io-index)"
            let parts = key.split(separator: " ")
            if parts.count >= 2 {
                let name = String(parts[0])
                let version = String(parts[1])
                if !name.isEmpty && !version.isEmpty {
                    packages.insert(VulnerabilityPackage(name: name, version: version, ecosystem: .cargo, source: "Global cargo"))
                }
            }
        }
    }

    private static func readGlobalRubyGems(home: String, prefixes: [String], into packages: inout Set<VulnerabilityPackage>) {
        let fm = FileManager.default
        var specDirs: [String] = []
        for root in [home + "/.gem/ruby"] + prefixes.map({ $0 + "/lib/ruby/gems" }) {
            if let versions = try? fm.contentsOfDirectory(atPath: root) {
                for ver in versions where !ver.hasPrefix(".") {
                    specDirs.append(root + "/" + ver + "/specifications")
                }
            }
        }
        for dir in specDirs {
            guard let files = try? fm.contentsOfDirectory(atPath: dir) else { continue }
            for file in files where file.hasSuffix(".gemspec") {
                let stem = String(file.dropLast(".gemspec".count))
                if let split = stem.lastIndex(of: "-") {
                    let name = String(stem[..<split])
                    let version = String(stem[stem.index(after: split)...])
                    if !name.isEmpty, let first = version.first, first.isNumber {
                        packages.insert(VulnerabilityPackage(name: name, version: version, ecosystem: .rubygems, source: "Global RubyGems"))
                    }
                }
            }
        }
    }

    private static func readProjectLockfiles(roots: [String], into packages: inout Set<VulnerabilityPackage>) {
        let fm = FileManager.default
        let skipDirs: Set<String> = [
            "node_modules", ".git", ".build", "DerivedData", "target", "dist", "build",
            ".next", ".venv", "venv", "__pycache__", "Pods", ".worktrees", ".cargo",
        ]
        var seenRoots = Set<String>()
        var lockfilesChecked = 0
        let maxLockfiles = 80

        func walk(_ dir: String, depth: Int) {
            guard depth <= 3, lockfilesChecked < maxLockfiles else { return }
            guard let entries = try? fm.contentsOfDirectory(atPath: dir) else { return }
            let projectName = (dir as NSString).lastPathComponent

            for name in entries {
                if name == "package-lock.json" {
                    lockfilesChecked += 1
                    parsePackageLock(dir + "/" + name, project: projectName, into: &packages)
                } else if name == "requirements.txt" {
                    lockfilesChecked += 1
                    parseRequirementsTxt(dir + "/" + name, project: projectName, into: &packages)
                } else if name == "Cargo.lock" {
                    lockfilesChecked += 1
                    parseCargoLock(dir + "/" + name, project: projectName, into: &packages)
                } else if name == "go.mod" {
                    lockfilesChecked += 1
                    parseGoMod(dir + "/" + name, project: projectName, into: &packages)
                } else if name == "Gemfile.lock" {
                    lockfilesChecked += 1
                    parseGemfileLock(dir + "/" + name, project: projectName, into: &packages)
                }
            }

            guard depth < 3 else { return }
            for name in entries where !name.hasPrefix(".") && !skipDirs.contains(name) {
                let child = dir + "/" + name
                var isDir: ObjCBool = false
                if fm.fileExists(atPath: child, isDirectory: &isDir), isDir.boolValue {
                    walk(child, depth: depth + 1)
                }
            }
        }

        for rawRoot in roots {
            let normalized = Preferences.normalized(rawRoot)
            guard seenRoots.insert(normalized).inserted else { continue }
            var isDir: ObjCBool = false
            guard fm.fileExists(atPath: normalized, isDirectory: &isDir), isDir.boolValue else { continue }
            walk(normalized, depth: 0)
        }
    }

    static func parsePackageLock(_ path: String, project: String, into packages: inout Set<VulnerabilityPackage>) {
        guard let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
              data.count < 8_000_000,
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
        // Lockfile v2/v3: "packages": { "node_modules/lodash": { "version": "4.17.20" } }
        if let pkgs = obj["packages"] as? [String: [String: Any]] {
            for (key, meta) in pkgs where key.contains("node_modules/") {
                guard let version = meta["version"] as? String, !version.isEmpty else { continue }
                let name = String(key.components(separatedBy: "node_modules/").last ?? "")
                if !name.isEmpty {
                    packages.insert(VulnerabilityPackage(name: name, version: version, ecosystem: .npm, source: project))
                }
            }
        } else if let deps = obj["dependencies"] as? [String: [String: Any]] {
            for (name, meta) in deps {
                if let version = meta["version"] as? String, !name.isEmpty, !version.isEmpty {
                    packages.insert(VulnerabilityPackage(name: name, version: version, ecosystem: .npm, source: project))
                }
            }
        }
    }

    static func parseRequirementsTxt(_ path: String, project: String, into packages: inout Set<VulnerabilityPackage>) {
        guard let text = try? String(contentsOfFile: path, encoding: .utf8), text.utf8.count < 1_000_000 else { return }
        for rawLine in text.split(separator: "\n") {
            let line = rawLine.split(separator: "#").first?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            guard !line.isEmpty, !line.hasPrefix("-"), let eq = line.range(of: "==") else { continue }
            let rawName = String(line[..<eq.lowerBound]).trimmingCharacters(in: .whitespaces)
            let name = rawName.split(separator: "[").first.map(String.init) ?? rawName
            let rest = String(line[eq.upperBound...]).trimmingCharacters(in: .whitespaces)
            let version = rest.split(whereSeparator: { $0 == ";" || $0 == " " || $0 == "\\" }).first.map(String.init) ?? ""
            if !name.isEmpty, !version.isEmpty {
                packages.insert(VulnerabilityPackage(name: name, version: version, ecosystem: .pypi, source: project))
            }
        }
    }

    static func parseCargoLock(_ path: String, project: String, into packages: inout Set<VulnerabilityPackage>) {
        guard let text = try? String(contentsOfFile: path, encoding: .utf8), text.utf8.count < 4_000_000 else { return }
        var currentName: String?
        var currentVersion: String?
        var hasRegistrySource = false
        func flush() {
            if let n = currentName, let v = currentVersion, hasRegistrySource {
                packages.insert(VulnerabilityPackage(name: n, version: v, ecosystem: .cargo, source: project))
            }
            currentName = nil
            currentVersion = nil
            hasRegistrySource = false
        }
        for raw in text.split(separator: "\n") {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line == "[[package]]" {
                flush()
            } else if line.hasPrefix("name = \"") {
                currentName = line.dropFirst(8).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
            } else if line.hasPrefix("version = \"") {
                currentVersion = line.dropFirst(11).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
            } else if line.hasPrefix("source = \"registry+") {
                hasRegistrySource = true
            }
        }
        flush()
    }

    static func parseGoMod(_ path: String, project: String, into packages: inout Set<VulnerabilityPackage>) {
        guard let text = try? String(contentsOfFile: path, encoding: .utf8), text.utf8.count < 1_000_000 else { return }
        var inRequire = false
        for raw in text.split(separator: "\n") {
            let line = raw.split(separator: "//").first?.trimmingCharacters(in: .whitespaces) ?? ""
            guard !line.isEmpty else { continue }
            if line == "require (" { inRequire = true; continue }
            if line == ")" { inRequire = false; continue }
            let candidate: String?
            if line.hasPrefix("require ") {
                candidate = String(line.dropFirst(8)).trimmingCharacters(in: .whitespaces)
            } else if inRequire {
                candidate = line
            } else {
                candidate = nil
            }
            if let candidate {
                let parts = candidate.split(whereSeparator: \.isWhitespace)
                if parts.count >= 2 {
                    let mod = String(parts[0])
                    let rawVer = String(parts[1])
                    let ver = rawVer.hasPrefix("v") ? String(rawVer.dropFirst()) : rawVer
                    if !mod.isEmpty && !ver.isEmpty {
                        packages.insert(VulnerabilityPackage(name: mod, version: ver, ecosystem: .go, source: project))
                    }
                }
            }
        }
    }

    static func parseGemfileLock(_ path: String, project: String, into packages: inout Set<VulnerabilityPackage>) {
        guard let text = try? String(contentsOfFile: path, encoding: .utf8), text.utf8.count < 2_000_000 else { return }
        var inSpecs = false
        for raw in text.split(separator: "\n", omittingEmptySubsequences: false) {
            let line = String(raw)
            if line == "  specs:" { inSpecs = true; continue }
            if !line.hasPrefix("    ") {
                if !line.trimmingCharacters(in: .whitespaces).isEmpty { inSpecs = false }
                continue
            }
            guard inSpecs, line.hasPrefix("    "), !line.hasPrefix("      ") else { continue }
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard let lp = trimmed.firstIndex(of: "("), let rp = trimmed.lastIndex(of: ")"), lp < rp else { continue }
            let name = String(trimmed[..<lp]).trimmingCharacters(in: .whitespaces)
            let version = String(trimmed[trimmed.index(after: lp)..<rp]).split(separator: "-").first.map(String.init) ?? ""
            if !name.isEmpty && !version.isEmpty {
                packages.insert(VulnerabilityPackage(name: name, version: version, ecosystem: .rubygems, source: project))
            }
        }
    }
}

struct VulnerabilityMatch: Identifiable, Sendable {
    let package: VulnerabilityPackage
    let advisory: String
    var id: String { package.ecosystem.rawValue + ":" + package.name + "@" + package.version + ":" + advisory }
    var url: URL { URL(string: "https://osv.dev/vulnerability/")!.appendingPathComponent(advisory) }
}

struct VulnerabilityReport: Sendable {
    let checked: Int
    let excluded: Int
    let matches: [VulnerabilityMatch]
    let date = Date()
}

enum VulnerabilityCheck {
    struct Batch: Decodable {
        struct Result: Decodable {
            struct Advisory: Decodable { let id: String }
            let vulns: [Advisory]?
            let next_page_token: String?
        }
        let results: [Result]
    }

    static func scan(_ inventory: VulnerabilityInventory,
                     send: @Sendable (Data) async throws -> Data = request) async throws -> VulnerabilityReport {
        var matches: [String: VulnerabilityMatch] = [:]
        for start in stride(from: 0, to: inventory.packages.count, by: 100) {
            var pending = Array(inventory.packages[start..<min(start + 100, inventory.packages.count)]).map { ($0, "") }
            var pages = 0
            while !pending.isEmpty {
                try Task.checkCancellation()
                pages += 1
                guard pages <= 20 else { throw ToolFailure(message: "OSV returned too many pages. The check is incomplete; try again later.") }
                let queries = pending.map { package, token -> [String: Any] in
                    var query: [String: Any] = [
                        "package": ["name": package.name, "ecosystem": package.ecosystem.osvName],
                        "version": package.version,
                    ]
                    if !token.isEmpty { query["page_token"] = token }
                    return query
                }
                let data = try JSONSerialization.data(withJSONObject: ["queries": queries])
                let response = try JSONDecoder().decode(Batch.self, from: await send(data))
                try Task.checkCancellation()
                guard response.results.count == pending.count else { throw ToolFailure(message: "OSV returned an incomplete response. No clean result can be reported.") }
                var next: [(VulnerabilityPackage, String)] = []
                for (entry, result) in zip(pending, response.results) {
                    for advisory in result.vulns ?? [] {
                        guard !advisory.id.isEmpty else { throw ToolFailure(message: "OSV returned an invalid advisory.") }
                        let match = VulnerabilityMatch(package: entry.0, advisory: advisory.id)
                        matches[match.id] = match
                    }
                    if let token = result.next_page_token, !token.isEmpty { next.append((entry.0, token)) }
                }
                pending = next
            }
        }
        return .init(checked: inventory.packages.count, excluded: inventory.excluded, matches: matches.values.sorted { $0.id < $1.id })
    }

    static func request(_ body: Data) async throws -> Data {
        var request = URLRequest(url: URL(string: "https://api.osv.dev/v1/querybatch")!)
        request.httpMethod = "POST"
        request.httpBody = body
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.timeoutInterval = 30
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieAcceptPolicy = .never
        configuration.httpShouldSetCookies = false
        let session = URLSession(configuration: configuration)
        defer { session.invalidateAndCancel() }
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse, http.statusCode == 200 else {
            throw ToolFailure(message: "OSV could not complete the request. The vulnerability check is incomplete.")
        }
        guard data.count <= 16_000_000 else { throw ToolFailure(message: "OSV response exceeded the size limit.") }
        return data
    }
}
