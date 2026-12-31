import Foundation
import SwiftUI

enum Category: String, CaseIterable, Identifiable, Sendable {
    case caches = "Caches"
    case artifacts = "Project Build Artifacts"
    case stale = "Untouched"
    case developer = "Developer Tools"
    case appData = "App Data"
    case personal = "Personal Files"

    var id: String { rawValue }

    /// Section title; the stale threshold is a setting.
    func title(staleMonths: Int) -> String {
        guard self == .stale else { return rawValue }
        return staleMonths % 12 == 0
            ? "Untouched for \(staleMonths / 12)+ Year\(staleMonths == 12 ? "" : "s")"
            : "Untouched for \(staleMonths)+ Months"
    }

    var symbol: String {
        switch self {
        case .caches: "archivebox"
        case .developer: "hammer"
        case .appData: "app.badge"
        case .artifacts: "shippingbox"
        case .stale: "clock.badge.exclamationmark"
        case .personal: "person.crop.circle"
        }
    }

    /// Safe to delete without losing anything: it all comes back on its own.
    var isReclaimable: Bool { self == .caches || self == .artifacts }

    var advice: String {
        switch self {
        case .caches: "Rebuilt automatically when needed."
        case .artifacts: "Rebuilt by the next install or build."
        case .stale: "Big folders where nothing has changed in that time."
        case .developer: "Reinstallable, but check you don't need it."
        case .appData: "Clear from inside each app."
        case .personal: "Review by hand."
        }
    }
}

/// How Ballast frees a location's space.
enum CleanAction: Hashable, Sendable {
    /// Remove the file or folder itself.
    case remove
    /// Remove everything inside, keep the folder (~/Library/Caches).
    case contents
    /// Permanently delete what's in ~/.Trash.
    case emptyTrash
    /// Let the owning tool clean up after itself (npm, go, brew…).
    case command(String)
    /// Compact a SQLite database in place (`VACUUM`) without deleting data.
    /// Unknown/discovered databases set `requiresReview: true` so they need a tick.
    case vacuum(owners: [String], requiresReview: Bool = false)
    /// Move an app and its data (see `AppData`) to the Trash.
    case uninstall(bundleID: String, data: [String])

    var symbol: String {
        switch self {
        case .remove: "trash"
        case .contents: "tray.full"
        case .emptyTrash: "trash.slash"
        case .command: "terminal"
        case .vacuum: "arrow.down.right.and.arrow.up.left"
        case .uninstall: "xmark.app"
        }
    }

    /// Commands, compaction and Empty Trash can't go through the Trash.
    var isAlwaysPermanent: Bool {
        switch self {
        case .remove, .contents, .uninstall: false
        case .emptyTrash, .command, .vacuum: true
        }
    }

    /// Uninstalls go to the Trash even when Delete Now is chosen: an app's
    /// data is worth a way back.
    var isAlwaysTrashed: Bool {
        if case .uninstall = self { return true }
        return false
    }

    func summary(for path: String) -> String {
        switch self {
        case .remove: "Remove"
        case .contents: "Remove everything inside"
        case .emptyTrash: "Empty the Trash"
        case .command(let command): command
        case .vacuum: "Compact database in place (VACUUM)"
        case .uninstall(_, let data): data.isEmpty ? "Move the app to the Trash" : "Move the app and its data to the Trash"
        }
    }

    /// Equivalent shell command, for copying.
    func shell(for path: String) -> String {
        let q = Catalog.shellQuote(path)
        switch self {
        case .remove: return "rm -rf \(q)"
        case .contents: return "rm -rf \(q)/*"
        case .emptyTrash: return "rm -rf ~/.Trash/*"
        case .command(let command): return command
        case .vacuum: return "sqlite3 \(q) 'VACUUM;'"
        case .uninstall(_, let data): return "mv \(([path] + data).map(Catalog.shellQuote).joined(separator: " ")) ~/.Trash/"
        }
    }
}

