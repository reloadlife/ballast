import Foundation

/// A photo or video on a connected iPhone or iPad.
struct PhoneItem: Identifiable, Hashable, Sendable {
    let id: String
    let name: String
    let bytes: Int64
    let date: Date?
    let isVideo: Bool
    var duration: Double = 0
    /// Frames of one burst share this.
    var burst: String?
    /// The frame Photos shows for its burst, or one its owner picked.
    var isBurstPick = false
}

/// What the page offers, worked out from the list alone.
struct PhoneGroups: Equatable, Sendable {
    /// Long enough to be worth a look one by one.
    static let largeVideo: Int64 = 100_000_000

    var videos: [PhoneItem] = []
    /// iPhones save screenshots as PNG and photos as HEIC or JPEG.
    var screenshots: [PhoneItem] = []
    /// Burst frames besides the ones Photos shows. A burst with no pick
    /// known keeps all of its frames.
    var burstExtras: [PhoneItem] = []
    /// Whatever no group above holds, so every item is on the page.
    var others: [PhoneItem] = []

    static func make(_ items: [PhoneItem]) -> PhoneGroups {
        var groups = PhoneGroups()
        groups.videos = items.filter { $0.isVideo && $0.bytes >= largeVideo }.sorted { $0.bytes > $1.bytes }
        groups.screenshots = items.filter { !$0.isVideo && $0.burst == nil && $0.name.lowercased().hasSuffix(".png") }
            .sorted { ($0.date ?? .distantPast) < ($1.date ?? .distantPast) }
        for (_, frames) in Dictionary(grouping: items.filter { $0.burst != nil }, by: \.burst) where frames.contains(where: \.isBurstPick) {
            groups.burstExtras += frames.filter { !$0.isBurstPick }
        }
        groups.burstExtras.sort { ($0.date ?? .distantPast, $0.name) < ($1.date ?? .distantPast, $1.name) }
        let grouped = Set((groups.videos + groups.screenshots + groups.burstExtras).map(\.id))
        groups.others = items.filter { !grouped.contains($0.id) }.sorted { $0.bytes > $1.bytes }
        return groups
    }
}

/// A connected device, as `PhoneModel` uses it: the real one is
/// `CablePhone`; the tests have one made of plain values.
@MainActor protocol PhoneDevice: AnyObject {
    var name: String { get }
    /// Copies one item into a folder, never over an existing file, and
    /// returns where it landed.
    func copy(_ id: String, to folder: URL) async throws -> URL
    /// Deletes for good. Returns the ones the device says are gone.
    func delete(_ ids: [String]) async throws -> Set<String>
    func thumbnail(_ id: String) async -> Data?
}

struct PhoneError: LocalizedError {
    let errorDescription: String?
    init(_ text: String) { errorDescription = text }
}

/// How a copy, move or delete went.
struct PhoneOutcome: Equatable, Sendable {
    var copied = 0
    var deleted = 0
    var freed: Int64 = 0
    /// Items left on the phone because something went wrong with them.
    var kept = 0
    var folder: URL?
    var problem: String?
}

enum PhoneTransfer {
    /// Copies items, then deletes from the phone only those whose copy is
    /// on the Mac at its full size. Cancelling stops between items; what
    /// was copied by then stays on both.
    @MainActor
    static func run(_ items: [PhoneItem], on device: any PhoneDevice, to folder: URL, thenDelete: Bool,
                    progress: (Int) -> Void = { _ in }) async -> PhoneOutcome {
        var outcome = PhoneOutcome(folder: folder)
        var safe: [PhoneItem] = []
        for (index, item) in items.enumerated() {
            if Task.isCancelled { break }
            progress(index)
            do {
                let copy = try await device.copy(item.id, to: folder)
                guard isInside(copy, folder), isComplete(copy, item) else { throw PhoneError("The copy of \(item.name) isn't complete") }
                outcome.copied += 1
                safe.append(item)
            } catch {
                outcome.kept += 1
                outcome.problem = outcome.problem ?? error.localizedDescription
            }
        }
        guard thenDelete, !safe.isEmpty, !Task.isCancelled else { return outcome }
        let deletion = await delete(safe, on: device)
        outcome.deleted = deletion.deleted
        outcome.freed = deletion.freed
        outcome.kept += deletion.kept
        outcome.problem = outcome.problem ?? deletion.problem
        return outcome
    }

    @MainActor
    static func delete(_ items: [PhoneItem], on device: any PhoneDevice) async -> PhoneOutcome {
        var outcome = PhoneOutcome()
        do {
            let gone = try await device.delete(items.map(\.id))
            let deleted = items.filter { gone.contains($0.id) }
            outcome.deleted = deleted.count
            outcome.freed = deleted.reduce(0) { $0 + $1.bytes }
        } catch {
            outcome.problem = error.localizedDescription
        }
        outcome.kept = items.count - outcome.deleted
        return outcome
    }

    /// A device's file name as one plain name inside the chosen folder. The
    /// name is whatever the device says, so it can't be trusted as a path.
    nonisolated static func fileName(_ claimed: String?, fallback: String) -> String {
        let name = (claimed ?? "").map { "/:\\\0".contains($0) || $0.isNewline ? "-" : String($0) }.joined()
            .trimmingCharacters(in: .whitespaces)
        return name.isEmpty || name.hasPrefix(".") || name.utf8.count > 200 ? fallback : name
    }

    /// Whether a finished copy really is directly inside the chosen folder.
    nonisolated static func isInside(_ copy: URL, _ folder: URL) -> Bool {
        copy.resolvingSymlinksInPath().deletingLastPathComponent().standardizedFileURL.path
            == folder.resolvingSymlinksInPath().standardizedFileURL.path
    }

    private static func isComplete(_ copy: URL, _ item: PhoneItem) -> Bool {
        guard item.bytes > 0, let size = try? FileManager.default.attributesOfItem(atPath: copy.path)[.size] as? Int64 else { return false }
        return size == item.bytes
    }
}
