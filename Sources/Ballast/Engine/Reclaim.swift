import Darwin
import Foundation
import os

/// What cleaning something gives back. Files can share storage (APFS
/// clones, hard links), and some tools clear only part of the folder
/// they're listed with, so this is a range and not a folder size.
struct Reclaim: Hashable, Sendable {
    /// What nothing else shares: comes back whatever else is kept. nil
    /// until it's been measured.
    var atLeast: Int64?
    /// The size on disk: comes back when every copy goes. nil when only
    /// the tool that does the cleaning knows.
    var upTo: Int64?

    static let unknown = Reclaim(atLeast: nil, upTo: nil)
    static func exactly(_ bytes: Int64) -> Reclaim { Reclaim(atLeast: bytes, upTo: bytes) }

    init(atLeast: Int64?, upTo: Int64?) {
        self.upTo = upTo
        // Within 2% is the same figure: folders change between the scan
        // and the measurement, and a range that narrow only adds noise.
        if let atLeast, let upTo {
            self.atLeast = Double(atLeast) >= Double(upTo) * 0.98 ? upTo : max(atLeast, 0)
        } else {
            self.atLeast = atLeast
        }
    }

    var isKnown: Bool { upTo != nil }
    var isExact: Bool { upTo != nil && atLeast == upTo }
    /// For sorting and share bars.
    var most: Int64 { upTo ?? 0 }
    /// For totals that promise something.
    var certain: Int64 { atLeast ?? 0 }

    /// Rows added up. Low ends add up safely: shared files are in none of
    /// them. What isn't known adds nothing.
    static func total(_ parts: some Sequence<Reclaim>) -> Reclaim {
        var atLeast: Int64?
        var upTo: Int64?
        for part in parts {
            if let bytes = part.atLeast { atLeast = (atLeast ?? 0) + bytes }
            if let bytes = part.upTo { upTo = (upTo ?? 0) + bytes }
        }
        return Reclaim(atLeast: atLeast, upTo: upTo)
    }

    /// "2.1 GB", "up to 2.3 GB", or nil when there's no figure to give.
    var phrase: String? {
        guard let upTo else { return nil }
        return isExact ? upTo.bytes : "up to \(upTo.bytes)"
    }

    /// "at least 310 MB", "up to", or the size on disk when that's all
    /// there is to say. nil when the figure stands on its own.
    func note(onDisk bytes: Int64) -> String? {
        if !isKnown { return "\(bytes.bytes) on disk" }
        if isExact { return nil }
        guard let atLeast else { return "at most" }
        return atLeast < 1 << 20 ? "all shared" : "at least \(atLeast.bytes)"
    }

    var explanation: String? {
        if !isKnown { return "This tool clears only part of the folder, and only it can say how much." }
        if isExact { return nil }
        if atLeast == nil { return "The size on disk. Ballast hasn't checked yet how much of it is shared with other copies." }
        return "Other folders share some of these files. All of it comes back only when those copies are gone too."
    }
}

extension CleanAction {
    /// How much of a folder a cleanup clears.
    enum Reach: Equatable {
        /// All of it, or all of one folder inside it.
        case all(inside: String?)
        /// Part of it, and the row's size is already the tool's own figure.
        case toolFigure
        /// Part of it, and the row's size is the whole folder's.
        case part
    }

    var reach: Reach {
        guard case .command(let command) = self else { return .all(inside: nil) }
        switch command {
        // These leave the rest of the folder (npx's packages, checksums).
        case "npm cache clean --force": return .all(inside: "_cacache")
        case "go clean -modcache -cache": return .all(inside: "mod")
        case Catalog.dockerBuilderPrune, Catalog.dockerImagePrune: return .toolFigure
        // Models can share layers, which live in a folder of their own.
        case _ where command.hasPrefix("ollama rm "): return .toolFigure
        case _ where command.contains(" --uninstall "): return .all(inside: nil)
        default:
            let whole = ["go clean ", "bun pm cache rm", "pip3 cache purge", "composer clear-cache", "pod cache clean --all",
                         "deno clean", "golangci-lint cache clean", "ccache --clear", "bazel clean --expunge",
                         "xcrun simctl erase "]
            // Anything not known to clear the lot is assumed not to.
            return whole.contains(where: command.hasPrefix) ? .all(inside: nil) : .part
        }
    }
}