struct Target: Identifiable, Sendable {
    let name: String
    /// Display path, e.g. "/Users/me/.npm".
    let path: String
    let category: Category
    /// How to free it from inside Ballast; nil means review by hand.
    let action: CleanAction?
    /// False for single-file targets (database compaction, runaway logs, old binaries).
    var isDirectory: Bool = true
    /// Optional terminal command for review-only / root / macOS-managed items.
    var terminalCommand: String? = nil

    var hint: String? { terminalCommand ?? action?.shell(for: path) }

    /// The path: the same location is the same row across reloads, so lists
    /// keep their selection and scroll position.
    var id: String { path }
}

struct ScanResult: Identifiable, Sendable {
    let target: Target
    let bytes: Int64
    /// Unix seconds of the newest modification inside; 0 when unknown.
    var newest: Int64 = 0
    /// For build folders: what kind, and when its project last changed.
    var kind: ArtifactKind?
    var projectNewest: Int64 = 0
    /// What cleaning it gives back, when that isn't simply worked out from
    /// `bytes` (a tool's own preview, a measured share); see `reclaim`.
    var measured: Reclaim?
    /// Folders inside that `bytes` leaves out: they have rows of their own.
    var excluding: [String] = []
    var id: String { target.id }

    var reclaim: Reclaim {
        measured ?? target.action.map { Reclaim.of(target.path, bytes: bytes, action: $0, store: UnsharedStore.none) }
            ?? Reclaim(atLeast: nil, upTo: bytes)
    }

    /// May be picked together with others in one press. Never the Trash:
    /// emptying it can't be undone, so it always takes its own decision.
    var isBulkSelectable: Bool { target.category.isReclaimable && target.action != .emptyTrash }

    /// Takes the latest measurement. A tool's own figure stays.
    mutating func takeMeasurement(from store: UnsharedStore = .shared) {
        guard let action = target.action, case .all = action.reach else { return }
        measured = Reclaim.of(target.path, bytes: bytes, action: action, store: store)
    }
}

enum Catalog {
    static let home = NSHomeDirectory()

    /// POSIX single-quote escaping safe for paths with spaces or apostrophes.
    static func shellQuote(_ path: String) -> String {
        "'" + path.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }

    /// Known space hogs, looked up in the index on every reload. An entry
    /// may sit inside a folder another entry empties (pip's cache inside
    /// ~/Library/Caches): the outer one's size leaves it out and emptying
    /// the outer one keeps it, so nothing is counted or cleaned twice.
    static let targets: [Target] = [
        Target(name: "User caches", path: "\(home)/Library/Caches", category: .caches, action: .contents),
        Target(name: "Chrome cache (safe)", path: "\(home)/Library/Caches/Google/Chrome", category: .caches, action: .remove),
        Target(name: "Chrome updater cache", path: "\(home)/Library/Application Support/Google/GoogleUpdater/crx_cache", category: .caches, action: .remove),
        Target(name: "Go build cache", path: "\(home)/Library/Caches/go-build", category: .caches, action: .command("go clean -cache")),
        Target(name: "T3 Code updater cache", path: "\(home)/Library/Caches/t3code-updater", category: .caches, action: .remove),
        Target(name: "npm cache", path: "\(home)/.npm", category: .caches, action: .command("npm cache clean --force")),
        Target(name: "Bun install cache", path: "\(home)/.bun/install/cache", category: .caches, action: .command("bun pm cache rm")),
        Target(name: "pnpm store", path: "\(home)/Library/pnpm/store", category: .caches, action: .command("pnpm store prune")),
        Target(name: "Yarn cache", path: "\(home)/Library/Caches/Yarn", category: .caches, action: .remove),
        Target(name: "Yarn cache (Berry)", path: "\(home)/.yarn/berry/cache", category: .caches, action: .remove),
        Target(name: "pip cache", path: "\(home)/Library/Caches/pip", category: .caches, action: .command("pip3 cache purge")),
        Target(name: "Composer cache", path: "\(home)/Library/Caches/composer", category: .caches, action: .command("composer clear-cache")),
        Target(name: "Composer cache", path: "\(home)/.composer/cache", category: .caches, action: .command("composer clear-cache")),
        Target(name: "CocoaPods cache", path: "\(home)/Library/Caches/CocoaPods", category: .caches, action: .command("pod cache clean --all")),
        Target(name: "Swift package cache", path: "\(home)/Library/Caches/org.swift.swiftpm", category: .caches, action: .remove),
        Target(name: "Carthage cache", path: "\(home)/Library/Caches/org.carthage.CarthageKit", category: .caches, action: .remove),
        Target(name: "Deno cache", path: "\(home)/Library/Caches/deno", category: .caches, action: .command("deno clean")),
        Target(name: "~/.cache (uv, puppeteer, …)", path: "\(home)/.cache", category: .caches, action: .contents),
        Target(name: "Hugging Face models", path: "\(home)/.cache/huggingface", category: .caches, action: .remove),
        Target(name: "Go module & build cache", path: "\(home)/go/pkg", category: .caches, action: .command("go clean -modcache -cache")),
        Target(name: "Gradle caches", path: "\(home)/.gradle/caches", category: .caches, action: .remove),
        Target(name: "Gradle wrapper downloads", path: "\(home)/.gradle/wrapper/dists", category: .caches, action: .remove),
        Target(name: "Maven repository", path: "\(home)/.m2/repository", category: .caches, action: .remove),
        Target(name: "Cargo registry", path: "\(home)/.cargo/registry", category: .caches, action: .contents),
        Target(name: "Logs", path: "\(home)/Library/Logs", category: .caches, action: .contents),
        Target(name: "Trash", path: "\(home)/.Trash", category: .caches, action: .emptyTrash),
        Target(name: "iPhone software downloads", path: "\(home)/Library/iTunes/iPhone Software Updates", category: .caches, action: .remove),
        Target(name: "iPad software downloads", path: "\(home)/Library/iTunes/iPad Software Updates", category: .caches, action: .remove),
        Target(name: "Mail attachments you opened", path: "\(home)/Library/Containers/com.apple.mail/Data/Library/Mail Downloads", category: .caches, action: .remove),
        Target(name: "Previous iTunes libraries", path: "\(home)/Music/iTunes/Previous iTunes Libraries", category: .caches, action: .remove),

        Target(name: "Homebrew", path: "/opt/homebrew", category: .developer, action: .command("brew cleanup -s --prune=all")),
        Target(name: "Xcode DerivedData", path: "\(home)/Library/Developer/Xcode/DerivedData", category: .developer, action: .contents),
        Target(name: "Xcode archives", path: "\(home)/Library/Developer/Xcode/Archives", category: .developer, action: .remove),
        Target(name: "iOS device support", path: "\(home)/Library/Developer/Xcode/iOS DeviceSupport", category: .developer, action: .remove),
        Target(name: "watchOS device support", path: "\(home)/Library/Developer/Xcode/watchOS DeviceSupport", category: .developer, action: .remove),
        Target(name: "tvOS device support", path: "\(home)/Library/Developer/Xcode/tvOS DeviceSupport", category: .developer, action: .remove),
        Target(name: "macOS device support", path: "\(home)/Library/Developer/Xcode/macOS DeviceSupport", category: .developer, action: .remove),
        Target(name: "visionOS device support", path: "\(home)/Library/Developer/Xcode/visionOS DeviceSupport", category: .developer, action: .remove),
        Target(name: "iOS device logs", path: "\(home)/Library/Developer/Xcode/iOS Device Logs", category: .developer, action: .remove),
        Target(name: "Xcode documentation cache", path: "\(home)/Library/Developer/Xcode/DocumentationCache", category: .developer, action: .remove),
        Target(name: "SwiftUI previews", path: "\(home)/Library/Developer/Xcode/UserData/Previews", category: .developer, action: .remove),
        Target(name: "Simulator devices", path: "\(home)/Library/Developer/CoreSimulator", category: .developer, action: .command("xcrun simctl delete unavailable")),
        Target(name: "Simulator runtimes", path: "/Library/Developer/CoreSimulator", category: .developer, action: .command("xcrun simctl runtime delete --unusable")),
        Target(name: "iOS Simulator runtime images", path: "/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime", category: .developer, action: .command("xcrun simctl runtime delete --unusable"), terminalCommand: "xcrun simctl runtime list"),
        Target(name: "Metal toolchain images", path: "/System/Library/AssetsV2/com_apple_MobileAsset_MetalToolchain", category: .developer, action: nil, terminalCommand: "xcodebuild -showComponent MetalToolchain"),
        Target(name: "Android emulators", path: "\(home)/.android/avd", category: .developer, action: .remove),
        Target(name: "Android system images", path: "\(home)/Library/Android/sdk/system-images", category: .developer, action: .remove),
        Target(name: "Ollama models", path: "\(home)/.ollama/models", category: .developer, action: .remove),
        Target(name: "Rust toolchains", path: "\(home)/.rustup", category: .developer, action: nil),
        Target(name: "Node versions (fnm)", path: "\(home)/.local/share/fnm", category: .developer, action: nil),
        Target(name: "Python versions (uv)", path: "\(home)/.local/share/uv/python", category: .developer, action: nil),
        Target(name: "mise tool installs", path: "\(home)/.local/share/mise/installs", category: .developer, action: nil),
        Target(name: "mise downloads cache", path: "\(home)/.local/share/mise/downloads", category: .caches, action: .remove),
        Target(name: "asdf tool installs", path: "\(home)/.asdf/installs", category: .developer, action: nil),
        Target(name: "pipx tool environments", path: "\(home)/.local/pipx/venvs", category: .developer, action: nil),

        Target(name: "Claude", path: "\(home)/Library/Application Support/Claude", category: .appData, action: nil),
        Target(name: "Telegram", path: "\(home)/Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram", category: .appData, action: nil),
        Target(name: "Docker", path: "\(home)/Library/Containers/com.docker.docker", category: .appData, action: .command(dockerPrune)),
        // ~/.orbstack only holds settings and sockets; the Linux machine's
        // disk image, with every image, container and volume, is here.
        Target(name: "OrbStack", path: "\(home)/Library/Group Containers/HUAQ24HBR6.dev.orbstack", category: .appData, action: .command(dockerPrune)),
        Target(name: "Colima", path: "\(home)/.colima", category: .appData, action: .command(dockerPrune)),
        Target(name: "Lima virtual machines", path: "\(home)/.lima", category: .appData, action: nil),
        Target(name: "Podman machines", path: "\(home)/.local/share/containers/podman/machine", category: .appData, action: nil),
        Target(name: "Rancher Desktop", path: "\(home)/Library/Application Support/rancher-desktop/lima", category: .appData, action: nil),
        Target(name: "Delta Chat", path: "\(home)/Library/Containers/chat.delta.desktop.electron", category: .appData, action: nil),
        Target(name: "iOS device backups", path: "\(home)/Library/Application Support/MobileSync", category: .appData, action: nil),
        Target(name: "Spotlight document embeddings", path: "\(home)/Library/Metadata/CoreSpotlight/DocumentProcessing", category: .appData, action: nil, terminalCommand: "sudo mdutil -E /"),
        Target(name: "Logitech G HUB cache", path: "/Library/Application Support/Logi/LGHUB/cache", category: .appData, action: nil, terminalCommand: "sudo rm -rf '/Library/Application Support/Logi/LGHUB/cache/'*"),
        Target(name: "Logi Options+ cache", path: "/Library/Application Support/Logi/LogiOptionsPlus/cache", category: .appData, action: nil, terminalCommand: "sudo rm -rf '/Library/Application Support/Logi/LogiOptionsPlus/cache/'*"),

        Target(name: "Downloads", path: "\(home)/Downloads", category: .personal, action: nil),
        Target(name: "Photos Library", path: "\(home)/Pictures/Photos Library.photoslibrary", category: .personal, action: nil),
        Target(name: "Screenshots", path: "\(home)/Pictures/Screenshots", category: .personal, action: nil),
        Target(name: "Desktop", path: "\(home)/Desktop", category: .personal, action: nil),
        Target(name: "Movies", path: "\(home)/Movies", category: .personal, action: nil),
    ]

