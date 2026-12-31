import Darwin
import Foundation

/// A settings file that other processes change too: the command line, or a
/// background run. What they changed is noticed by the file's identity (every
/// writer replaces the file), one `stat` when the settings are used, with no
/// watcher and no timer. Saving writes only what changed here, so neither
/// side's changes nor keys this version doesn't know are lost.
final class SharedSettings<Value: Codable & Equatable & Sendable>: @unchecked Sendable {
    private struct Identity: Equatable {
        let device: dev_t, inode: ino_t, size: off_t, seconds: Int, nanoseconds: Int
    }

    private let url: URL
    /// Settings from the file's contents; nil when they can't be read.
    private let decode: @Sendable (Data) -> Value?
    private let lock = NSLock()
    /// The settings now, with changes that may not be saved yet.
    private var value: Value
    /// What the file held when it was last read or written.
    private var saved: [String: Any] = [:]
    private var identity: Identity?

    init(_ url: URL, decode: @escaping @Sendable (Data) -> Value? = { try? JSONDecoder().decode(Value.self, from: $0) },
         defaults: Value) {
        self.url = url
        self.decode = decode
        value = defaults
        refresh()
    }

    var current: Value {
        lock.withLock {
            refresh()
            return value
        }
    }

    /// Changes what's different between the two, and nothing else: `old` may
    /// be older than what someone else has written since. Not in the file
    /// until `save()`.
    func change(from old: Value, to new: Value) {
        lock.withLock {
            refresh()
            if let changed = decoded(Self.merge(Self.object(new), over: Self.object(value), was: Self.object(old))) { value = changed }
        }
    }

    /// Writes what was changed here. The lock is the one the Rust engine and
    /// the command line hold.
    func save() {
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        lock.withLock {
            FileLock.withLock(url) {
                refresh()
                let merged = Self.merge(Self.object(value), over: saved, was: decoded(saved).map(Self.object) ?? [:])
                guard !Self.same(merged, saved),
                      let data = try? JSONSerialization.data(withJSONObject: merged, options: [.prettyPrinted, .sortedKeys]) else { return }
                // Still not taken in: it can't be read. Kept beside the new
                // one, since it may name folders someone protected.
                if let there = Self.identity(of: url), there != identity {
                    let aside = url.deletingPathExtension().appendingPathExtension("unreadable.json")
                    try? FileManager.default.removeItem(at: aside)
                    try? FileManager.default.copyItem(at: url, to: aside)
                }
                guard (try? data.write(to: url, options: .atomic)) != nil else { return }
                (saved, identity) = (merged, Self.identity(of: url))
            }
        }
    }

    /// Takes in what someone else wrote since. Changes made here that aren't
    /// saved yet stay, and so does everything while the file can't be read:
    /// protected folders above all.
    private func refresh() {
        let now = Self.identity(of: url)
        guard now != identity else { return }
        var found: [String: Any] = [:]
        if now != nil {
            guard let data = try? Data(contentsOf: url),
                  let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return }
            found = object
        }
        let old = decoded(saved).map(Self.object) ?? [:]
        guard let merged = decoded(Self.merge(Self.object(value), over: found, was: old)) else { return }
        (value, saved, identity) = (merged, found, now)
    }

    private func decoded(_ object: [String: Any]) -> Value? {
        (try? JSONSerialization.data(withJSONObject: object)).flatMap(decode)
    }

    /// `file` with what `mine` has different from `old`.
    private static func merge(_ mine: [String: Any], over file: [String: Any], was old: [String: Any]) -> [String: Any] {
        var merged = file
        for (key, value) in mine where !same(value, old[key]) {
            if let rules = byKind(value), let before = byKind(old[key]), let theirs = file[key] as? [[String: Any]] {
                // Auto-clean's rules: each kind on its own.
                let changed = rules.filter { !same($0.value, before[$0.key]) }
                let known = Set(theirs.compactMap { $0["kind"] as? String })
                merged[key] = theirs.map { rule in (rule["kind"] as? String).flatMap { changed[$0] } ?? rule }
                    + changed.keys.sorted().filter { !known.contains($0) }.compactMap { changed[$0] }
            } else {
                merged[key] = value
            }
        }
        return merged
    }

    private static func byKind(_ value: Any?) -> [String: [String: Any]]? {
        guard let list = value as? [[String: Any]], !list.isEmpty else { return nil }
        let pairs = list.compactMap { rule in (rule["kind"] as? String).map { ($0, rule) } }
        return pairs.count == list.count ? Dictionary(pairs) { first, _ in first } : nil
    }

    private static func same(_ a: Any?, _ b: Any?) -> Bool {
        guard let a, let b else { return a == nil && b == nil }
        return text(a) == text(b)
    }

    /// The same for the same contents, whatever types they're held in.
    private static func text(_ value: Any) -> Data? {
        try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .fragmentsAllowed])
    }

    private static func object(_ value: Value) -> [String: Any] {
        (try? JSONEncoder().encode(value)).flatMap { (try? JSONSerialization.jsonObject(with: $0)) as? [String: Any] } ?? [:]
    }

    private static func identity(of url: URL) -> Identity? {
        var st = stat()
        guard stat(url.path, &st) == 0 else { return nil }
        return Identity(device: st.st_dev, inode: st.st_ino, size: st.st_size, seconds: st.st_mtimespec.tv_sec,
                        nanoseconds: st.st_mtimespec.tv_nsec)
    }
}