extension Reclaim {
    /// What Ballast can say about cleaning `path` right now.
    static func of(_ path: String, bytes: Int64, action: CleanAction, store: UnsharedStore = .shared) -> Reclaim {
        if case .vacuum = action { return .exactly(bytes) }
        switch action.reach {
        case .part: return .unknown
        case .toolFigure: return Reclaim(atLeast: nil, upTo: bytes)
        case .all: return Reclaim(atLeast: store.bytes(path, action).map { min($0, bytes) }, upTo: bytes)
        }
    }
}

/// Measures how much of a folder nothing else shares.
enum UnsharedStorage {
    struct Request: Sendable, Hashable {
        let path: String
        let action: CleanAction
        /// Folders inside that the row's size leaves out.
        var excluding: [String] = []
    }

    static func measure(_ request: Request, cancel: CancelFlag = CancelFlag()) -> Int64? {
        guard case .all(let inside) = request.action.reach else { return nil }
        let root = inside.map { request.path + "/" + $0 } ?? request.path
        var excluded = Set(request.excluding)
        var roots = [root]
        switch request.action {
        case .contents: excluded.formUnion(Catalog.kept(inside: request.path))
        case .uninstall(_, let data): roots += data
        case .vacuum: return nil
        default: break
        }
        return measure(roots.map(Paths.onVolume), excluding: Set(excluded.map(Paths.onVolume)), cancel: cancel)
    }

    /// Bytes that come back when `roots` go, whatever else stays. Anything
    /// unreadable counts as shared, so this never promises too much. nil
    /// when nothing could be read, or when cancelled.
    static func measure(_ roots: [String], excluding: Set<String> = [], cancel: CancelFlag = CancelFlag()) -> Int64? {
        /// Names of one file, or untouched clones of each other: they count
        /// once every one of them has turned up inside.
        struct Shared { var seen = 0; let all: Int; let bytes: Int64 }
        var links: [UInt64: Shared] = [:]
        var clones: [UInt64: Shared] = [:]
        var total: Int64 = 0
        var readAny = false
        var stack: [String] = []
        for root in roots {
            var st = stat()
            guard lstat(root, &st) == 0 else { continue }
            if st.st_mode & S_IFMT == S_IFDIR {
                stack.append(root)
            } else if st.st_mode & S_IFMT == S_IFREG {
                readAny = true
                if st.st_nlink == 1, let sharing = StorageSharing.of(root) {
                    total += min(sharing.privateBytes, Int64(st.st_blocks) * 512)
                }
            }
        }

        var list = attrlist()
        list.bitmapcount = u_short(ATTR_BIT_MAP_COUNT)
        list.commonattr = attrgroup_t(ATTR_CMN_RETURNED_ATTRS) | attrgroup_t(ATTR_CMN_NAME) | attrgroup_t(ATTR_CMN_OBJTYPE)
            | attrgroup_t(ATTR_CMN_FILEID) | attrgroup_t(ATTR_CMN_ERROR)
        list.fileattr = attrgroup_t(ATTR_FILE_LINKCOUNT) | attrgroup_t(ATTR_FILE_ALLOCSIZE)
        list.forkattr = attrgroup_t(ATTR_CMNEXT_PRIVATESIZE | ATTR_CMNEXT_CLONEID | ATTR_CMNEXT_EXT_FLAGS
                                    | ATTR_CMNEXT_CLONE_REFCNT)
        let size = 256 << 10
        let buffer = UnsafeMutableRawPointer.allocate(byteCount: size, alignment: 16)
        defer { buffer.deallocate() }
        var device: dev_t?

        while let folder = stack.popLast() {
            if cancel.isSet { return nil }
            if excluding.contains(folder) { continue }
            let fd = open(folder, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
            guard fd >= 0 else { continue }
            defer { close(fd) }
            var st = stat()
            guard fstat(fd, &st) == 0 else { continue }
            // Another disk mounted inside isn't part of this folder.
            if let device, device != st.st_dev { continue }
            device = st.st_dev
            readAny = true
            while true {
                let count = getattrlistbulk(fd, &list, buffer, size, UInt64(FSOPT_ATTR_CMN_EXTENDED | FSOPT_NOFOLLOW))
                guard count > 0 else { break }
                var entry = UnsafeRawPointer(buffer)
                for _ in 0..<count {
                    // Length, which attributes came back, then each in order.
                    let length = Int(entry.loadUnaligned(as: UInt32.self))
                    defer { entry = entry.advanced(by: length) }
                    var offset = MemoryLayout<UInt32>.size
                    let returned = entry.loadUnaligned(fromByteOffset: offset, as: attribute_set_t.self)
                    offset += MemoryLayout<attribute_set_t>.size
                    func next<T>(_ present: Bool, _: T.Type) -> T? {
                        guard present else { return nil }
                        defer { offset += MemoryLayout<T>.size }
                        return entry.loadUnaligned(fromByteOffset: offset, as: T.self)
                    }
                    func common(_ bit: UInt32) -> Bool { returned.commonattr & bit != 0 }
                    func fork(_ bit: Int32) -> Bool { returned.forkattr & UInt32(bit) != 0 }
                    if let error = next(common(UInt32(ATTR_CMN_ERROR)), UInt32.self), error != 0 { continue }
                    let nameOffset = offset
                    let name = next(common(UInt32(ATTR_CMN_NAME)), attrreference_t.self)
                    let type = next(common(UInt32(ATTR_CMN_OBJTYPE)), UInt32.self)
                    let id = next(common(UInt32(ATTR_CMN_FILEID)), UInt64.self)
                    if type == VDIR.rawValue, let name {
                        let text = entry.advanced(by: nameOffset + Int(name.attr_dataoffset))
                        stack.append(folder + "/" + String(cString: text.assumingMemoryBound(to: CChar.self)))
                        continue
                    }
                    guard type == VREG.rawValue else { continue }
                    let names = next(returned.fileattr & attrgroup_t(ATTR_FILE_LINKCOUNT) != 0, UInt32.self) ?? 1
                    let bytes = next(returned.fileattr & attrgroup_t(ATTR_FILE_ALLOCSIZE) != 0, Int64.self) ?? 0
                    let own = next(fork(ATTR_CMNEXT_PRIVATESIZE), Int64.self)
                    let clone = next(fork(ATTR_CMNEXT_CLONEID), UInt64.self)
                    let flags = next(fork(ATTR_CMNEXT_EXT_FLAGS), UInt64.self) ?? 0
                    let copies = next(fork(ATTR_CMNEXT_CLONE_REFCNT), UInt32.self) ?? 1
                    guard let own else { continue }
                    if names > 1 {
                        guard let id else { continue }
                        links[id, default: Shared(all: Int(names), bytes: min(own, bytes))].seen += 1
                    } else if own == 0, copies > 1, flags & UInt64(EF_SHARES_ALL_BLOCKS) != 0, let clone {
                        clones[clone, default: Shared(all: Int(copies), bytes: bytes)].seen += 1
                    } else {
                        total += min(own, bytes)
                    }
                }
            }
        }
        guard readAny else { return nil }
        for shared in links.values where shared.seen >= shared.all { total += shared.bytes }
        for shared in clones.values where shared.seen >= shared.all { total += shared.bytes }
        return total
    }
}

/// The measured low ends, in one small file the app and the background
/// runs both read, so the widget and the alerts show the app's figures.
/// Only the app measures. A figure stays usable after other folders are
/// cleaned (that only ever makes more of this one unshared), but new
/// clones can make it too high, so it expires after a day.
final class UnsharedStore: Sendable {
    struct Entry: Codable, Sendable {
        let bytes: Int64
        let date: Date
    }