    /// Never with --volumes: volumes hold databases and other data.
    static let dockerPrune = "docker system prune --force"
    /// Clears Docker / Buildx build caches only; images and volumes stay untouched.
    static let dockerBuilderPrune = "docker builder prune --all --force"
    /// Removes images not used by any container; volumes stay untouched.
    static let dockerImagePrune = "docker image prune --all --force"

    /// What emptying a folder leaves in place: entries listed on their own
    /// inside another entry's folder, what the knowledge base says needs
    /// more than "safe" (iCloud's sync cache in ~/Library/Caches, models in
    /// ~/.cache), and Ballast's own logs.
    static let keptWhenEmptying: [String] = {
        let emptied = targets.filter { $0.action == .contents }.map(\.path)
        func isInsideEmptied(_ path: String) -> Bool { emptied.contains { path.hasPrefix($0 + "/") } }
        let nested = targets.map(\.path).filter(isInsideEmptied)
        let known = Knowledge.literalPaths(where: { $0.verdict == .caution || $0.verdict == .blocked }, home: home)
            .filter { isInsideEmptied($0) && !nested.contains($0) }
        let aiModelCaches = [
            "\(home)/.cache/mlx",
            "\(home)/.cache/lm-studio/models",
        ].filter { isInsideEmptied($0) && !nested.contains($0) && !known.contains($0) }
        return nested + known + aiModelCaches + [Paths.logsDir]
    }()

    /// Kept folders directly or further inside `folder`, outermost only, so
    /// their sizes can be taken off the folder's once.
    static func kept(inside folder: String, kept: [String] = keptWhenEmptying) -> [String] {
        let inside = kept.filter { $0.hasPrefix(folder + "/") }
        return inside.filter { path in !inside.contains { path.hasPrefix($0 + "/") } }
    }

    /// Whether cleaning `outer` with `action` also cleans `inner`. Emptying
    /// a folder keeps what's listed on its own, so pip's cache stays a
    /// separate item even with ~/Library/Caches on the list. Tool commands
    /// (such as `xcrun simctl delete unavailable` or `docker system prune`)
    /// only touch specific subsets and never cover child targets.
    static func covers(_ outer: String, action: CleanAction, _ inner: String, kept: [String] = keptWhenEmptying) -> Bool {
        guard inner.hasPrefix(outer + "/") else { return false }
        if case .command = action { return false }
        guard action == .contents else { return true }
        return !kept.contains { inner == $0 || inner.hasPrefix($0 + "/") }
    }

    /// Whether `dir` is regenerable project build output: any `ArtifactKind`
    /// (node_modules, .next, dist, target, .build, Pods, .gradle,
    /// __pycache__, .turbo, .parcel-cache…, each confirmed by its marker
    /// file) or an Xcode DerivedData folder kept inside a project. Some
    /// kinds carry a caveat (`ArtifactKind.caveat(at:)`) that makes them
    /// need a tick before cleaning.
    static func isProjectArtifact(_ dir: URL) -> Bool {
        ArtifactKind.detect(dir) != nil || isProjectDerivedData(dir)
    }

    /// What `xcodebuild -derivedDataPath DerivedData` (or Xcode's
    /// per-project location setting) leaves beside an Xcode project or
    /// Swift package: named DerivedData, with Xcode's own layout inside.
    static func isProjectDerivedData(_ dir: URL) -> Bool {
        guard dir.lastPathComponent == "DerivedData" else { return false }
        let fm = FileManager.default
        let beside = (try? fm.contentsOfDirectory(atPath: dir.deletingLastPathComponent().path)) ?? []
        guard beside.contains(where: { $0.hasSuffix(".xcodeproj") || $0.hasSuffix(".xcworkspace") || $0 == "Package.swift" })
        else { return false }
        let inside = Set((try? fm.contentsOfDirectory(atPath: dir.path)) ?? [])
        return !inside.isDisjoint(with: ["Build", "ModuleCache.noindex", "Index.noindex", "SourcePackages", "info.plist"])
    }
}