    static let shared = UnsharedStore(url: URL(fileURLWithPath: Paths.supportDir + "/unshared.json"))
    static let none = UnsharedStore(url: nil)
    static let lifetime: TimeInterval = 86_400

    private let url: URL?
    private let entries: OSAllocatedUnfairLock<[String: Entry]>

    /// `url` nil keeps everything in memory (tests).
    init(url: URL?) {
        self.url = url
        let saved = url.flatMap { try? Data(contentsOf: $0) }
            .flatMap { try? JSONDecoder().decode([String: Entry].self, from: $0) }
        entries = OSAllocatedUnfairLock(initialState: saved ?? [:])
    }

    /// Emptying a folder and removing it leave different things behind.
    private static func key(_ path: String, _ action: CleanAction) -> String {
        action == .contents ? path + "/*" : path
    }

    func bytes(_ path: String, _ action: CleanAction, now: Date = .now) -> Int64? {
        entry(path, action).flatMap { now.timeIntervalSince($0.date) < Self.lifetime ? $0.bytes : nil }
    }

    func entry(_ path: String, _ action: CleanAction) -> Entry? {
        entries.withLock { $0[Self.key(path, action)] }
    }

    func set(_ bytes: Int64, for path: String, _ action: CleanAction, date: Date = .now) {
        entries.withLock { $0[Self.key(path, action)] = Entry(bytes: bytes, date: date) }
    }

    func save(now: Date = .now) {
        let current = entries.withLock { all in
            all = all.filter { now.timeIntervalSince($0.value.date) < Self.lifetime }
            return all
        }
        guard let url, let data = try? JSONEncoder().encode(current) else { return }
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? data.write(to: url, options: .atomic)
    }
}
